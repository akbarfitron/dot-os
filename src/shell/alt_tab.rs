//! Nothing OS Alt+Tab Window Switcher (Page 11A: Dark Transparent Glass + Binary Flip active card).

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, SW_RESTORE, WM_CLOSE, WS_EX_TOOLWINDOW,
};

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::thumb::WindowThumbnailCache;

#[derive(Debug, Clone)]
pub struct SwitcherWindow {
    pub hwnd_raw: isize,
    pub title: String,
    pub exe_name: String,
    pub icon_svg: String,
}

#[derive(Debug, Clone)]
pub struct AltTabSwitcher {
    pub open: bool,
    pub windows: Vec<SwitcherWindow>,
    pub selected_idx: usize,
    pub hovered_slot: Option<usize>,
    pub hovered_close_slot: Option<usize>,
    pub anim: Spring1D,
    screen_w: u32,
    screen_h: u32,
}

impl AltTabSwitcher {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self {
            open: false,
            windows: Vec::new(),
            selected_idx: 0,
            hovered_slot: None,
            hovered_close_slot: None,
            anim: Spring1D::new(0.0),
            screen_w,
            screen_h,
        }
    }

    pub fn open_and_step(&mut self, reverse: bool) {
        if !self.open {
            self.windows = enumerate_switchable_windows();
            if self.windows.is_empty() {
                return;
            }
            self.open = true;
            self.selected_idx = if self.windows.len() > 1 {
                if reverse { self.windows.len() - 1 } else { 1 }
            } else {
                0
            };
            self.anim.set_target(1.0);
        } else if !self.windows.is_empty() {
            if reverse {
                self.selected_idx = if self.selected_idx == 0 {
                    self.windows.len() - 1
                } else {
                    self.selected_idx - 1
                };
            } else {
                self.selected_idx = (self.selected_idx + 1) % self.windows.len();
            }
        }
    }

    pub fn commit(&mut self) {
        if !self.open {
            return;
        }
        if let Some(win) = self.windows.get(self.selected_idx) {
            focus_hwnd(win.hwnd_raw);
        }
        self.close();
    }

    pub fn close_selected_window(&mut self) {
        if !self.open || self.windows.is_empty() {
            return;
        }
        if let Some(win) = self.windows.get(self.selected_idx) {
            unsafe {
                let _ = PostMessageW(
                    HWND(win.hwnd_raw as *mut std::ffi::c_void),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        self.windows.remove(self.selected_idx);
        if self.windows.is_empty() {
            self.close();
        } else {
            self.selected_idx = self.selected_idx.min(self.windows.len() - 1);
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_slot = None;
        self.hovered_close_slot = None;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let mut next_slot = None;
        let mut next_close = None;
        if self.open && !self.windows.is_empty() {
            let (px, py, pw, _) = self.panel_rect();
            let start = self.visible_slice_start();
            let count = self.windows.len().saturating_sub(start).min(5);
            let gap = 14.0;
            let cw = ((pw - 56.0) - gap * 4.0) / 5.0;
            let cy = py + 68.0;
            let ch = 214.0;
            if y >= cy && y <= cy + ch {
                for i in 0..count {
                    let cx = px + 28.0 + i as f32 * (cw + gap);
                    if x >= cx && x <= cx + cw {
                        next_slot = Some(i);
                        if x >= cx + cw - 30.0 && y <= cy + 34.0 {
                            next_close = Some(i);
                        }
                        break;
                    }
                }
            }
        }
        if next_slot != self.hovered_slot || next_close != self.hovered_close_slot {
            self.hovered_slot = next_slot;
            self.hovered_close_slot = next_close;
            true
        } else {
            false
        }
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 320.0, 28.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 980.0_f32.min((self.screen_w as f32 - 48.0).max(520.0));
        let h = 356.0;
        let x = (self.screen_w as f32 - w) * 0.5;
        let y = (self.screen_h as f32 - h) * 0.46;
        (x, y.max(64.0), w, h)
    }

    fn visible_slice_start(&self) -> usize {
        if self.windows.len() <= 5 || self.selected_idx < 3 {
            0
        } else {
            (self.selected_idx - 2).min(self.windows.len().saturating_sub(5))
        }
    }

    /// Handles mouse click inside the Alt+Tab modal. Returns true if click was consumed.
    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            self.close();
            return true;
        }
        let start = self.visible_slice_start();
        let count = self.windows.len().saturating_sub(start).min(5);
        if count == 0 {
            return true;
        }
        let gap = 14.0;
        let cw = ((pw - 56.0) - gap * 4.0) / 5.0;
        let cy = py + 68.0;
        let ch = 214.0;
        if y >= cy && y <= cy + ch {
            for i in 0..count {
                let cx = px + 28.0 + i as f32 * (cw + gap);
                if x >= cx && x <= cx + cw {
                    let real_idx = start + i;
                    self.selected_idx = real_idx;
                    // Top-right close button × inside card
                    if x >= cx + cw - 30.0 && y <= cy + 34.0 {
                        self.close_selected_window();
                    } else {
                        self.commit();
                    }
                    return true;
                }
            }
        }
        true
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        thumbs: &WindowThumbnailCache,
    ) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 || self.windows.is_empty() {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.94 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.24 * alpha), None) else { return };
            let Ok(card_dark) = dc.CreateSolidColorBrush(&hex_color(0x131318, alpha), None) else { return };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1D1D25, alpha), None) else { return };
            let Ok(prev_dark) = dc.CreateSolidColorBrush(&hex_color(0x0A0A0D, alpha), None) else { return };
            let Ok(pill_dark) = dc.CreateSolidColorBrush(&hex_color(0x17171D, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.10 * alpha), None) else { return };
            let Ok(hover_rim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.45 * alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.3, None);

            // Header
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 32.0, y: py + 34.0 }, radiusX: 4.0, radiusY: 4.0 },
                &red,
            );
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 13.0, true, false) {
                let h: Vec<u16> = "BERALIH JENDELA  ·  ALT + TAB".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &nfmt, &D2D_RECT_F { left: px + 46.0, top: py + 24.0, right: px + pw - 180.0, bottom: py + 46.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let cnt_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 156.0, top: py + 20.0, right: px + pw - 28.0, bottom: py + 48.0 },
                radiusX: 14.0,
                radiusY: 14.0,
            };
            dc.FillRoundedRectangle(&cnt_rr, &pill_dark);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let ctxt: Vec<u16> = format!("{} JENDELA AKTIF", self.windows.len()).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &ctxt, &mfmt, &cnt_rr.rect, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Up to 5 cards
            let start = self.visible_slice_start();
            let gap = 14.0;
            let cw = ((pw - 56.0) - gap * 4.0) / 5.0;
            let cy = py + 68.0;
            let ch = 214.0;
            let title_fmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
            let sub_fmt = fonts.format(FONT_MONO, 9.0, false, false).ok();
            let tag_fmt = fonts.format(FONT_MONO, 9.5, true, false).ok();

            for (slot, win) in self.windows.iter().skip(start).take(5).enumerate() {
                let real_idx = start + slot;
                let active = real_idx == self.selected_idx;
                let hovered = self.hovered_slot == Some(slot);
                let close_hovered = self.hovered_close_slot == Some(slot);
                let cx = px + 28.0 + slot as f32 * (cw + gap);
                let cr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: cx, top: cy, right: cx + cw, bottom: cy + ch },
                    radiusX: 22.0,
                    radiusY: 22.0,
                };
                dc.FillRoundedRectangle(
                    &cr,
                    if active {
                        &white
                    } else if hovered {
                        &card_hover
                    } else {
                        &card_dark
                    },
                );
                dc.DrawRoundedRectangle(
                    &cr,
                    if active {
                        &red
                    } else if hovered {
                        &hover_rim
                    } else {
                        &border
                    },
                    if active { 2.0 } else if hovered { 1.4 } else { 1.0 },
                    None,
                );

                // App icon circle top-left
                let icx = cx + 27.0;
                let icy = cy + 27.0;
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 15.0, radiusY: 15.0 }, if active { &black } else { &pill_dark });
                svgs.draw_icon_alpha(dc, &win.icon_svg, icx - 8.5, icy - 8.5, 17.0, "#FFFFFF", alpha);

                // Main heading: clean App Name FIRST; subtitle: window tab/document title
                let app_name = pretty_app_name(&win.exe_name);
                if let Some(ref fmt) = title_fmt {
                    let short_app: String = app_name.chars().take(16).collect();
                    let tu: Vec<u16> = short_app.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &tu, fmt, &D2D_RECT_F { left: cx + 48.0, top: cy + 12.0, right: cx + cw - 30.0, bottom: cy + 28.0 }, if active { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                if let Some(ref fmt) = sub_fmt {
                    let short_sub: String = win.title.chars().take(20).collect();
                    let su: Vec<u16> = short_sub.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: cx + 48.0, top: cy + 29.0, right: cx + cw - 28.0, bottom: cy + 43.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                if close_hovered {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx + cw - 16.0, y: cy + 20.0 },
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &red,
                    );
                }
                if let Ok(close_fmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                    let xu: Vec<u16> = "×".encode_utf16().collect();
                    let x_brush = if close_hovered {
                        &white
                    } else if active {
                        &black
                    } else {
                        &muted
                    };
                    ID2D1RenderTarget::DrawText(dc, &xu, &close_fmt, &D2D_RECT_F { left: cx + cw - 26.0, top: cy + 10.0, right: cx + cw - 6.0, bottom: cy + 30.0 }, x_brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }

                // Real live window preview thumbnail (fallback to wireframe + SVG if minimized)
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: cx + 12.0, top: cy + 54.0, right: cx + cw - 12.0, bottom: cy + 172.0 },
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                dc.FillRoundedRectangle(&pr, &prev_dark);
                let inset = D2D_RECT_F {
                    left: pr.rect.left + 4.0,
                    top: pr.rect.top + 4.0,
                    right: pr.rect.right - 4.0,
                    bottom: pr.rect.bottom - 4.0,
                };
                if !thumbs.draw_thumbnail(dc, win.hwnd_raw, inset, alpha) {
                    dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx + 22.0, top: cy + 64.0, right: cx + cw - 22.0, bottom: cy + 74.0 }, radiusX: 5.0, radiusY: 5.0 }, &dim);
                    svgs.draw_icon_alpha(dc, &win.icon_svg, cx + cw * 0.5 - 16.0, cy + 102.0, 32.0, "#FFFFFF", alpha);
                }

                // Bottom status indicator
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + 17.0, y: cy + 191.0 }, radiusX: 3.0, radiusY: 3.0 }, if active { &red } else { &dim });
                if let Some(ref fmt) = tag_fmt {
                    let st = if active { "AKTIF · ENTER".to_string() } else { format!("ALT + {}", real_idx + 1) };
                    let su: Vec<u16> = st.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: cx + 26.0, top: cy + 184.0, right: cx + cw - 12.0, bottom: cy + 202.0 }, if active { &red } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Bottom shortcut bar
            let ftr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 28.0, top: py + 300.0, right: px + pw - 28.0, bottom: py + 336.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&ftr, &pill_dark);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let ft: Vec<u16> = "TAB : PINDAH   ·   LEPAS ALT / ENTER : BUKA   ·   Q / KLIK × : TUTUP   ·   ESC : BATAL".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &ft, &mfmt, &ftr.rect, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

pub fn pretty_app_name(exe_name: &str) -> String {
    let lower = exe_name.to_lowercase();
    if lower.contains("valorant") {
        "VALORANT".to_string()
    } else if lower.contains("brave") {
        "Brave".to_string()
    } else if lower.contains("chrome") {
        "Chrome".to_string()
    } else if lower.contains("msedge") {
        "Edge".to_string()
    } else if lower.contains("firefox") {
        "Firefox".to_string()
    } else if lower.contains("discord") {
        "Discord".to_string()
    } else if lower.contains("whatsapp") {
        "WhatsApp".to_string()
    } else if lower.contains("photoshop") {
        "Photoshop".to_string()
    } else if lower.contains("premiere") {
        "Premiere Pro".to_string()
    } else if lower.contains("afterfx") {
        "After Effects".to_string()
    } else if lower.contains("illustrator") {
        "Illustrator".to_string()
    } else if lower.contains("blender") {
        "Blender".to_string()
    } else if lower.contains("steam") {
        "Steam".to_string()
    } else if lower.contains("spotify") {
        "Spotify".to_string()
    } else if lower.contains("windowsterminal") || lower == "wt.exe" {
        "Terminal".to_string()
    } else if lower.contains("explorer") {
        "File Explorer".to_string()
    } else if lower.contains("antigravity") {
        "Antigravity".to_string()
    } else if lower.contains("code") {
        "VS Code".to_string()
    } else if lower.contains("figcraft") {
        "FigCraft".to_string()
    } else if lower.contains("vlc") {
        "VLC".to_string()
    } else if lower.contains("notepad") {
        "Notepad".to_string()
    } else {
        let stem = exe_name.strip_suffix(".exe").or_else(|| exe_name.strip_suffix(".EXE")).unwrap_or(exe_name);
        let mut chars = stem.chars();
        match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
            None => "App".to_string(),
        }
    }
}

pub fn map_exe_to_svg(exe_lower: &str) -> &'static str {
    if exe_lower.contains("valorant") || exe_lower.contains("riot") {
        "valorant"
    } else if exe_lower.contains("whatsapp") {
        "whatsapp"
    } else if exe_lower.contains("discord") {
        "discord"
    } else if exe_lower.contains("brave") || exe_lower.contains("msedge") {
        "browser"
    } else if exe_lower.contains("chrome") {
        "chrome"
    } else if exe_lower.contains("firefox") {
        "firefox"
    } else if exe_lower.contains("photoshop") {
        "photoshop"
    } else if exe_lower.contains("premiere") {
        "premiere"
    } else if exe_lower.contains("afterfx") {
        "after_effects"
    } else if exe_lower.contains("illustrator") {
        "illustrator"
    } else if exe_lower.contains("blender") {
        "blender"
    } else if exe_lower.contains("spotify") {
        "music"
    } else if exe_lower.contains("steam") {
        "steam"
    } else if exe_lower.contains("vlc") {
        "vlc_media"
    } else if exe_lower.contains("windowsterminal") || exe_lower.contains("wt.exe") || exe_lower.contains("cmd") || exe_lower.contains("powershell") {
        "terminal"
    } else if exe_lower.contains("notepad") {
        "notes"
    } else if exe_lower.contains("calc") {
        "calculator"
    } else if exe_lower.contains("explorer") {
        "files"
    } else if exe_lower.contains("systemsettings") {
        "settings"
    } else {
        "files"
    }
}

fn focus_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

struct EnumCtx {
    self_pid: u32,
    out: Vec<SwitcherWindow>,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }
    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        (&mut cloaked as *mut u32).cast(),
        std::mem::size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return BOOL(1);
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
    if title.is_empty() || title == "Program Manager" {
        return BOOL(1);
    }
    let exe_name = process_exe_name(pid).unwrap_or_else(|| "app.exe".to_string());
    let icon_svg = map_exe_to_svg(&exe_name.to_lowercase()).to_string();
    ctx.out.push(SwitcherWindow {
        hwnd_raw: hwnd.0 as isize,
        title,
        exe_name,
        icon_svg,
    });
    BOOL(1)
}

fn process_exe_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 260];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut sz).is_ok();
        let _ = CloseHandle(h);
        if !ok || sz == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..sz as usize]);
        full.rsplit('\\').next().map(|s| s.to_string())
    }
}

pub fn enumerate_switchable_windows() -> Vec<SwitcherWindow> {
    let mut ctx = EnumCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_cb),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }
    ctx.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_exes_to_authentic_nothing_svgs() {
        assert_eq!(map_exe_to_svg("valorant-win64-shipping.exe"), "valorant");
        assert_eq!(map_exe_to_svg("whatsapp.exe"), "whatsapp");
        assert_eq!(map_exe_to_svg("brave.exe"), "browser");
        assert_eq!(map_exe_to_svg("photoshop.exe"), "photoshop");
        assert_eq!(map_exe_to_svg("windowsterminal.exe"), "terminal");
    }
}
