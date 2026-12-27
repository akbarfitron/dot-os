//! Live Window Thumbnail Capture & Direct2D Bitmap Cache (`PrintWindow` -> `ID2D1Bitmap1`).
//! Used by both Dark Glass Dock hover previews and Nothing Alt+Tab Switcher cards.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: windows::Win32::Graphics::Gdi::HDC, n_flags: u32) -> i32;
}

const PW_RENDERFULLCONTENT: u32 = 2;
const THUMB_W: i32 = 256;
const THUMB_H: i32 = 152;
const CACHE_TTL: Duration = Duration::from_millis(1200);

struct CachedThumb {
    bitmap: ID2D1Bitmap1,
    captured_at: Instant,
}

pub struct WindowThumbnailCache {
    entries: RefCell<HashMap<isize, CachedThumb>>,
}

impl Default for WindowThumbnailCache {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowThumbnailCache {
    pub fn new() -> Self {
        Self {
            entries: RefCell::new(HashMap::new()),
        }
    }

    /// Draws a live (TTL-cached) thumbnail of `hwnd_raw` inside `dest` on `dc`.
    /// Returns `true` if a live preview bitmap was drawn.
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
        let now = Instant::now();
        let existing = {
            let map = self.entries.borrow();
            map.get(&hwnd_raw).and_then(|c| {
                if now.duration_since(c.captured_at) < CACHE_TTL {
                    Some(c.bitmap.clone())
                } else {
                    None
                }
            })
        };

        let bmp = if let Some(b) = existing {
            b
        } else {
            let Some(pixels) = capture_window_bgra(hwnd_raw, THUMB_W, THUMB_H) else {
                // Fall back to stale cached bitmap if window is currently minimized
                let stale = self.entries.borrow().get(&hwnd_raw).map(|c| c.bitmap.clone());
                if let Some(b) = stale {
                    unsafe {
                        ID2D1RenderTarget::DrawBitmap(
                            dc,
                            &b,
                            Some(&dest),
                            opacity,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                    return true;
                }
                return false;
            };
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
            let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                width: THUMB_W as u32,
                height: THUMB_H as u32,
            };
            let Ok(created) = (unsafe {
                dc.CreateBitmap(size, Some(pixels.as_ptr().cast()), (THUMB_W * 4) as u32, &props)
            }) else {
                return false;
            };
            let mut map = self.entries.borrow_mut();
            if map.len() > 24 {
                map.retain(|_, v| now.duration_since(v.captured_at) < Duration::from_secs(10));
            }
            map.insert(
                hwnd_raw,
                CachedThumb {
                    bitmap: created.clone(),
                    captured_at: now,
                },
            );
            created
        };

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
    }
}

/// Captures a window's contents into a top-down `w x h` BGRA buffer.
pub fn capture_window_bgra(hwnd_raw: isize, out_w: i32, out_h: i32) -> Option<Vec<u8>> {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let src_w = (rect.right - rect.left).clamp(16, 4096);
        let src_h = (rect.bottom - rect.top).clamp(16, 4096);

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
            let _ = StretchBlt(dst_dc, 0, 0, out_w, out_h, src_dc, 0, 0, src_w, src_h, SRCCOPY);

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
            if lines > 0 {
                // Ensure non-black frame (skip blank capture if all zero)
                if pixels.iter().step_by(64).any(|&b| b != 0) {
                    result = Some(pixels);
                }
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
