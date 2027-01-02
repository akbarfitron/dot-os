//! Nothing OS Alt+Tab Window Switcher (Page 11A: Dark Transparent Glass + Binary Flip active card).

use std::collections::HashMap;

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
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
use crate::shell::tray_apps::snapshot_pid_exe_map;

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

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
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
                let app_name = pretty_app_name_with_title(&win.exe_name, &win.title);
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
    pretty_app_name_with_title(exe_name, "")
}

pub fn pretty_app_name_with_title(exe_name: &str, title: &str) -> String {
    let lower = exe_name.to_lowercase();
    if lower == "applicationframehost.exe" {
        let tl = title.to_lowercase();
        if tl.contains("whatsapp") {
            return "WhatsApp".to_string();
        } else if tl.contains("photos") || tl.contains("foto") {
            return "Photos".to_string();
        } else if tl.contains("settings") || tl.contains("setelan") {
            return "Settings".to_string();
        } else if tl.contains("store") {
            return "Microsoft Store".to_string();
        } else if tl.contains("calculator") || tl.contains("kalkulator") {
            return "Calculator".to_string();
        } else if tl.contains("clock") || tl.contains("jam") {
            return "Clock".to_string();
        } else if tl.contains("weather") || tl.contains("cuaca") {
            return "Weather".to_string();
        } else if tl.contains("xbox") {
            return "Xbox".to_string();
        } else if !title.trim().is_empty() {
            return title.trim().chars().take(18).collect();
        }
    }
    if lower.contains("valorant") {
        "VALORANT".to_string()
    } else if lower.contains("riotclient") {
        "Riot Client".to_string()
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
    } else if lower.contains("lightroom") {
        "Lightroom".to_string()
    } else if lower.contains("creative cloud") {
        "Adobe CC".to_string()
    } else if lower.contains("cinema 4d") || lower.contains("cinema4d") {
        "Cinema 4D".to_string()
    } else if lower.contains("blender") {
        "Blender".to_string()
    } else if lower.contains("steam") {
        "Steam".to_string()
    } else if lower.contains("spotify") {
        "Spotify".to_string()
    } else if lower.contains("windowsterminal") || lower == "wt.exe" {
        "Terminal".to_string()
    } else if lower.contains("powershell") || lower == "pwsh.exe" {
        "PowerShell".to_string()
    } else if lower.contains("explorer") {
        "File Explorer".to_string()
    } else if lower.contains("antigravity") {
        "Antigravity".to_string()
    } else if lower == "code.exe" || lower.contains("code - insiders") {
        "VS Code".to_string()
    } else if lower.contains("figcraft") {
        "FigCraft".to_string()
    } else if lower.contains("figma") {
        "Figma".to_string()
    } else if lower.contains("obs64") || lower.contains("obs32") {
        "OBS Studio".to_string()
    } else if lower.contains("vlc") {
        "VLC".to_string()
    } else if lower.contains("notepad") {
        "Notepad".to_string()
    } else {
        let stem = exe_name
            .strip_suffix(".exe")
            .or_else(|| exe_name.strip_suffix(".EXE"))
            .unwrap_or(exe_name);
        let mut chars = stem.chars();
        match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
            None => "App".to_string(),
        }
    }
}

pub fn map_exe_to_svg(exe_lower: &str) -> &'static str {
    map_exe_and_title_to_svg(exe_lower, "")
}

/// Maps a running process executable (+ optional window title for UWP `ApplicationFrameHost.exe`)
/// to its exact authentic downloaded SVG stem in `assets/icons/`.
pub fn map_exe_and_title_to_svg(exe_lower: &str, title: &str) -> &'static str {
    let exe = exe_lower.to_lowercase();
    if exe == "applicationframehost.exe" {
        let tl = title.to_lowercase();
        if tl.contains("whatsapp") {
            return "whatsapp";
        } else if tl.contains("photos") || tl.contains("foto") {
            return "gallery";
        } else if tl.contains("settings") || tl.contains("setelan") {
            return "settings";
        } else if tl.contains("store") {
            return "microsoft_store";
        } else if tl.contains("calculator") || tl.contains("kalkulator") {
            return "calculator";
        } else if tl.contains("clock") || tl.contains("jam") {
            return "clock";
        } else if tl.contains("weather") || tl.contains("cuaca") {
            return "weather";
        } else if tl.contains("xbox") {
            return "xbox";
        } else if tl.contains("snipping") {
            return "snipping_tool";
        } else if tl.contains("recorder") || tl.contains("rekam") {
            return "recorder";
        } else if tl.contains("calendar") || tl.contains("kalender") {
            return "calendar";
        }
    }

    if exe.contains("valorant") {
        "valorant"
    } else if exe.contains("riot") || exe.contains("vgtray") {
        "riot"
    } else if exe.contains("whatsapp") {
        "whatsapp"
    } else if exe.contains("discord") {
        "discord"
    } else if exe.contains("brave") || exe.contains("msedge") || exe.contains("opera") {
        "browser"
    } else if exe.contains("chrome") {
        "chrome"
    } else if exe.contains("firefox") {
        "firefox"
    } else if exe.contains("photoshop") {
        "photoshop"
    } else if exe.contains("premiere") {
        "premiere"
    } else if exe.contains("afterfx") || exe.contains("after effects") {
        "after_effects"
    } else if exe.contains("illustrator") {
        "illustrator"
    } else if exe.contains("lightroom") {
        "lightroom"
    } else if exe.contains("creative cloud") || exe.contains("ccxprocess") {
        "creative_cloud"
    } else if exe.contains("cinema 4d") || exe.contains("cinema4d") {
        "cinema4d"
    } else if exe.contains("blender") {
        "blender"
    } else if exe.contains("figcraft") {
        "figcraft"
    } else if exe.contains("artcraft") {
        "artcraft"
    } else if exe.contains("figma") {
        "figma"
    } else if exe.contains("media encoder") {
        "media_encoder"
    } else if exe.contains("maxon") {
        "maxon"
    } else if exe.contains("misterhorse") || exe.contains("mister horse") {
        "mister_horse"
    } else if exe.contains("voicemod") {
        "voicemod"
    } else if exe.contains("claude") {
        "claude"
    } else if exe.contains("chatgpt") {
        "chatgpt"
    } else if exe.contains("antigravity") {
        "antigravity"
    } else if exe.contains("vodka") {
        "vodka"
    } else if exe.contains("netmarble") {
        "netmarble"
    } else if exe.contains("sevenknights") || exe.contains("projectre") {
        "seven_knights"
    } else if exe.contains("silverpalace") {
        "silver_palace"
    } else if exe.contains("windhawk") {
        "windhawk"
    } else if exe.contains("mangodisk") {
        "mangodisk"
    } else if exe.contains("cyberspace") {
        "cyberspace"
    } else if exe.contains("misterdownload") {
        "mister_download"
    } else if exe.contains("tailremote") {
        "tailremote"
    } else if exe.contains("mstsc") {
        "remote_desktop"
    } else if exe.contains("taskmgr") {
        "task_manager"
    } else if exe.contains("regedit") {
        "registry_editor"
    } else if exe.contains("sechealth") || exe.contains("defender") {
        "windows_security"
    } else if exe.contains("realtek") {
        "realtek_audio"
    } else if exe.contains("nothing-os") {
        "nothing_os"
    } else if exe == "code.exe"
        || exe.contains("code - insiders")
        || exe.contains("cursor")
        || exe.contains("windsurf")
        || exe == "devenv.exe"
    {
        "terminal"
    } else if exe.contains("powershell") || exe == "pwsh.exe" {
        "powershell"
    } else if exe.contains("windowsterminal") || exe == "wt.exe" || exe == "cmd.exe" {
        "terminal"
    } else if exe.contains("git") {
        "git"
    } else if exe.contains("python") {
        "python"
    } else if exe.contains("node") {
        "nodejs"
    } else if exe.contains("wsl") || exe.contains("ubuntu") {
        "wsl"
    } else if exe.contains("spotify") {
        "spotify"
    } else if exe.contains("telegram") {
        "telegram"
    } else if exe.contains("zoom") {
        "zoom"
    } else if exe.contains("slack") {
        "slack"
    } else if exe.contains("messenger") {
        "messenger"
    } else if exe.contains("signal") {
        "signal"
    } else if exe.contains("msedge") {
        "microsoft_edge"
    } else if exe.contains("opera") {
        "opera_gx"
    } else if exe.contains("arc.exe") {
        "arc_browser"
    } else if exe.contains("vivaldi") {
        "vivaldi"
    } else if exe.contains("thunderbird") {
        "thunderbird"
    } else if exe.contains("notion") {
        "notion"
    } else if exe.contains("obsidian") {
        "obsidian"
    } else if exe.contains("evernote") {
        "evernote"
    } else if exe.contains("todoist") {
        "todoist"
    } else if exe.contains("anydesk") {
        "anydesk"
    } else if exe.contains("dropbox") {
        "dropbox"
    } else if exe.contains("code.exe") || exe.contains("vscode") {
        "vscode"
    } else if exe.contains("devenv") {
        "visual_studio"
    } else if exe.contains("cursor.exe") {
        "cursor_ide"
    } else if exe.contains("idea64") || exe.contains("intellij") {
        "intellij"
    } else if exe.contains("studio64") {
        "android_studio"
    } else if exe.contains("docker") {
        "docker"
    } else if exe.contains("postman") {
        "postman"
    } else if exe.contains("githubdesktop") {
        "github_desktop"
    } else if exe.contains("sublime_text") {
        "sublime_text"
    } else if exe.contains("notepad++") {
        "notepad_pp"
    } else if exe.contains("obs64") || exe.contains("obs32") {
        "obs_studio"
    } else if exe.contains("resolve.exe") {
        "davinci_resolve"
    } else if exe.contains("audacity") {
        "audacity"
    } else if exe.contains("canva") {
        "canva"
    } else if exe.contains("gimp") {
        "gimp"
    } else if exe.contains("inkscape") {
        "inkscape"
    } else if exe.contains("krita") {
        "krita"
    } else if exe.contains("unity") {
        "unity"
    } else if exe.contains("unrealeditor") {
        "unreal_engine"
    } else if exe.contains("epicgameslauncher") {
        "epic_games"
    } else if exe.contains("eadesktop") {
        "ea_app"
    } else if exe.contains("battle.net") {
        "battlenet"
    } else if exe.contains("upc.exe") || exe.contains("ubisoft") {
        "ubisoft"
    } else if exe.contains("roblox") {
        "roblox"
    } else if exe.contains("minecraft") {
        "minecraft"
    } else if exe.contains("twitch") {
        "twitch"
    } else if exe.contains("radeonsoftware") || exe.contains("amd") {
        "amd_adrenalin"
    } else if exe.contains("msiafterburner") {
        "msi_afterburner"
    } else if exe.contains("lghub") {
        "logitech_ghub"
    } else if exe.contains("razer") {
        "razer_synapse"
    } else if exe.contains("icue") {
        "corsair_icue"
    } else if exe.contains("qbittorrent") {
        "qbittorrent"
    } else if exe.contains("bitwarden") {
        "bitwarden"
    } else if exe.contains("1password") {
        "onepassword"
    } else if exe.contains("nordvpn") {
        "nordvpn"
    } else if exe.contains("protonvpn") {
        "protonvpn"
    } else if exe.contains("stremio") {
        "stremio"
    } else if exe.contains("winword") {
        "microsoft_word"
    } else if exe.contains("excel") {
        "microsoft_excel"
    } else if exe.contains("powerpnt") {
        "microsoft_powerpoint"
    } else if exe.contains("onenote") {
        "microsoft_onenote"
    } else if exe.contains("ms-teams") || exe.contains("teams.exe") {
        "microsoft_teams"
    } else if exe.contains("outlook") {
        "microsoft_outlook"
    } else if exe.contains("onedrive") {
        "microsoft_onedrive"
    } else if exe == "mspaint.exe" {
        "paint"
    } else if exe.contains("cmd.exe") {
        "command_prompt"
    } else if exe.contains("steam") {
        "steam"
    } else if exe.contains("rockstar") {
        "rockstar"
    } else if exe.contains("xbox") {
        "xbox"
    } else if exe.contains("vlc") {
        "vlc_media"
    } else if exe.contains("nvidia") || exe.contains("nvcontainer") || exe.contains("nvcplui") {
        "nvidia"
    } else if exe.contains("tailscale") {
        "tailscale"
    } else if exe.contains("cloudflare") || exe.contains("warp") {
        "cloudflare"
    } else if exe.contains("teamviewer") {
        "teamviewer"
    } else if exe.contains("7z") {
        "archive_7zip"
    } else if exe.contains("winrar") {
        "winrar"
    } else if exe.contains("snipping") || exe.contains("screenclip") {
        "snipping_tool"
    } else if exe.contains("soundrecorder") {
        "sound_recorder"
    } else if exe.contains("photos") {
        "gallery"
    } else if exe.contains("calendar") {
        "calendar"
    } else if exe.contains("notepad") {
        "notes"
    } else if exe.contains("calc") {
        "calculator"
    } else if exe.contains("explorer") {
        "files"
    } else if exe.contains("winstore") {
        "microsoft_store"
    } else if exe.contains("systemsettings") || exe.contains("powertoys") {
        "settings"
    } else if exe.contains("securityhealth") {
        "lock"
    } else if exe.contains("linkedin") {
        "linkedin"
    } else {
        "monitor"
    }
}

/// Returns a canonical deduplication key for a running window so multiple UWP apps hosted under
/// `ApplicationFrameHost.exe` (e.g. WhatsApp, Photos, Settings) NEVER collide into one slot.
pub fn classify_window_dedup_key(exe_name: &str, title: &str) -> String {
    let lower = exe_name.to_lowercase();
    if lower == "applicationframehost.exe" {
        let svg = map_exe_and_title_to_svg(&lower, title);
        if svg != "monitor" {
            return format!("uwp:{svg}");
        }
        let slug: String = title
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(20)
            .collect();
        return format!("uwp:{slug}");
    }
    lower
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
    pid_fallback: Option<HashMap<u32, String>>,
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
    let exe_name = process_exe_name(pid).unwrap_or_else(|| {
        let map = ctx.pid_fallback.get_or_insert_with(snapshot_pid_exe_map);
        map.get(&pid).cloned().unwrap_or_default()
    });
    let icon_svg = map_exe_and_title_to_svg(&exe_name.to_lowercase(), &title).to_string();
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
        pid_fallback: None,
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

/// Mac-style horizontal app slide switcher HUD (`Ctrl+Alt+Left` / `Ctrl+Alt+Right`).
/// Maintains stable window ordering (like macOS Spaces) with critically-damped spring physics,
/// clipped icon-strip glide, and a subtle directional Space-wipe veil.
#[derive(Debug, Clone)]
pub struct AppSlideHud {
    pub windows: Vec<SwitcherWindow>,
    pub active_idx: usize,
    pub anim: Spring1D,
    pub slide_x: Spring1D,
    pub hold_timer: f32,
    veil_timer: f32,
    veil_dir: f32,
    screen_w: u32,
    screen_h: u32,
}

impl AppSlideHud {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self {
            windows: Vec::new(),
            active_idx: 0,
            anim: Spring1D::new(0.0),
            slide_x: Spring1D::new(0.0),
            hold_timer: 0.0,
            veil_timer: 0.0,
            veil_dir: 1.0,
            screen_w: screen_w.max(640),
            screen_h: screen_h.max(480),
        }
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w.max(640);
        self.screen_h = screen_h.max(480);
    }

    pub fn is_active(&self) -> bool {
        self.hold_timer > 0.0 || self.veil_timer > 0.0 || self.anim.value > 0.015
    }

    pub fn slide_step(&mut self, dir: i32, current_fg_hwnd: isize) -> Option<isize> {
        let wins = enumerate_switchable_windows();
        self.slide_step_with_windows(wins, dir, current_fg_hwnd)
    }

    pub fn slide_step_with_windows(
        &mut self,
        mut wins: Vec<SwitcherWindow>,
        dir: i32,
        current_fg_hwnd: isize,
    ) -> Option<isize> {
        if wins.is_empty() {
            return None;
        }
        // Stable Space-like order by HWND so sliding right/left walks every open app cleanly.
        wins.sort_by_key(|w| w.hwnd_raw);
        let len = wins.len();
        let cur = wins
            .iter()
            .position(|w| w.hwnd_raw == current_fg_hwnd)
            .unwrap_or_else(|| self.active_idx.min(len - 1));
        let next = if dir >= 0 {
            (cur + 1) % len
        } else if cur == 0 {
            len - 1
        } else {
            cur - 1
        };
        let target_hwnd = wins[next].hwnd_raw;
        self.windows = wins;
        self.active_idx = next;
        let sign = if dir >= 0 { 1.0 } else { -1.0 };
        self.slide_x.value = (self.slide_x.value * 0.25 + sign * 74.0).clamp(-110.0, 110.0);
        self.slide_x.velocity = 0.0;
        self.slide_x.set_target(0.0);
        self.veil_dir = sign;
        self.veil_timer = 0.24;
        self.hold_timer = 1.25;
        self.anim.set_target(1.0);
        Some(target_hwnd)
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if self.hold_timer > 0.0 {
            self.hold_timer = (self.hold_timer - dt).max(0.0);
            if self.hold_timer == 0.0 {
                self.anim.set_target(0.0);
            }
        }
        if self.veil_timer > 0.0 {
            self.veil_timer = (self.veil_timer - dt).max(0.0);
        }
        let prev_a = self.anim.value;
        let prev_x = self.slide_x.value;
        // Soft critically-damped springs for silky macOS-like fade-in/out & horizontal glide.
        self.anim.step(dt, 175.0, 26.5);
        self.slide_x.step(dt, 210.0, 28.0);
        (self.anim.value - prev_a).abs() > 0.0005
            || (self.slide_x.value - prev_x).abs() > 0.05
            || self.hold_timer > 0.0
            || self.veil_timer > 0.0
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let raw_a = self.anim.value.clamp(0.0, 1.0);
        if raw_a <= 0.015 && self.veil_timer <= 0.001 {
            return;
        }
        let sw = self.screen_w as f32;
        let sh = self.screen_h as f32;

        unsafe {
            // 1. Subtle directional Space-wipe motion veil (gives smooth horizontal slide perception)
            if self.veil_timer > 0.001 {
                let p = 1.0 - (self.veil_timer / 0.24).clamp(0.0, 1.0);
                // Smooth cubic ease-out: 1 - (1 - p)^3
                let ease = 1.0 - (1.0 - p) * (1.0 - p) * (1.0 - p);
                let fade = (1.0 - p) * (1.0 - p);
                let band_w = sw * 0.26;
                let lead_x = if self.veil_dir >= 0.0 {
                    sw * (1.0 - ease)
                } else {
                    sw * ease - band_w
                };
                if let Ok(veil) = dc.CreateSolidColorBrush(&hex_color(0x050508, 0.16 * fade), None)
                {
                    dc.FillRectangle(
                        &D2D_RECT_F {
                            left: lead_x.max(0.0),
                            top: 0.0,
                            right: (lead_x + band_w).min(sw),
                            bottom: sh,
                        },
                        &veil,
                    );
                }
                let edge_x = if self.veil_dir >= 0.0 {
                    lead_x
                } else {
                    lead_x + band_w
                };
                if edge_x >= 0.0 && edge_x <= sw {
                    if let Ok(edge) =
                        dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.28 * fade), None)
                    {
                        dc.FillRectangle(
                            &D2D_RECT_F {
                                left: edge_x - 1.0,
                                top: 0.0,
                                right: edge_x + 1.0,
                                bottom: sh,
                            },
                            &edge,
                        );
                    }
                }
            }

            if raw_a <= 0.015 || self.windows.is_empty() {
                return;
            }
            // Smoothstep opacity + gentle drop-in & scale-up so HUD never pops in abruptly.
            let alpha = raw_a * raw_a * (3.0 - 2.0 * raw_a);
            let len = self.windows.len();
            let active = self.active_idx.min(len - 1);
            let visible = len.min(5);
            let half = visible / 2;
            let slot_w = 56.0;
            let base_pw = (visible as f32 * slot_w + 64.0).max(224.0);
            let scale = 0.93 + 0.07 * alpha;
            let pw = base_pw * scale;
            let ph = 74.0 * scale;
            let px = (sw - pw) * 0.5;
            let py = 78.0 - (1.0 - alpha) * 20.0;

            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x0B0B0F, 0.92 * alpha), None) else {
                return;
            };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None)
            else {
                return;
            };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else {
                return;
            };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else {
                return;
            };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None)
            else {
                return;
            };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x191920, 0.88 * alpha), None)
            else {
                return;
            };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px,
                    top: py,
                    right: px + pw,
                    bottom: py + ph,
                },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.0, None);

            // Clip sliding icon strip cleanly inside pill bounds so icons glide in/out smoothly.
            let clip_rect = D2D_RECT_F {
                left: px + 14.0,
                top: py + 4.0,
                right: px + pw - 14.0,
                bottom: py + ph - 20.0,
            };
            dc.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let center_x = px + pw * 0.5;
            let icon_cy = py + 28.0 * scale;
            let span = (half as isize) + 1;
            for offset in -span..=span {
                let idx = ((active as isize + offset).rem_euclid(len as isize)) as usize;
                let sx = center_x + (offset as f32) * slot_w * scale + self.slide_x.value;
                let dist = ((sx - center_x).abs() / (slot_w * 2.2)).clamp(0.0, 1.0);
                let item_alpha = alpha * (1.0 - dist * 0.72);
                if item_alpha <= 0.04 {
                    continue;
                }
                let is_center = offset == 0;
                let r = (18.5 - dist * 5.0) * scale;
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: sx, y: icon_cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    if is_center { &white } else { &card },
                );
                if is_center {
                    dc.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: sx, y: icon_cy },
                            radiusX: r + 1.5,
                            radiusY: r + 1.5,
                        },
                        &red,
                        1.5,
                        None,
                    );
                }
                let ico_sz = (20.5 - dist * 4.5) * scale;
                let tint = if is_center { "#000000" } else { "#D1D5DB" };
                let _ = svgs.draw_icon_alpha(
                    dc,
                    &self.windows[idx].icon_svg,
                    sx - ico_sz * 0.5,
                    icon_cy - ico_sz * 0.5,
                    ico_sz,
                    tint,
                    item_alpha,
                );
            }
            dc.PopAxisAlignedClip();

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let raw_name = self.windows[active]
                    .exe_name
                    .trim_end_matches(".exe")
                    .to_uppercase();
                let label = format!("◀   {raw_name}  ({}/{})   ▶", active + 1, len);
                let wt: Vec<u16> = label.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &wt,
                    &tfmt,
                    &D2D_RECT_F {
                        left: px + 12.0,
                        top: py + ph - 23.0,
                        right: px + pw - 12.0,
                        bottom: py + ph - 4.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_exes_to_authentic_nothing_svgs() {
        assert_eq!(map_exe_to_svg("valorant-win64-shipping.exe"), "valorant");
        assert_eq!(map_exe_to_svg("riotclientux.exe"), "riot");
        assert_eq!(map_exe_to_svg("whatsapp.exe"), "whatsapp");
        assert_eq!(map_exe_to_svg("brave.exe"), "browser");
        assert_eq!(map_exe_to_svg("photoshop.exe"), "photoshop");
        assert_eq!(map_exe_to_svg("windowsterminal.exe"), "terminal");
        assert_eq!(map_exe_to_svg("code.exe"), "terminal");
        assert_eq!(map_exe_to_svg("antigravity.exe"), "antigravity");
        assert_eq!(map_exe_to_svg("figcraft.exe"), "figcraft");
        assert_eq!(map_exe_to_svg("unknown_custom_app.exe"), "monitor");
        assert_eq!(
            map_exe_and_title_to_svg("applicationframehost.exe", "WhatsApp"),
            "whatsapp"
        );
    }

    #[test]
    fn app_slide_hud_cycles_stably_left_and_right_like_mac_spaces() {
        let mut hud = AppSlideHud::new(1920, 1080);
        let mk = |hwnd: isize, exe: &str| SwitcherWindow {
            hwnd_raw: hwnd,
            title: exe.to_string(),
            exe_name: exe.to_string(),
            icon_svg: "monitor".to_string(),
        };
        let wins = vec![mk(300, "c.exe"), mk(100, "a.exe"), mk(200, "b.exe")];
        // From hwnd 100, slide right -> 200 -> 300 -> wraps to 100
        assert_eq!(hud.slide_step_with_windows(wins.clone(), 1, 100), Some(200));
        assert_eq!(hud.slide_step_with_windows(wins.clone(), 1, 200), Some(300));
        assert_eq!(hud.slide_step_with_windows(wins.clone(), 1, 300), Some(100));
        // From hwnd 100, slide left -> wraps to 300
        assert_eq!(hud.slide_step_with_windows(wins, -1, 100), Some(300));
        assert!(hud.is_active());
    }
}
