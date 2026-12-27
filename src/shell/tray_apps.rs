//! Background Tray Apps Popover (Page 12A — Replaces Windows Taskbar `^` Show Hidden Icons).
//! Uses `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` + a filtered `EnumWindows` pass so even
//! elevated / anti-cheat processes (e.g. Riot Vanguard `vgtray.exe`) and closed-to-tray apps
//! with message-only windows are reliably discovered, displayed with authentic Nothing SVGs,
//! focused/launched on click, or terminated cleanly.

use std::collections::HashMap;

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE, SW_SHOW,
};

use crate::config::{COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::alt_tab::map_exe_to_svg;

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const INVALID_HANDLE_VALUE_RAW: isize = -1;
const GRID_COLS: usize = 4;
const GRID_VISIBLE_ROWS: usize = 2;
const GRID_VISIBLE_SLOTS: usize = GRID_COLS * GRID_VISIBLE_ROWS;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> HANDLE;
    fn Process32FirstW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
}

#[derive(Debug, Clone)]
pub struct BackgroundTrayApp {
    pub pid: u32,
    pub hwnd_raw: isize,
    pub name: String,
    pub exe_name: String,
    pub exe_path: Option<String>,
    pub launch_uri: Option<&'static str>,
    pub icon_svg: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAppsAction {
    None,
    Focused(String),
    LaunchTarget(String, String),
    Terminated(String),
}

#[derive(Debug, Clone)]
pub struct BackgroundTrayPopover {
    pub open: bool,
    pub apps: Vec<BackgroundTrayApp>,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
    pub hovered_btn: Option<u8>,
    pub scroll_row: usize,
    pub anim: Spring1D,
    screen_w: u32,
}

/// Canonical known tray/background apps using ONLY authentic downloaded SVGs in `assets/icons/`.
/// Tuple: `(exe_lower, dedup_group, pretty_name, icon_svg, optional_launch_uri)`.
const KNOWN_TRAY_EXES: &[(&str, &str, &str, &str, Option<&str>)] = &[
    ("vgtray.exe", "vanguard", "Vanguard", "riot", None),
    ("riotclientservices.exe", "riot_client", "Riot Client", "riot", None),
    ("riot client.exe", "riot_client", "Riot Client", "riot", None),
    ("riotclientux.exe", "riot_client", "Riot Client", "riot", None),
    ("discord.exe", "discord", "Discord", "discord", Some("discord:")),
    ("discordptb.exe", "discord", "Discord", "discord", Some("discord:")),
    ("discordcanary.exe", "discord", "Discord", "discord", Some("discord:")),
    ("steam.exe", "steam", "Steam", "steam", Some("steam://open/main")),
    ("whatsapp.exe", "whatsapp", "WhatsApp", "whatsapp", Some("whatsapp:")),
    ("whatsapp.root.exe", "whatsapp", "WhatsApp", "whatsapp", Some("whatsapp:")),
    ("nvidia app.exe", "nvidia", "NVIDIA App", "nvidia", None),
    ("nvidia overlay.exe", "nvidia", "NVIDIA App", "nvidia", None),
    ("nvidia share.exe", "nvidia", "NVIDIA App", "nvidia", None),
    ("nvcontainer.exe", "nvidia", "NVIDIA", "nvidia", None),
    ("nvcplui.exe", "nvidia", "NVIDIA", "nvidia", None),
    ("tailscale-ipn.exe", "tailscale", "Tailscale", "tailscale", None),
    ("creative cloud.exe", "adobe_cc", "Adobe CC", "creative_cloud", None),
    ("ccxprocess.exe", "adobe_cc", "Adobe CC", "creative_cloud", None),
    ("teamviewer.exe", "teamviewer", "TeamViewer", "teamviewer", None),
    ("spotify.exe", "spotify", "Spotify", "music", Some("spotify:")),
    ("vlc.exe", "vlc", "VLC Media", "vlc_media", None),
    ("cloudflare warp.exe", "cloudflare", "Cloudflare", "cloudflare", None),
    ("securityhealthsystray.exe", "win_security", "Win Security", "lock", Some("windowsdefender:")),
    ("onedrive.exe", "onedrive", "OneDrive", "files", None),
    ("powertoys.exe", "powertoys", "PowerToys", "settings", None),
    ("powertoys.runner.exe", "powertoys", "PowerToys", "settings", None),
    ("obs64.exe", "obs", "OBS Studio", "video", None),
    ("obs32.exe", "obs", "OBS Studio", "video", None),
    ("sharex.exe", "sharex", "ShareX", "camera", None),
    ("lightshot.exe", "lightshot", "Lightshot", "camera", None),
    ("greenshot.exe", "greenshot", "Greenshot", "camera", None),
    ("7zfm.exe", "7zip", "7-Zip", "archive_7zip", None),
    ("winrar.exe", "winrar", "WinRAR", "winrar", None),
    ("lghub.exe", "lghub", "G HUB", "headphones", None),
    ("lghub_agent.exe", "lghub", "G HUB", "headphones", None),
    ("icue.exe", "icue", "iCUE", "headphones", None),
    ("razer synapse 3.exe", "razer", "Razer", "headphones", None),
    ("rzsynapse.exe", "razer", "Razer", "headphones", None),
    ("rtkauduservice64.exe", "realtek", "Realtek Audio", "speaker", None),
    ("ravbg64.exe", "realtek", "Realtek Audio", "speaker", None),
    ("brave.exe", "brave", "Brave", "browser", None),
    ("chrome.exe", "chrome", "Chrome", "chrome", None),
    ("firefox.exe", "firefox", "Firefox", "firefox", None),
];

const SYSTEM_PROCESS_BLOCKLIST: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "svchost.exe",
    "applicationframehost.exe",
    "textinputhost.exe",
    "shellexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "startmenuexperiencehost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "ctfmon.exe",
    "runtimebroker.exe",
    "conhost.exe",
    "dllhost.exe",
    "systemsettings.exe",
    "lockapp.exe",
    "widgets.exe",
    "widgetservice.exe",
    "msedgewebview2.exe",
    "smartscreen.exe",
    "phoneexperiencehost.exe",
    "audiodg.exe",
    "csrss.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "fontdrvhost.exe",
    "wudfhost.exe",
    "spoolsv.exe",
    "searchindexer.exe",
    "wmiprvse.exe",
    "backgroundtaskhost.exe",
    "system",
    "registry",
    "smss.exe",
    "wininit.exe",
];

impl BackgroundTrayPopover {
    /// Initializes lazily with empty list (`refresh()` only runs when the user opens `^ TRAY`).
    pub fn new(screen_w: u32) -> Self {
        Self {
            open: false,
            apps: Vec::new(),
            selected_idx: 0,
            hovered_idx: None,
            hovered_btn: None,
            scroll_row: 0,
            anim: Spring1D::new(0.0),
            screen_w,
        }
    }

    pub fn refresh(&mut self) {
        self.apps = enumerate_background_tray_apps();
        self.clamp_selection_and_scroll();
    }

    fn max_scroll_row(&self) -> usize {
        let total_rows = self.apps.len().div_ceil(GRID_COLS);
        total_rows.saturating_sub(GRID_VISIBLE_ROWS)
    }

    fn clamp_selection_and_scroll(&mut self) {
        if self.apps.is_empty() {
            self.selected_idx = 0;
            self.scroll_row = 0;
            self.hovered_idx = None;
        } else {
            self.selected_idx = self.selected_idx.min(self.apps.len() - 1);
            self.scroll_row = self.scroll_row.min(self.max_scroll_row());
        }
    }

    pub fn scroll(&mut self, delta_steps: i32) -> bool {
        if !self.open || self.max_scroll_row() == 0 {
            return false;
        }
        let max_row = self.max_scroll_row() as i32;
        let step = if delta_steps > 0 { 1 } else if delta_steps < 0 { -1 } else { 0 };
        let next = (self.scroll_row as i32 + step).clamp(0, max_row) as usize;
        if next != self.scroll_row {
            self.scroll_row = next;
            self.hovered_idx = None;
            true
        } else {
            false
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.scroll_row = 0;
            self.refresh();
        } else {
            self.hovered_idx = None;
            self.hovered_btn = None;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_idx = None;
        self.hovered_btn = None;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
    }

    /// Anchored directly under the Left Pill (`^ TRAY` sits in the Left Pill at top-left).
    pub fn set_screen_size(&mut self, screen_w: u32) {
        self.screen_w = screen_w;
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 468.0_f32.min((self.screen_w as f32 - 32.0).max(360.0));
        let h = 486.0;
        (16.0, 52.0, w, h)
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, _) = self.panel_rect();
        let mut next_idx = None;
        let mut next_btn = None;

        let start = self.scroll_row * GRID_COLS;
        let visible_cnt = self.apps.len().saturating_sub(start).min(GRID_VISIBLE_SLOTS);
        let cell_w = (pw - 48.0 - 30.0) / 4.0;
        for slot in 0..visible_cnt {
            let col = (slot % GRID_COLS) as f32;
            let row = (slot / GRID_COLS) as f32;
            let gx = px + 24.0 + col * (cell_w + 10.0);
            let gy = py + 64.0 + row * 116.0;
            if x >= gx && x <= gx + cell_w && y >= gy && y <= gy + 106.0 {
                next_idx = Some(start + slot);
                break;
            }
        }
        if !self.apps.is_empty() && y >= py + 394.0 && y <= py + 432.0 {
            if x >= px + 36.0 && x <= px + pw * 0.5 - 6.0 {
                next_btn = Some(0);
            } else if x >= px + pw * 0.5 + 6.0 && x <= px + pw - 36.0 {
                next_btn = Some(1);
            }
        }

        if next_idx != self.hovered_idx || next_btn != self.hovered_btn {
            self.hovered_idx = next_idx;
            self.hovered_btn = next_btn;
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

        let start = self.scroll_row * GRID_COLS;
        let visible_cnt = self.apps.len().saturating_sub(start).min(GRID_VISIBLE_SLOTS);
        let cell_w = (pw - 48.0 - 30.0) / 4.0;
        for slot in 0..visible_cnt {
            let col = (slot % GRID_COLS) as f32;
            let row = (slot / GRID_COLS) as f32;
            let gx = px + 24.0 + col * (cell_w + 10.0);
            let gy = py + 64.0 + row * 116.0;
            if x >= gx && x <= gx + cell_w && y >= gy && y <= gy + 106.0 {
                self.selected_idx = start + slot;
                return TrayAppsAction::None;
            }
        }

        // Bottom action buttons: Left = BUKA JENDELA, Right = TUTUP BACKGROUND
        if y >= py + 394.0 && y <= py + 432.0 {
            if let Some(app) = self.apps.get(self.selected_idx).cloned() {
                if x >= px + 36.0 && x <= px + pw * 0.5 - 6.0 {
                    self.close();
                    if app.hwnd_raw != 0 {
                        unsafe {
                            let h = HWND(app.hwnd_raw as *mut std::ffi::c_void);
                            let _ = ShowWindow(h, SW_SHOW);
                            let _ = ShowWindow(h, SW_RESTORE);
                            let _ = SetForegroundWindow(h);
                        }
                        return TrayAppsAction::Focused(app.name);
                    }
                    let target = app
                        .launch_uri
                        .map(|s| s.to_string())
                        .or(app.exe_path)
                        .unwrap_or(app.exe_name);
                    return TrayAppsAction::LaunchTarget(app.name, target);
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
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * alpha), None) else {
                return;
            };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else {
                return;
            };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1E1E27, alpha), None)
            else {
                return;
            };
            let Ok(circ) = dc.CreateSolidColorBrush(&hex_color(0x1E1E25, alpha), None) else {
                return;
            };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None)
            else {
                return;
            };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else {
                return;
            };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else {
                return;
            };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else {
                return;
            };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None)
            else {
                return;
            };
            let Ok(green) =
                dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None)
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
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.3, None);

            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: px + 28.0,
                        y: py + 30.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &red,
            );
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 12.5, true, false) {
                let h: Vec<u16> = "APP BACKGROUND  ·  TRAY".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &nfmt,
                    &D2D_RECT_F {
                        left: px + 42.0,
                        top: py + 20.0,
                        right: px + pw - 110.0,
                        bottom: py + 42.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            let cnt_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + pw - 104.0,
                    top: py + 17.0,
                    right: px + pw - 24.0,
                    bottom: py + 43.0,
                },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillRoundedRectangle(&cnt_rr, &card);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let ct: Vec<u16> = format!("{} AKTIF", self.apps.len()).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ct,
                    &mfmt,
                    &cnt_rr.rect,
                    if self.apps.is_empty() { &muted } else { &green },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if self.apps.is_empty() {
                let empty_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + 24.0,
                        top: py + 64.0,
                        right: px + pw - 24.0,
                        bottom: py + 294.0,
                    },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&empty_rr, &card);
                dc.DrawRoundedRectangle(&empty_rr, &border, 1.0, None);
                let _ = svgs.draw_icon_alpha(
                    dc,
                    "chevron_up",
                    px + pw * 0.5 - 16.0,
                    py + 136.0,
                    32.0,
                    "#9CA3AF",
                    alpha,
                );
                if let Ok(efmt) = fonts.format(FONT_SANS, 12.5, true, true) {
                    let msg: Vec<u16> = "Tidak ada aplikasi background aktif".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &msg,
                        &efmt,
                        &D2D_RECT_F {
                            left: px + 36.0,
                            top: py + 178.0,
                            right: px + pw - 36.0,
                            bottom: py + 206.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(sfmt) = fonts.format(FONT_MONO, 9.5, false, true) {
                    let sub: Vec<u16> = "APP TRAY (DISCORD, STEAM, VANGUARD, NVIDIA, DLL) MUNCUL DI SINI"
                        .encode_utf16()
                        .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &sub,
                        &sfmt,
                        &D2D_RECT_F {
                            left: px + 32.0,
                            top: py + 210.0,
                            right: px + pw - 32.0,
                            bottom: py + 244.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                // 4x2 scrollable grid of background tray apps
                let start = self.scroll_row * GRID_COLS;
                let cell_w = (pw - 48.0 - 30.0) / 4.0;
                let lfmt = fonts.format(FONT_SANS, 10.5, true, true).ok();
                for (slot, app) in self
                    .apps
                    .iter()
                    .skip(start)
                    .take(GRID_VISIBLE_SLOTS)
                    .enumerate()
                {
                    let real_idx = start + slot;
                    let col = (slot % GRID_COLS) as f32;
                    let row = (slot / GRID_COLS) as f32;
                    let gx = px + 24.0 + col * (cell_w + 10.0);
                    let gy = py + 64.0 + row * 116.0;
                    let active = real_idx == self.selected_idx;
                    let hovered = self.hovered_idx == Some(real_idx);
                    let tr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: gx,
                            top: gy,
                            right: gx + cell_w,
                            bottom: gy + 106.0,
                        },
                        radiusX: 20.0,
                        radiusY: 20.0,
                    };
                    dc.FillRoundedRectangle(
                        &tr,
                        if active {
                            &white
                        } else if hovered {
                            &card_hover
                        } else {
                            &card
                        },
                    );
                    dc.DrawRoundedRectangle(
                        &tr,
                        if active {
                            &red
                        } else if hovered {
                            &white
                        } else {
                            &border
                        },
                        if active { 1.8 } else { 1.0 },
                        None,
                    );

                    let icx = gx + cell_w * 0.5;
                    let icy = gy + 40.0;
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: icx, y: icy },
                            radiusX: 23.0,
                            radiusY: 23.0,
                        },
                        if active { &black } else { &circ },
                    );
                    svgs.draw_icon_alpha(
                        dc,
                        app.icon_svg,
                        icx - 11.5,
                        icy - 11.5,
                        23.0,
                        "#FFFFFF",
                        alpha,
                    );
                    if let Some(ref fmt) = lfmt {
                        let lu: Vec<u16> = app.name.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &lu,
                            fmt,
                            &D2D_RECT_F {
                                left: gx + 4.0,
                                top: gy + 74.0,
                                right: gx + cell_w - 4.0,
                                bottom: gy + 98.0,
                            },
                            if active { &black } else { &white },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }

            // Bottom detail action card
            let dcard = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 24.0,
                    top: py + 318.0,
                    right: px + pw - 24.0,
                    bottom: py + 444.0,
                },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&dcard, &card);
            dc.DrawRoundedRectangle(&dcard, &border, 1.0, None);

            if let Some(app) = self.apps.get(self.selected_idx) {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: px + 56.0,
                            y: py + 352.0,
                        },
                        radiusX: 18.0,
                        radiusY: 18.0,
                    },
                    &white,
                );
                svgs.draw_icon_alpha(
                    dc,
                    app.icon_svg,
                    px + 46.0,
                    py + 342.0,
                    20.0,
                    "#000000",
                    alpha,
                );
                if let Ok(sfmt) = fonts.format(FONT_SANS, 13.5, true, false) {
                    let nu: Vec<u16> = app.name.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &nu,
                        &sfmt,
                        &D2D_RECT_F {
                            left: px + 84.0,
                            top: py + 332.0,
                            right: px + pw - 36.0,
                            bottom: py + 354.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                    let status = if app.hwnd_raw != 0 {
                        "JENDELA SIAP"
                    } else {
                        "BACKGROUND TRAY"
                    };
                    let mu: Vec<u16> = format!(
                        "{}  ·  PID {}  ·  {}",
                        app.exe_name.to_uppercase(),
                        app.pid,
                        status
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &mu,
                        &mfmt,
                        &D2D_RECT_F {
                            left: px + 84.0,
                            top: py + 354.0,
                            right: px + pw - 36.0,
                            bottom: py + 372.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let b1 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + 36.0,
                        top: py + 394.0,
                        right: px + pw * 0.5 - 6.0,
                        bottom: py + 430.0,
                    },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                let b2 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + pw * 0.5 + 6.0,
                        top: py + 394.0,
                        right: px + pw - 36.0,
                        bottom: py + 430.0,
                    },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                let b1_hov = self.hovered_btn == Some(0);
                let b2_hov = self.hovered_btn == Some(1);
                dc.FillRoundedRectangle(&b1, &white);
                if b1_hov {
                    dc.DrawRoundedRectangle(&b1, &red, 1.8, None);
                }
                dc.FillRoundedRectangle(&b2, if b2_hov { &red } else { &circ });
                dc.DrawRoundedRectangle(&b2, &red, 1.2, None);
                if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                    let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let t1: Vec<u16> = "BUKA JENDELA".encode_utf16().collect();
                    let t2: Vec<u16> = "TUTUP BACKGROUND".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &t1,
                        &bfmt,
                        &b1.rect,
                        &black,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &t2,
                        &bfmt,
                        &b2.rect,
                        if b2_hov { &white } else { &red },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            if let Ok(ffmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let footer = if self.apps.len() > GRID_VISIBLE_SLOTS {
                    let start = self.scroll_row * GRID_COLS + 1;
                    let end = (start + GRID_VISIBLE_SLOTS - 1).min(self.apps.len());
                    format!(
                        "SCROLL RODA MOUSE ({start}-{end} / {})  ·  ESC: TUTUP",
                        self.apps.len()
                    )
                } else {
                    "KLIK IKON: PILIH  ·  BUKA / TUTUP APP BACKGROUND  ·  ESC: TUTUP".to_string()
                };
                let ft: Vec<u16> = footer.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ft,
                    &ffmt,
                    &D2D_RECT_F {
                        left: px + 18.0,
                        top: py + 454.0,
                        right: px + pw - 18.0,
                        bottom: py + 476.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ProcessSnapshotEntry {
    pub pid: u32,
    pub exe_name: String,
    pub exe_path: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct WindowCandidate {
    pub hwnd_raw: isize,
    pub title: String,
    pub visible: bool,
    pub score: u8,
}

/// Pure helper-HWND classifier so ghost/IME/GDI+/OS helper windows are NEVER selected as app windows.
pub fn is_helper_window(class_name: &str, title: &str) -> bool {
    let cl = class_name.trim().to_ascii_lowercase();
    let tl = title.trim().to_ascii_lowercase();

    if matches!(
        cl.as_str(),
        "ime"
            | "msctfime ui"
            | "gdi+ hook window class"
            | "cicmarshalwndclass"
            | "olemainthreadwndclass"
            | "workerw"
            | "progman"
            | "shell_traywnd"
            | "notifyiconoverflowwindow"
            | "tasklistthumbnailwnd"
            | "mstaskswclass"
            | "ddeserverwindow"
            | "edgeuiinputtopwndclass"
            | "windows.ui.core.corewindow"
    ) {
        return true;
    }

    matches!(
        tl.as_str(),
        "default ime"
            | "msctfime ui"
            | "gdi+ window"
            | "gdi+ hook window"
            | "cicmarshalwnd"
            | "olemainthreadwndname"
            | "dwm notification window"
            | "broadcasteventwindow"
            | "task host window"
            | "hidden window"
            | "dde server window"
            | "mediacontextnotificationwindow"
            | "program manager"
            | "nvidia geforce overlay"
    ) || tl.starts_with("gdi+ window (")
}

fn proc_full_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut sz,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok || sz == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..sz as usize]))
    }
}

fn snapshot_running_processes() -> Vec<ProcessSnapshotEntry> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_invalid() || snap.0 as isize == INVALID_HANDLE_VALUE_RAW {
            return out;
        }
        let mut pe: ProcessEntry32W = std::mem::zeroed();
        pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;

        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let nul_pos = pe
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.sz_exe_file.len());
                let exe_name = String::from_utf16_lossy(&pe.sz_exe_file[..nul_pos]);
                if pe.th32_process_id != 0 && !exe_name.is_empty() {
                    out.push(ProcessSnapshotEntry {
                        pid: pe.th32_process_id,
                        exe_name,
                        exe_path: None,
                    });
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Fast `PID -> exe_name` lookup via `CreateToolhelp32Snapshot` (works even for elevated processes
/// where `OpenProcess` returns `ACCESS_DENIED`).
pub(crate) fn snapshot_pid_exe_map() -> HashMap<u32, String> {
    snapshot_running_processes()
        .into_iter()
        .map(|p| (p.pid, p.exe_name))
        .collect()
}

struct EnumBestWinCtx {
    self_pid: u32,
    best_by_pid: HashMap<u32, WindowCandidate>,
}

unsafe extern "system" fn enum_best_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumBestWinCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == ctx.self_pid {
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

    let mut cls_buf = [0u16; 128];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let class_name = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };

    let tlen = GetWindowTextLengthW(hwnd);
    let title = if tlen > 0 && tlen < 256 {
        let mut tbuf = [0u16; 256];
        let copied = GetWindowTextW(hwnd, &mut tbuf);
        if copied > 0 {
            String::from_utf16_lossy(&tbuf[..copied as usize])
                .trim()
                .to_string()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    if is_helper_window(&class_name, &title) {
        return BOOL(1);
    }

    let visible = IsWindowVisible(hwnd).as_bool();
    let iconic = IsIconic(hwnd).as_bool();
    let mut rect = RECT::default();
    let has_size = GetWindowRect(hwnd, &mut rect).is_ok()
        && (rect.right - rect.left) > 1
        && (rect.bottom - rect.top) > 1;
    if !has_size && !iconic {
        return BOOL(1);
    }

    let has_title = !title.is_empty();
    let score = match (visible, iconic, has_title) {
        (true, false, true) => 4,
        (true, true, true) => 3,
        (false, _, true) => 2,
        (true, _, false) => 1,
        (false, _, false) => 0,
    };
    if score == 0 {
        return BOOL(1);
    }

    let replace = ctx
        .best_by_pid
        .get(&pid)
        .map(|prev| score > prev.score)
        .unwrap_or(true);
    if replace {
        ctx.best_by_pid.insert(
            pid,
            WindowCandidate {
                hwnd_raw: hwnd.0 as isize,
                title,
                visible,
                score,
            },
        );
    }
    BOOL(1)
}

fn collect_best_windows(self_pid: u32) -> HashMap<u32, WindowCandidate> {
    let mut ctx = EnumBestWinCtx {
        self_pid,
        best_by_pid: HashMap::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_best_window_cb),
            LPARAM(&mut ctx as *mut EnumBestWinCtx as isize),
        );
    }
    ctx.best_by_pid
}

/// Pure, unit-testable builder that combines process snapshot + best-window map,
/// deduplicates multi-process apps (keeping the PID with the best real HWND), and appends
/// hidden non-system user apps.
pub(crate) fn build_tray_app_list(
    procs: &[ProcessSnapshotEntry],
    windows_by_pid: &HashMap<u32, WindowCandidate>,
    self_pid: u32,
) -> Vec<BackgroundTrayApp> {
    let mut grouped: HashMap<String, (u8, usize, BackgroundTrayApp)> = HashMap::new();
    let mut order_counter = 0usize;

    // Pass 1: Known real tray/background apps (always discovered even when OpenProcess fails!)
    for p in procs {
        if p.pid == 0 || p.pid == self_pid {
            continue;
        }
        let lower = p.exe_name.to_lowercase();
        if let Some((_, group_key, pretty, svg, uri)) =
            KNOWN_TRAY_EXES.iter().find(|(exe, _, _, _, _)| *exe == lower)
        {
            let win = windows_by_pid.get(&p.pid);
            let hwnd_raw = win.map(|w| w.hwnd_raw).unwrap_or(0);
            let score = win.map(|w| w.score).unwrap_or(0);

            if let Some((best_score, _, existing)) = grouped.get_mut(*group_key) {
                if score > *best_score || (existing.hwnd_raw == 0 && hwnd_raw != 0) {
                    *best_score = score;
                    existing.pid = p.pid;
                    existing.hwnd_raw = hwnd_raw;
                    existing.exe_name = p.exe_name.clone();
                    if p.exe_path.is_some() {
                        existing.exe_path = p.exe_path.clone();
                    }
                } else if existing.exe_path.is_none() && p.exe_path.is_some() {
                    existing.exe_path = p.exe_path.clone();
                }
            } else {
                let ord = order_counter;
                order_counter += 1;
                grouped.insert(
                    (*group_key).to_string(),
                    (
                        score,
                        ord,
                        BackgroundTrayApp {
                            pid: p.pid,
                            hwnd_raw,
                            name: (*pretty).to_string(),
                            exe_name: p.exe_name.clone(),
                            exe_path: p.exe_path.clone(),
                            launch_uri: *uri,
                            icon_svg: svg,
                        },
                    ),
                );
            }
        }
    }

    // Pass 2: Non-system user apps that have a real hidden titled main window
    for p in procs {
        if p.pid == 0 || p.pid == self_pid {
            continue;
        }
        let lower = p.exe_name.to_lowercase();
        if SYSTEM_PROCESS_BLOCKLIST.contains(&lower.as_str())
            || KNOWN_TRAY_EXES.iter().any(|(exe, _, _, _, _)| *exe == lower)
            || grouped.contains_key(&lower)
        {
            continue;
        }
        if let Some(win) = windows_by_pid.get(&p.pid) {
            if !win.visible && win.title.chars().count() >= 3 && win.title.chars().count() <= 80 {
                let short_nm: String = win.title.chars().take(12).collect();
                let ord = order_counter;
                order_counter += 1;
                grouped.insert(
                    lower.clone(),
                    (
                        win.score,
                        ord,
                        BackgroundTrayApp {
                            pid: p.pid,
                            hwnd_raw: win.hwnd_raw,
                            name: short_nm,
                            exe_name: p.exe_name.clone(),
                            exe_path: p.exe_path.clone(),
                            launch_uri: None,
                            icon_svg: map_exe_to_svg(&lower),
                        },
                    ),
                );
            }
        }
    }

    let mut ordered: Vec<(usize, BackgroundTrayApp)> = grouped
        .into_values()
        .map(|(_, ord, app)| (ord, app))
        .collect();
    ordered.sort_by_key(|(ord, _)| *ord);
    ordered.into_iter().map(|(_, app)| app).collect()
}

pub fn enumerate_background_tray_apps() -> Vec<BackgroundTrayApp> {
    let self_pid = unsafe { GetCurrentProcessId() };
    let procs = snapshot_running_processes();
    let windows_by_pid = collect_best_windows(self_pid);
    let mut apps = build_tray_app_list(&procs, &windows_by_pid, self_pid);

    // Lazily query full exe_path ONLY for the few matched tray apps (instead of every OS process!).
    for app in &mut apps {
        if app.exe_path.is_none() {
            app.exe_path = proc_full_path(app.pid);
        }
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_entry_32w_matches_win64_abi_and_snapshot_finds_self() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<ProcessEntry32W>(), 568);

        let self_pid = unsafe { GetCurrentProcessId() };
        let procs = snapshot_running_processes();
        assert!(!procs.is_empty());
        assert!(procs.iter().any(|p| p.pid == self_pid));
    }

    #[test]
    fn filters_helper_and_ime_windows() {
        assert!(is_helper_window("IME", "Default IME"));
        assert!(is_helper_window("MSCTFIME UI", "MSCTFIME UI"));
        assert!(is_helper_window("GDI+ Hook Window Class", "GDI+ Window (discord.exe)"));
        assert!(is_helper_window("Shell_TrayWnd", ""));
        assert!(!is_helper_window("Chrome_WidgetWin_1", "Discord"));
        assert!(!is_helper_window("SDL_app", "Steam"));
    }

    #[test]
    fn deduplicates_multi_process_tray_apps_and_keeps_best_hwnd() {
        let procs = vec![
            ProcessSnapshotEntry {
                pid: 100,
                exe_name: "vgtray.exe".into(),
                exe_path: None, // elevated anti-cheat process where OpenProcess fails!
            },
            ProcessSnapshotEntry {
                pid: 201,
                exe_name: "Discord.exe".into(),
                exe_path: Some(r"C:\Users\u\Discord.exe".into()),
            },
            ProcessSnapshotEntry {
                pid: 202,
                exe_name: "Discord.exe".into(),
                exe_path: Some(r"C:\Users\u\Discord.exe".into()),
            },
            ProcessSnapshotEntry {
                pid: 300,
                exe_name: "SecurityHealthSystray.exe".into(),
                exe_path: None,
            },
        ];
        let mut wins = HashMap::new();
        wins.insert(
            202,
            WindowCandidate {
                hwnd_raw: 0x1234,
                title: "Discord".into(),
                visible: true,
                score: 4,
            },
        );

        let apps = build_tray_app_list(&procs, &wins, 999);
        assert_eq!(apps.len(), 3);

        // Vanguard discovered even with hwnd_raw == 0 and exe_path == None!
        let vg = apps.iter().find(|a| a.name == "Vanguard").unwrap();
        assert_eq!(vg.icon_svg, "riot");
        assert_eq!(vg.pid, 100);

        // Multi-process Discord deduplicated and keeps PID 202 with real HWND 0x1234!
        let dc = apps.iter().find(|a| a.name == "Discord").unwrap();
        assert_eq!(dc.pid, 202);
        assert_eq!(dc.hwnd_raw, 0x1234);
        assert_eq!(dc.launch_uri, Some("discord:"));

        // Windows Security discovered with lock icon and windowsdefender: URI
        let sec = apps.iter().find(|a| a.name == "Win Security").unwrap();
        assert_eq!(sec.icon_svg, "lock");
        assert_eq!(sec.launch_uri, Some("windowsdefender:"));
    }

    #[test]
    fn tray_popover_anchors_left_scrolls_and_launches_closed_to_tray_apps() {
        let mut pop = BackgroundTrayPopover::new(1920);
        // Anchored under Left Pill (x = 16.0, y = 52.0)
        let (px, py, pw, _) = pop.panel_rect();
        assert_eq!(px, 16.0);
        assert_eq!(py, 52.0);

        pop.open = true;
        pop.apps = (0..10)
            .map(|i| BackgroundTrayApp {
                pid: 1000 + i,
                hwnd_raw: 0,
                name: format!("App {i}"),
                exe_name: format!("app{i}.exe"),
                exe_path: Some(format!(r"C:\Apps\app{i}.exe")),
                launch_uri: if i == 0 { Some("discord:") } else { None },
                icon_svg: "discord",
            })
            .collect();

        // Scroll down 1 row (shows indices 4..10)
        assert!(pop.scroll(3));
        assert_eq!(pop.scroll_row, 1);
        assert!(!pop.scroll(3)); // clamped at max row

        // Scroll back to row 0 and click BUKA JENDELA on closed-to-tray Discord -> LaunchTarget
        assert!(pop.scroll(-3));
        assert_eq!(pop.scroll_row, 0);
        pop.selected_idx = 0;
        let act = pop.hit_test_click(px + 60.0, py + 410.0);
        assert_eq!(
            act,
            TrayAppsAction::LaunchTarget("App 0".into(), "discord:".into())
        );
        assert!(!pop.open);
        assert!(pw >= 360.0);
    }
}
