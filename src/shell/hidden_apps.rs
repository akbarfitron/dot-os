//! Hide App Manager (`HIDE APP` button + `Ctrl+Alt+H`) with panic/exit/emergency auto-restore safety.

use std::sync::{Mutex, OnceLock};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
};

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::alt_tab::map_exe_to_svg;

static HIDDEN_HWNDS: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();

fn global_hidden_registry() -> &'static Mutex<Vec<isize>> {
    HIDDEN_HWNDS.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_hidden_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    if let Ok(mut list) = global_hidden_registry().lock() {
        if !list.contains(&hwnd_raw) {
            list.push(hwnd_raw);
        }
    }
}

fn unregister_hidden_hwnd(hwnd_raw: isize) {
    if let Ok(mut list) = global_hidden_registry().lock() {
        list.retain(|&h| h != hwnd_raw);
    }
}

fn clear_hidden_registry() -> Vec<isize> {
    if let Ok(mut list) = global_hidden_registry().lock() {
        std::mem::take(&mut *list)
    } else {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenWindow {
    pub hwnd_raw: isize,
    pub title: String,
    pub exe_name: String,
    pub icon_svg: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HiddenAppsAction {
    Outside,
    Consumed,
    HideActiveRequested,
    RestoredOne(String),
    RestoredAll(usize),
}

#[derive(Debug, Clone)]
pub struct HiddenAppsOverlay {
    pub open: bool,
    pub anim: Spring1D,
    pub items: Vec<HiddenWindow>,
    pub hovered_row: Option<usize>,
    pub hovered_hide_btn: bool,
    pub hovered_restore_all: bool,
    pub hovered_close: bool,
    screen_w: u32,
}

impl HiddenAppsOverlay {
    pub fn new(screen_w: u32) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            items: Vec::new(),
            hovered_row: None,
            hovered_hide_btn: false,
            hovered_restore_all: false,
            hovered_close: false,
            screen_w,
        }
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.prune_closed_windows();
        } else {
            self.clear_hover();
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_hover();
        self.anim.set_target(0.0);
    }

    fn clear_hover(&mut self) {
        self.hovered_row = None;
        self.hovered_hide_btn = false;
        self.hovered_restore_all = false;
        self.hovered_close = false;
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
    }

    pub fn set_screen_size(&mut self, screen_w: u32) {
        self.screen_w = screen_w;
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 380.0_f32.min((self.screen_w as f32 - 32.0).max(280.0));
        let rows = self.items.len().clamp(1, 6) as f32;
        let footer = if self.items.is_empty() { 0.0 } else { 50.0 };
        let h = 104.0 + rows * 52.0 + footer;
        (16.0, 52.0, w, h)
    }

    /// Returns `true` if `hwnd_raw` is a safe user application window eligible for hiding.
    pub fn is_hideable_window(hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        unsafe {
            if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return false;
            }
            let mut class_buf = [0u16; 64];
            let clen = GetClassNameW(hwnd, &mut class_buf);
            if clen > 0 {
                let cls = String::from_utf16_lossy(&class_buf[..clen as usize]);
                if matches!(
                    cls.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) {
                    return false;
                }
            }
            GetWindowTextLengthW(hwnd) > 0
        }
    }

    /// Hides the given window (`SW_HIDE`) while keeping its process alive, and registers it
    /// in both the UI list and the global emergency-restore registry.
    pub fn hide_window(&mut self, hwnd_raw: isize) -> Option<String> {
        if !Self::is_hideable_window(hwnd_raw) {
            return None;
        }
        if self.items.iter().any(|w| w.hwnd_raw == hwnd_raw) {
            return None;
        }
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        let (title, exe_name) = unsafe {
            let len = GetWindowTextLengthW(hwnd);
            let mut buf = vec![0u16; (len.max(0) + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut buf);
            let title = if copied > 0 {
                String::from_utf16_lossy(&buf[..copied as usize])
                    .trim()
                    .to_string()
            } else {
                "Aplikasi".to_string()
            };
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let exe = query_exe_name(pid).unwrap_or_else(|| "app.exe".to_string());
            let _ = ShowWindow(hwnd, SW_HIDE);
            (title, exe)
        };

        register_hidden_hwnd(hwnd_raw);
        let icon_svg = map_exe_to_svg(&exe_name.to_lowercase()).to_string();
        let ret = title.clone();
        self.items.push(HiddenWindow {
            hwnd_raw,
            title,
            exe_name,
            icon_svg,
        });
        Some(ret)
    }

    /// Restores a single hidden window (`SW_SHOW` + focus) and removes it from tracking.
    pub fn restore_idx(&mut self, idx: usize) -> Option<String> {
        if idx >= self.items.len() {
            return None;
        }
        let item = self.items.remove(idx);
        unregister_hidden_hwnd(item.hwnd_raw);
        restore_single_hwnd(item.hwnd_raw);
        Some(item.title)
    }

    /// Restores ALL tracked hidden windows cleanly.
    pub fn restore_all(&mut self) -> usize {
        let count = self.items.len();
        for item in self.items.drain(..) {
            unregister_hidden_hwnd(item.hwnd_raw);
            restore_single_hwnd(item.hwnd_raw);
        }
        for leftover in clear_hidden_registry() {
            restore_single_hwnd(leftover);
        }
        count
    }

    /// Emergency / panic / exit restore: unhides EVERY window ever hidden by Nothing OS.
    pub fn restore_all_emergency() {
        for hwnd_raw in clear_hidden_registry() {
            restore_single_hwnd(hwnd_raw);
        }
    }

    /// Removes entries whose process exited while hidden.
    pub fn prune_closed_windows(&mut self) -> bool {
        let before = self.items.len();
        self.items.retain(|item| {
            let alive = unsafe {
                IsWindow(HWND(item.hwnd_raw as *mut std::ffi::c_void)).as_bool()
            };
            if !alive {
                unregister_hidden_hwnd(item.hwnd_raw);
            }
            alive
        });
        self.items.len() != before
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let mut next_row = None;
        let mut next_hide = false;
        let mut next_restore_all = false;
        let mut next_close = false;

        if self.open {
            let (px, py, pw, ph) = self.panel_rect();
            if x >= px && x <= px + pw && y >= py && y <= py + ph {
                if x >= px + pw - 36.0 && x <= px + pw - 12.0 && y >= py + 12.0 && y <= py + 36.0 {
                    next_close = true;
                } else if x >= px + 14.0
                    && x <= px + pw - 14.0
                    && y >= py + 46.0
                    && y <= py + 84.0
                {
                    next_hide = true;
                } else if !self.items.is_empty() {
                    let list_top = py + 96.0;
                    let visible = self.items.len().min(6);
                    if x >= px + 14.0
                        && x <= px + pw - 14.0
                        && y >= list_top
                        && y < list_top + visible as f32 * 52.0
                    {
                        let idx = ((y - list_top) / 52.0) as usize;
                        if idx < visible {
                            next_row = Some(idx);
                        }
                    } else if x >= px + 14.0
                        && x <= px + pw - 14.0
                        && y >= py + ph - 48.0
                        && y <= py + ph - 12.0
                    {
                        next_restore_all = true;
                    }
                }
            }
        }

        if next_row != self.hovered_row
            || next_hide != self.hovered_hide_btn
            || next_restore_all != self.hovered_restore_all
            || next_close != self.hovered_close
        {
            self.hovered_row = next_row;
            self.hovered_hide_btn = next_hide;
            self.hovered_restore_all = next_restore_all;
            self.hovered_close = next_close;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> HiddenAppsAction {
        if !self.open {
            return HiddenAppsAction::Outside;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return HiddenAppsAction::Outside;
        }
        // Close ×
        if x >= px + pw - 36.0 && x <= px + pw - 12.0 && y >= py + 12.0 && y <= py + 36.0 {
            self.close();
            return HiddenAppsAction::Consumed;
        }
        // Quick "HIDE ACTIVE APP" pill
        if x >= px + 14.0 && x <= px + pw - 14.0 && y >= py + 46.0 && y <= py + 84.0 {
            return HiddenAppsAction::HideActiveRequested;
        }
        // Restore individual hidden app (1-click)
        if !self.items.is_empty() {
            let list_top = py + 96.0;
            let visible = self.items.len().min(6);
            if x >= px + 14.0
                && x <= px + pw - 14.0
                && y >= list_top
                && y < list_top + visible as f32 * 52.0
            {
                let idx = ((y - list_top) / 52.0) as usize;
                if let Some(title) = self.restore_idx(idx) {
                    return HiddenAppsAction::RestoredOne(title);
                }
            }
            // Footer "RESTORE SEMUA" button
            if x >= px + 14.0
                && x <= px + pw - 14.0
                && y >= py + ph - 48.0
                && y <= py + ph - 12.0
            {
                let n = self.restore_all();
                return HiddenAppsAction::RestoredAll(n);
            }
        }
        HiddenAppsAction::Consumed
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if !self.open && alpha <= 0.02 {
            return;
        }
        let a = if self.open { alpha.max(0.05) } else { alpha };
        let (px, py_raw, pw, ph) = self.panel_rect();
        let py = py_raw - (1.0 - a) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * a), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * a), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x15151C, a), None) else { return };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x20202A, a), None) else { return };
            let Ok(circ) = dc.CreateSolidColorBrush(&hex_color(0x1E1E26, a), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, a), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, a), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, a), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, a), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 24.0,
                radiusY: 24.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Header
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px + 22.0, y: py + 24.0 },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &red,
            );
            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = hfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let title = format!("APLIKASI TERSEMBUNYI  ({})", self.items.len());
                let tu: Vec<u16> = title.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &tu, &hfmt, &D2D_RECT_F { left: px + 34.0, top: py + 12.0, right: px + pw - 44.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let close_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 36.0, top: py + 12.0, right: px + pw - 12.0, bottom: py + 36.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&close_rr, if self.hovered_close { &red } else { &card });
            if let Ok(cfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &cfmt, &close_rr.rect, if self.hovered_close { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Hide Active App action pill
            let hide_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 14.0, top: py + 46.0, right: px + pw - 14.0, bottom: py + 84.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&hide_rr, if self.hovered_hide_btn { &white } else { &card });
            dc.DrawRoundedRectangle(&hide_rr, if self.hovered_hide_btn { &red } else { &border }, 1.2, None);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let txt: Vec<u16> = "SEMBUNYIKAN APP AKTIF  ·  CTRL+ALT+H".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &txt, &bfmt, &hide_rr.rect, if self.hovered_hide_btn { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Hidden apps list
            let list_top = py + 96.0;
            let title_fmt = fonts.format(FONT_SANS, 12.5, true, false).ok();
            let sub_fmt = fonts.format(FONT_MONO, 9.5, false, false).ok();
            let pill_fmt = fonts.format(FONT_MONO, 9.5, true, true).ok();

            if self.items.is_empty() {
                if let Some(ref fmt) = sub_fmt {
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let empty: Vec<u16> = "Belum ada jendela disembunyikan · Tetap jalan di latar belakang".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &empty, fmt, &D2D_RECT_F { left: px + 18.0, top: list_top, right: px + pw - 18.0, bottom: list_top + 44.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            } else {
                for (i, item) in self.items.iter().take(6).enumerate() {
                    let ry = list_top + i as f32 * 52.0;
                    let hovered = self.hovered_row == Some(i);
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 14.0, top: ry, right: px + pw - 14.0, bottom: ry + 46.0 },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillRoundedRectangle(&row_rr, if hovered { &card_hover } else { &card });
                    if hovered {
                        dc.DrawRoundedRectangle(&row_rr, &border, 1.0, None);
                    }

                    let icx = px + 36.0;
                    let icy = ry + 23.0;
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 14.0, radiusY: 14.0 }, &circ);
                    let _ = svgs.draw_icon_alpha(dc, &item.icon_svg, icx - 8.0, icy - 8.0, 16.0, "#FFFFFF", a);

                    if let Some(ref fmt) = title_fmt {
                        let tu: Vec<u16> = item.title.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, fmt, &D2D_RECT_F { left: px + 58.0, top: ry + 5.0, right: px + pw - 96.0, bottom: ry + 24.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Some(ref fmt) = sub_fmt {
                        let su: Vec<u16> = item.exe_name.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: px + 58.0, top: ry + 24.0, right: px + pw - 96.0, bottom: ry + 41.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }

                    let restore_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + pw - 88.0, top: ry + 11.0, right: px + pw - 24.0, bottom: ry + 35.0 },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    dc.FillRoundedRectangle(&restore_rr, if hovered { &white } else { &circ });
                    if let Some(ref fmt) = pill_fmt {
                        let bu: Vec<u16> = "BUKA".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &bu, fmt, &restore_rr.rect, if hovered { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }

                // Footer RESTORE SEMUA button
                let ra_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + 14.0, top: py + ph - 48.0, right: px + pw - 14.0, bottom: py + ph - 12.0 },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                dc.FillRoundedRectangle(&ra_rr, if self.hovered_restore_all { &red } else { &card });
                dc.DrawRoundedRectangle(&ra_rr, &red, 1.3, None);
                if let Some(ref fmt) = pill_fmt {
                    let ra: Vec<u16> = "RESTORE SEMUA JENDELA".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &ra, fmt, &ra_rr.rect, if self.hovered_restore_all { &white } else { &red }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
        }
    }
}

impl Drop for HiddenAppsOverlay {
    fn drop(&mut self) {
        if !self.items.is_empty() {
            let _ = self.restore_all();
        }
    }
}

fn restore_single_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn query_exe_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 260];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut sz)
            .is_ok();
        let _ = CloseHandle(h);
        if !ok || sz == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..sz as usize]);
        full.rsplit('\\').next().map(|s| s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_apps_popover_hit_tests_hide_restore_and_restore_all() {
        let mut mgr = HiddenAppsOverlay::new(1920);
        mgr.items.push(HiddenWindow {
            hwnd_raw: 0,
            title: "Discord".to_string(),
            exe_name: "Discord.exe".to_string(),
            icon_svg: "discord".to_string(),
        });
        mgr.items.push(HiddenWindow {
            hwnd_raw: 0,
            title: "Chrome".to_string(),
            exe_name: "chrome.exe".to_string(),
            icon_svg: "chrome".to_string(),
        });
        mgr.open = true;
        let (px, py, pw, ph) = mgr.panel_rect();

        // Hide active button
        assert_eq!(
            mgr.hit_test_click(px + pw * 0.5, py + 64.0),
            HiddenAppsAction::HideActiveRequested
        );
        // Clicking row 0 restores Discord
        assert_eq!(
            mgr.hit_test_click(px + pw * 0.5, py + 116.0),
            HiddenAppsAction::RestoredOne("Discord".to_string())
        );
        assert_eq!(mgr.count(), 1);

        // Clicking RESTORE SEMUA restores remaining Chrome
        let (px2, py2, pw2, ph2) = mgr.panel_rect();
        assert_eq!(
            mgr.hit_test_click(px2 + pw2 * 0.5, py2 + ph2 - 30.0),
            HiddenAppsAction::RestoredAll(1)
        );
        assert_eq!(mgr.count(), 0);
        let _ = ph;
    }

    #[test]
    fn global_hidden_registry_tracks_and_clears_on_emergency() {
        register_hidden_hwnd(0x1111);
        register_hidden_hwnd(0x2222);
        unregister_hidden_hwnd(0x1111);
        let leftover = clear_hidden_registry();
        assert_eq!(leftover, vec![0x2222]);
        assert!(clear_hidden_registry().is_empty());
    }
}
