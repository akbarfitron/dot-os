//! Background Tray Apps Popover (Page 12A — Replaces Windows Taskbar `^` Show Hidden Icons).
//! Enumerates real running background/tray apps (Discord, Steam, WhatsApp, NVIDIA, Vanguard,
//! Tailscale, Creative Cloud, etc.), lets the user open/focus them or terminate background processes.

use std::collections::HashSet;

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

use crate::config::{COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::alt_tab::map_exe_to_svg;

#[derive(Debug, Clone)]
pub struct BackgroundTrayApp {
    pub pid: u32,
    pub hwnd_raw: isize,
    pub name: String,
    pub exe_name: String,
    pub icon_svg: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAppsAction {
    None,
    Focused(String),
    Terminated(String),
}

#[derive(Debug, Clone)]
pub struct BackgroundTrayPopover {
    pub open: bool,
    pub apps: Vec<BackgroundTrayApp>,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
    pub anim: Spring1D,
    screen_w: u32,
}

const KNOWN_TRAY_EXES: &[(&str, &str, &str)] = &[
    ("vgtray.exe", "Vanguard", "riot"),
    ("riotclientservices.exe", "Riot Client", "riot"),
    ("discord.exe", "Discord", "discord"),
    ("steam.exe", "Steam", "steam"),
    ("whatsapp.exe", "WhatsApp", "whatsapp"),
    ("nvcontainer.exe", "NVIDIA", "nvidia"),
    ("nvidia overlay.exe", "NVIDIA App", "nvidia"),
    ("tailscale-ipn.exe", "Tailscale", "tailscale"),
    ("creative cloud.exe", "Adobe CC", "creative_cloud"),
    ("teamviewer.exe", "TeamViewer", "teamviewer"),
    ("spotify.exe", "Spotify", "music"),
    ("vlc.exe", "VLC Media", "vlc_media"),
    ("cloudflare warp.exe", "Cloudflare", "cloudflare"),
    ("brave.exe", "Brave", "browser"),
    ("chrome.exe", "Chrome", "chrome"),
];

impl BackgroundTrayPopover {
    pub fn new(screen_w: u32) -> Self {
        let mut s = Self {
            open: false,
            apps: Vec::new(),
            selected_idx: 0,
            hovered_idx: None,
            anim: Spring1D::new(0.0),
            screen_w,
        };
        s.refresh();
        s
    }

    pub fn refresh(&mut self) {
        self.apps = enumerate_background_tray_apps();
        if !self.apps.is_empty() {
            self.selected_idx = self.selected_idx.min(self.apps.len() - 1);
        } else {
            self.selected_idx = 0;
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.refresh();
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 468.0_f32.min((self.screen_w as f32 - 32.0).max(360.0));
        let h = 486.0;
        let x = (self.screen_w as f32 - w - 16.0).max(16.0);
        (x, 52.0, w, h)
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, _) = self.panel_rect();
        let mut next = None;
        let cell_w = (pw - 48.0 - 30.0) / 4.0;
        for idx in 0..self.apps.len().min(8) {
            let col = (idx % 4) as f32;
            let row = (idx / 4) as f32;
            let gx = px + 24.0 + col * (cell_w + 10.0);
            let gy = py + 64.0 + row * 116.0;
            if x >= gx && x <= gx + cell_w && y >= gy && y <= gy + 106.0 {
                next = Some(idx);
                break;
            }
        }
        if next != self.hovered_idx {
            self.hovered_idx = next;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> TrayAppsAction {
        if !self.open {
            return TrayAppsAction::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return TrayAppsAction::None;
        }
        // Grid click selects app
        let cell_w = (pw - 48.0 - 30.0) / 4.0;
        for idx in 0..self.apps.len().min(8) {
            let col = (idx % 4) as f32;
            let row = (idx / 4) as f32;
            let gx = px + 24.0 + col * (cell_w + 10.0);
            let gy = py + 64.0 + row * 116.0;
            if x >= gx && x <= gx + cell_w && y >= gy && y <= gy + 106.0 {
                self.selected_idx = idx;
                return TrayAppsAction::None;
            }
        }
        // Bottom action buttons (Open vs End Background)
        if y >= py + 394.0 && y <= py + 432.0 {
            if let Some(app) = self.apps.get(self.selected_idx).cloned() {
                if x >= px + 36.0 && x <= px + pw * 0.5 - 6.0 {
                    if app.hwnd_raw != 0 {
                        unsafe {
                            let h = HWND(app.hwnd_raw as *mut std::ffi::c_void);
                            let _ = ShowWindow(h, SW_SHOW);
                            let _ = ShowWindow(h, SW_RESTORE);
                            let _ = SetForegroundWindow(h);
                        }
                    }
                    self.close();
                    return TrayAppsAction::Focused(app.name);
                } else if x >= px + pw * 0.5 + 6.0 && x <= px + pw - 36.0 {
                    unsafe {
                        if let Ok(proc_h) = OpenProcess(PROCESS_TERMINATE, false, app.pid) {
                            let _ = TerminateProcess(proc_h, 0);
                            let _ = CloseHandle(proc_h);
                        }
                    }
                    self.refresh();
                    return TrayAppsAction::Terminated(app.name);
                }
            }
        }
        TrayAppsAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py - (1.0 - alpha) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(circ) = dc.CreateSolidColorBrush(&hex_color(0x1E1E25, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.3, None);

            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 28.0, y: py + 30.0 }, radiusX: 4.0, radiusY: 4.0 }, &red);
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 12.5, true, false) {
                let h: Vec<u16> = "APP BACKGROUND  ·  TRAY".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &nfmt, &D2D_RECT_F { left: px + 42.0, top: py + 20.0, right: px + pw - 110.0, bottom: py + 42.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let cnt_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 104.0, top: py + 17.0, right: px + pw - 24.0, bottom: py + 43.0 },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillRoundedRectangle(&cnt_rr, &card);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let ct: Vec<u16> = format!("{} AKTIF", self.apps.len()).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &ct, &mfmt, &cnt_rr.rect, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // 4x2 grid of background tray apps
            let cell_w = (pw - 48.0 - 30.0) / 4.0;
            let lfmt = fonts.format(FONT_SANS, 10.5, true, true).ok();
            for (idx, app) in self.apps.iter().take(8).enumerate() {
                let col = (idx % 4) as f32;
                let row = (idx / 4) as f32;
                let gx = px + 24.0 + col * (cell_w + 10.0);
                let gy = py + 64.0 + row * 116.0;
                let active = idx == self.selected_idx;
                let hovered = self.hovered_idx == Some(idx);
                let tr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: gx, top: gy, right: gx + cell_w, bottom: gy + 106.0 },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&tr, if active { &white } else { &card });
                dc.DrawRoundedRectangle(&tr, if active { &red } else if hovered { &white } else { &border }, if active { 1.8 } else { 1.0 }, None);

                let icx = gx + cell_w * 0.5;
                let icy = gy + 40.0;
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 23.0, radiusY: 23.0 }, if active { &black } else { &circ });
                svgs.draw_icon_alpha(dc, app.icon_svg, icx - 11.5, icy - 11.5, 23.0, "#FFFFFF", alpha);
                if let Some(ref fmt) = lfmt {
                    let lu: Vec<u16> = app.name.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &D2D_RECT_F { left: gx + 4.0, top: gy + 74.0, right: gx + cell_w - 4.0, bottom: gy + 98.0 }, if active { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Bottom detail action card
            let dcard = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 24.0, top: py + 318.0, right: px + pw - 24.0, bottom: py + 444.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&dcard, &card);
            dc.DrawRoundedRectangle(&dcard, &border, 1.0, None);

            if let Some(app) = self.apps.get(self.selected_idx) {
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 56.0, y: py + 352.0 }, radiusX: 18.0, radiusY: 18.0 }, &white);
                svgs.draw_icon_alpha(dc, app.icon_svg, px + 46.0, py + 342.0, 20.0, "#000000", alpha);
                if let Ok(sfmt) = fonts.format(FONT_SANS, 13.5, true, false) {
                    let nu: Vec<u16> = app.name.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &nu, &sfmt, &D2D_RECT_F { left: px + 84.0, top: py + 332.0, right: px + pw - 36.0, bottom: py + 354.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                    let mu: Vec<u16> = format!("{}  ·  PID {}", app.exe_name.to_uppercase(), app.pid).encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &mu, &mfmt, &D2D_RECT_F { left: px + 84.0, top: py + 354.0, right: px + pw - 36.0, bottom: py + 372.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }

                let b1 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + 36.0, top: py + 394.0, right: px + pw * 0.5 - 6.0, bottom: py + 430.0 },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                let b2 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + pw * 0.5 + 6.0, top: py + 394.0, right: px + pw - 36.0, bottom: py + 430.0 },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                dc.FillRoundedRectangle(&b1, &white);
                dc.FillRoundedRectangle(&b2, &circ);
                dc.DrawRoundedRectangle(&b2, &red, 1.2, None);
                if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                    let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let t1: Vec<u16> = "BUKA JENDELA".encode_utf16().collect();
                    let t2: Vec<u16> = "TUTUP BACKGROUND".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &t1, &bfmt, &b1.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    ID2D1RenderTarget::DrawText(dc, &t2, &bfmt, &b2.rect, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            if let Ok(ffmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let ft: Vec<u16> = "KLIK IKON: PILIH  ·  BUKA / TUTUP APP BACKGROUND  ·  ESC: TUTUP".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &ft, &ffmt, &D2D_RECT_F { left: px + 18.0, top: py + 454.0, right: px + pw - 18.0, bottom: py + 476.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

struct EnumTrayCtx {
    self_pid: u32,
    seen_exes: HashSet<String>,
    out: Vec<BackgroundTrayApp>,
}

unsafe extern "system" fn enum_tray_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumTrayCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }
    let Some(exe) = proc_exe(pid) else {
        return BOOL(1);
    };
    let lower = exe.to_lowercase();
    if ctx.seen_exes.contains(&lower) {
        return BOOL(1);
    }
    if let Some((_, pretty, svg)) = KNOWN_TRAY_EXES.iter().find(|(k, _, _)| *k == lower) {
        ctx.seen_exes.insert(lower);
        ctx.out.push(BackgroundTrayApp {
            pid,
            hwnd_raw: hwnd.0 as isize,
            name: (*pretty).to_string(),
            exe_name: exe,
            icon_svg: svg,
        });
        return BOOL(1);
    }
    // Also include hidden non-system user apps that have a window title
    if !IsWindowVisible(hwnd).as_bool() && ctx.out.len() < 12 {
        let len = GetWindowTextLengthW(hwnd);
        if len > 2 && len < 80 {
            let mut buf = vec![0u16; (len + 1) as usize];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 {
                let title = String::from_utf16_lossy(&buf[..n as usize]).trim().to_string();
                if !title.is_empty()
                    && !matches!(
                        lower.as_str(),
                        "explorer.exe" | "dwm.exe" | "svchost.exe" | "applicationframehost.exe" | "textinputhost.exe" | "shellexperiencehost.exe" | "searchhost.exe" | "startmenuexperiencehost.exe"
                    )
                {
                    ctx.seen_exes.insert(lower.clone());
                    let short_nm: String = title.chars().take(12).collect();
                    ctx.out.push(BackgroundTrayApp {
                        pid,
                        hwnd_raw: hwnd.0 as isize,
                        name: short_nm,
                        exe_name: exe,
                        icon_svg: map_exe_to_svg(&lower),
                    });
                }
            }
        }
    }
    BOOL(1)
}

fn proc_exe(pid: u32) -> Option<String> {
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

pub fn enumerate_background_tray_apps() -> Vec<BackgroundTrayApp> {
    let mut ctx = EnumTrayCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        seen_exes: HashSet::new(),
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_tray_cb), LPARAM(&mut ctx as *mut EnumTrayCtx as isize));
    }
    ctx.out
}
