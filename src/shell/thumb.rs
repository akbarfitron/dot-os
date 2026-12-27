//! Asynchronous Window Thumbnail Capture & Direct2D Bitmap Cache (`PrintWindow` -> `ID2D1Bitmap1`).
//! Offloads all GDI / `PrintWindow` / `StretchBlt` / `GetDIBits` work onto a single persistent
//! background worker thread (0% idle CPU, 0.0ms render-thread stall).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
};

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: windows::Win32::Graphics::Gdi::HDC, n_flags: u32) -> i32;
}

const PW_RENDERFULLCONTENT: u32 = 2;
const THUMB_W: i32 = 256;
const THUMB_H: i32 = 152;
const CACHE_TTL: Duration = Duration::from_millis(2500);
const FAILED_TTL: Duration = Duration::from_secs(2);
const STALE_EVICT_TTL: Duration = Duration::from_secs(15);

struct CachedThumb {
    bitmap: ID2D1Bitmap1,
    captured_at: Instant,
}

struct PendingPixels {
    pixels: Vec<u8>,
    captured_at: Instant,
}

struct CacheState {
    entries: HashMap<isize, CachedThumb>,
    pending: HashMap<isize, PendingPixels>,
    in_flight: HashSet<isize>,
    failed_until: HashMap<isize, Instant>,
}

pub struct WindowThumbnailCache {
    state: RefCell<CacheState>,
    req_tx: Option<Sender<isize>>,
    res_rx: Receiver<(isize, Option<Vec<u8>>)>,
    worker: Option<JoinHandle<()>>,
}

impl Default for WindowThumbnailCache {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowThumbnailCache {
    pub fn new() -> Self {
        Self::with_capture_fn(capture_window_bgra)
    }

    fn with_capture_fn(capture_fn: fn(isize, i32, i32) -> Option<Vec<u8>>) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<isize>();
        let (res_tx, res_rx) = mpsc::channel::<(isize, Option<Vec<u8>>)>();

        let worker = thread::Builder::new()
            .name("nothing-os-thumb-worker".to_string())
            .spawn(move || {
                while let Ok(hwnd_raw) = req_rx.recv() {
                    let pixels = capture_fn(hwnd_raw, THUMB_W, THUMB_H);
                    if res_tx.send((hwnd_raw, pixels)).is_err() {
                        break;
                    }
                }
            })
            .ok();

        Self {
            state: RefCell::new(CacheState {
                entries: HashMap::new(),
                pending: HashMap::new(),
                in_flight: HashSet::new(),
                failed_until: HashMap::new(),
            }),
            req_tx: Some(req_tx),
            res_rx,
            worker,
        }
    }

    /// Drains completed async background captures without blocking.
    /// Returns `true` when at least one new pixel buffer arrived and requires a redraw.
    pub fn poll_ready(&self) -> bool {
        let mut got_new = false;
        let now = Instant::now();
        let mut st = self.state.borrow_mut();
        while let Ok((hwnd_raw, pixels_opt)) = self.res_rx.try_recv() {
            st.in_flight.remove(&hwnd_raw);
            if let Some(pixels) = pixels_opt {
                st.failed_until.remove(&hwnd_raw);
                st.pending.insert(
                    hwnd_raw,
                    PendingPixels {
                        pixels,
                        captured_at: now,
                    },
                );
                got_new = true;
            } else {
                st.failed_until.insert(hwnd_raw, now + FAILED_TTL);
            }
        }
        if st.failed_until.len() > 64 {
            st.failed_until.retain(|_, until| *until > now);
        }
        if st.pending.len() > 24 {
            st.pending
                .retain(|_, p| now.duration_since(p.captured_at) < STALE_EVICT_TTL);
        }
        got_new
    }

    /// Enqueues an async capture request unless already in flight or negative-cached.
    pub fn request_capture(&self, hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let now = Instant::now();
        let mut st = self.state.borrow_mut();
        if st.in_flight.contains(&hwnd_raw) {
            return false;
        }
        if let Some(&until) = st.failed_until.get(&hwnd_raw) {
            if now < until {
                return false;
            }
            st.failed_until.remove(&hwnd_raw);
        }
        if let Some(ref tx) = self.req_tx {
            if tx.send(hwnd_raw).is_ok() {
                st.in_flight.insert(hwnd_raw);
                return true;
            }
        }
        false
    }

    /// Draws a live (async TTL-cached) thumbnail of `hwnd_raw` inside `dest` on `dc`.
    /// Never blocks the render thread: uploads ready async buffers immediately, draws stale
    /// bitmaps while refreshing asynchronously, or returns `false` for instant SVG fallback.
    pub fn draw_thumbnail(
        &self,
        dc: &ID2D1DeviceContext5,
        hwnd_raw: isize,
        dest: D2D_RECT_F,
        opacity: f32,
    ) -> bool {
        if hwnd_raw == 0 || opacity <= 0.02 {
            return false;
        }

        // Non-blocking drain of newly completed background captures.
        let _ = self.poll_ready();

        // Materialize pending pixel buffer for this HWND onto GPU if ready.
        let pending_item = self.state.borrow_mut().pending.remove(&hwnd_raw);
        if let Some(pend) = pending_item {
            if let Some(bmp) = create_d2d_bitmap(dc, &pend.pixels, THUMB_W, THUMB_H) {
                let mut st = self.state.borrow_mut();
                if st.entries.len() > 24 {
                    let now = Instant::now();
                    st.entries
                        .retain(|_, v| now.duration_since(v.captured_at) < STALE_EVICT_TTL);
                }
                st.entries.insert(
                    hwnd_raw,
                    CachedThumb {
                        bitmap: bmp,
                        captured_at: pend.captured_at,
                    },
                );
            }
        }

        let now = Instant::now();
        let (cached_bmp, needs_refresh) = {
            let st = self.state.borrow();
            match st.entries.get(&hwnd_raw) {
                Some(entry) => (
                    Some(entry.bitmap.clone()),
                    now.duration_since(entry.captured_at) >= CACHE_TTL,
                ),
                None => (None, true),
            }
        };

        if needs_refresh {
            let _ = self.request_capture(hwnd_raw);
        }

        if let Some(bmp) = cached_bmp {
            unsafe {
                ID2D1RenderTarget::DrawBitmap(
                    dc,
                    &bmp,
                    Some(&dest),
                    opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            true
        } else {
            false
        }
    }
}

impl Drop for WindowThumbnailCache {
    fn drop(&mut self) {
        self.req_tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn create_d2d_bitmap(
    dc: &ID2D1DeviceContext5,
    pixels: &[u8],
    w: i32,
    h: i32,
) -> Option<ID2D1Bitmap1> {
    if pixels.len() < (w * h * 4) as usize {
        return None;
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    let size = D2D_SIZE_U {
        width: w as u32,
        height: h as u32,
    };
    unsafe {
        dc.CreateBitmap(size, Some(pixels.as_ptr().cast()), (w * 4) as u32, &props)
            .ok()
    }
}

/// Captures a window's contents into a top-down `w x h` BGRA buffer (runs on worker thread only).
pub fn capture_window_bgra(hwnd_raw: isize, out_w: i32, out_h: i32) -> Option<Vec<u8>> {
    if hwnd_raw == 0 || out_w <= 0 || out_h <= 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return None;
        }
        let mut cloaked: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return None;
        }

        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let raw_w = rect.right - rect.left;
        let raw_h = rect.bottom - rect.top;
        if raw_w < 16 || raw_h < 16 {
            return None;
        }
        let src_w = raw_w.clamp(16, 4096);
        let src_h = raw_h.clamp(16, 4096);

        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return None;
        }
        let src_dc = CreateCompatibleDC(screen_dc);
        let src_bmp = CreateCompatibleBitmap(screen_dc, src_w, src_h);
        let old_src = SelectObject(src_dc, src_bmp);

        let mut ok = PrintWindow(hwnd, src_dc, PW_RENDERFULLCONTENT) != 0;
        if !ok {
            ok = PrintWindow(hwnd, src_dc, 0) != 0;
        }
        if !ok {
            let win_dc = GetDC(hwnd);
            if !win_dc.is_invalid() {
                ok = BitBlt(src_dc, 0, 0, src_w, src_h, win_dc, 0, 0, SRCCOPY).is_ok();
                let _ = ReleaseDC(hwnd, win_dc);
            }
        }

        let mut result = None;
        if ok {
            let dst_dc = CreateCompatibleDC(screen_dc);
            let dst_bmp = CreateCompatibleBitmap(screen_dc, out_w, out_h);
            let old_dst = SelectObject(dst_dc, dst_bmp);
            let _ = SetStretchBltMode(dst_dc, HALFTONE);
            let _ = StretchBlt(
                dst_dc, 0, 0, out_w, out_h, src_dc, 0, 0, src_w, src_h, SRCCOPY,
            );

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: out_w,
                    biHeight: -out_h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];
            let lines = GetDIBits(
                dst_dc,
                dst_bmp,
                0,
                out_h as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines > 0 && pixels.iter().step_by(64).any(|&b| b != 0) {
                result = Some(pixels);
            }
            let _ = SelectObject(dst_dc, old_dst);
            let _ = DeleteObject(dst_bmp);
            let _ = DeleteDC(dst_dc);
        }

        let _ = SelectObject(src_dc, old_src);
        let _ = DeleteObject(src_bmp);
        let _ = DeleteDC(src_dc);
        let _ = ReleaseDC(HWND::default(), screen_dc);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_capture_ok(hwnd: isize, w: i32, h: i32) -> Option<Vec<u8>> {
        if hwnd == 42 {
            Some(vec![200u8; (w * h * 4) as usize])
        } else {
            None
        }
    }

    #[test]
    fn async_thumb_cache_deduplicates_in_flight_and_negative_caches_failures() {
        let cache = WindowThumbnailCache::with_capture_fn(mock_capture_ok);

        // Zero HWND is ignored.
        assert!(!cache.request_capture(0));

        // First request for valid HWND is accepted; duplicate while in flight is suppressed.
        assert!(cache.request_capture(42));
        assert!(!cache.request_capture(42));

        // Wait briefly for worker thread to deliver result.
        let mut ready = false;
        for _ in 0..50 {
            if cache.poll_ready() {
                ready = true;
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(ready);
        assert!(cache.state.borrow().pending.contains_key(&42));
        assert!(!cache.state.borrow().in_flight.contains(&42));

        // Uncapturable HWND gets negative-cached so repeated requests don't spam worker.
        assert!(cache.request_capture(99));
        for _ in 0..50 {
            let _ = cache.poll_ready();
            if cache.state.borrow().failed_until.contains_key(&99) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(cache.state.borrow().failed_until.contains_key(&99));
        assert!(!cache.request_capture(99));
    }
}
