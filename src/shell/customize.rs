//! Dedicated `Customize Nothing` Studio & `Profil & RAM` Hardware Dashboard
//! (Real PC Specs + Live RAM / Nothing OS Footprint + 4 Icon Variants + Glass/Font/Lockscreen + Atlas RAM Optimizer).

use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::config::{
    tr, AppConfig, FontMode, IconVariant, Language, LockClockStyle, COLOR_NOTHING_RED,
    COLOR_WHATSAPP_GREEN,
};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::optimizer::{DebloatSelection, TweakId, DEBLOAT_APPS, DEBLOAT_SERVICES};

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    fn K32GetProcessMemoryInfo(
        process: HANDLE,
        ppsmem_counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
}

#[derive(Debug, Clone)]
pub struct PcSpecs {
    pub cpu: String,
    pub gpu: String,
    pub os_version: String,
    pub display: String,
}

#[derive(Debug, Clone, Copy)]
pub struct LiveRamStats {
    pub total_gb: f32,
    pub used_gb: f32,
    pub avail_gb: f32,
    pub load_pct: u32,
    pub app_ram_mb: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CustomizeAction {
    None,
    SetIconVariant(IconVariant),
    SetFontMode(FontMode),
    SetLockClockStyle(LockClockStyle),
    SetLanguage(Language),
    SetDockOpacity(f32),
    SetUiScale(f32),
    ApplyAtlasTweaks,
    RestoreWindowsDefaults,
    ApplySingleTweak(TweakId),
    RunDebloat(DebloatSelection),
    RestoreDebloatDefaults,
    OpenWidgetPicker,
    ToggleDesktopWidgets,
    CheckOrInstallUpdate,
}

const SIDEBAR_ITEMS: [&str; 5] = [
    "Profil & RAM",
    "Gaya & Ikon",
    "Dock & Glass",
    "Font & Layar Kunci",
    "Debloat Windows",
];

const SIDEBAR_ITEMS_EN: [&str; 5] = [
    "Profile & RAM",
    "Style & Icons",
    "Dock & Glass",
    "Font & Lockscreen",
    "Windows Debloat",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebloatMode {
    Full,
    Customize,
}

const RAM_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct CustomizeStudio {
    pub open: bool,
    pub anim: Spring1D,
    pub active_section: usize,
    pub icon_variant: IconVariant,
    pub font_mode: FontMode,
    pub lock_clock_style: LockClockStyle,
    pub lang: Language,
    pub dock_opacity: f32,
    pub ui_scale: f32,
    pub status_line: String,
    pub dragging_opacity: bool,
    pub dragging_scale: bool,
    pub dragging_window: bool,
    window_pos: Option<(f32, f32)>,
    drag_offset: (f32, f32),
    pub hovered_zone: Option<u8>,
    pub widgets_enabled: bool,
    pub debloat_mode: DebloatMode,
    pub debloat_selection: DebloatSelection,
    pub debloat_busy: bool,
    pub update_available: Option<String>,
    pub update_busy: bool,
    pub specs: PcSpecs,
    pub ram: LiveRamStats,
    last_ram_poll: Instant,
    screen_w: u32,
    screen_h: u32,
}

impl CustomizeStudio {
    pub fn new(screen_w: u32, screen_h: u32, cfg: &AppConfig) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            active_section: 0,
            icon_variant: cfg.icon_variant,
            font_mode: cfg.font_mode,
            lock_clock_style: cfg.lockscreen_clock,
            lang: cfg.language,
            dock_opacity: cfg.dock_opacity,
            ui_scale: cfg.ui_scale.clamp(0.75, 1.50),
            status_line: tr(
                cfg.language,
                "Siap — perubahan langsung aktif & tersimpan otomatis.",
                "Ready — changes apply live and save automatically.",
            )
            .to_string(),
            dragging_opacity: false,
            dragging_scale: false,
            dragging_window: false,
            window_pos: None,
            drag_offset: (0.0, 0.0),
            hovered_zone: None,
            widgets_enabled: true,
            debloat_mode: DebloatMode::Full,
            debloat_selection: DebloatSelection::recommended(),
            debloat_busy: false,
            update_available: None,
            update_busy: false,
            specs: query_pc_specs(screen_w, screen_h),
            ram: query_live_ram_stats(),
            last_ram_poll: Instant::now(),
            screen_w,
            screen_h,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.ram = query_live_ram_stats();
            self.last_ram_poll = Instant::now();
        } else {
            self.dragging_opacity = false;
            self.dragging_scale = false;
            self.dragging_window = false;
            self.hovered_zone = None;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.ram = query_live_ram_stats();
        self.last_ram_poll = Instant::now();
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.dragging_opacity = false;
        self.dragging_scale = false;
        self.dragging_window = false;
        self.hovered_zone = None;
        self.anim.set_target(0.0);
    }

    /// Refreshes live system RAM & Nothing OS footprint every ~2s ONLY while open on `Profil & RAM`.
    /// Returns `true` when telemetry refreshed and needs a redraw.
    pub fn refresh_live_ram_if_due(&mut self) -> bool {
        if !self.open || self.active_section != 0 {
            return false;
        }
        let now = Instant::now();
        if now.duration_since(self.last_ram_poll) < RAM_REFRESH_INTERVAL {
            return false;
        }
        self.last_ram_poll = now;
        self.ram = query_live_ram_stats();
        true
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_opacity = false;
        self.dragging_scale = false;
        self.dragging_window = false;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging_window || self.dragging_opacity || self.dragging_scale
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
        if let Some((x, y)) = self.window_pos {
            self.window_pos = Some(self.clamp_pos(x, y));
        }
    }

    fn panel_size(&self) -> (f32, f32) {
        let w = 796.0_f32.min((self.screen_w as f32 - 40.0).max(580.0));
        let h = 590.0_f32.min((self.screen_h as f32 - 96.0).max(520.0));
        (w, h)
    }

    fn clamp_pos(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = self.panel_size();
        let max_x = (self.screen_w as f32 - w - 12.0).max(12.0);
        let max_y = (self.screen_h as f32 - h - 12.0).max(48.0);
        (x.clamp(12.0, max_x), y.clamp(48.0, max_y))
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let (w, h) = self.panel_size();
        let (x, y) = self.window_pos.map(|(px, py)| self.clamp_pos(px, py)).unwrap_or_else(|| {
            let cx = ((self.screen_w as f32) - w) * 0.5;
            let cy = (((self.screen_h as f32) - h) * 0.45).max(54.0);
            (cx, cy)
        });
        (x, y, w, h)
    }

    fn apply_opacity_x(&mut self, x: f32) -> CustomizeAction {
        let (px, _, pw, _) = self.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;
        let pct = ((x - cx) / cw).clamp(0.0, 1.0);
        self.dock_opacity = 0.30 + pct * 0.65;
        self.active_section = 2;
        self.status_line = format!("Transparansi Dock Glass: {:.0}%", self.dock_opacity * 100.0);
        CustomizeAction::SetDockOpacity(self.dock_opacity)
    }

    fn apply_ui_scale_x(&mut self, x: f32) -> CustomizeAction {
        let (px, _, pw, _) = self.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;
        let pct = ((x - cx) / cw).clamp(0.0, 1.0);
        // Snap cleanly to 5% increments across 75%..=150%
        let raw = 0.75 + pct * 0.75;
        let snapped = ((raw * 20.0).round() / 20.0).clamp(0.75, 1.50);
        self.ui_scale = snapped;
        self.active_section = 2;
        self.status_line = format!(
            "{} {:.0}%",
            tr(self.lang, "Skala Ukuran UI:", "Global UI Scale:"),
            snapped * 100.0
        );
        CustomizeAction::SetUiScale(snapped)
    }

    fn hit_hover_zone(&self, x: f32, y: f32) -> Option<u8> {
        if !self.open {
            return None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return None;
        }
        if x >= px + pw - 48.0 && y <= py + 44.0 {
            return Some(1); // close
        }
        // Header ID / EN language toggle pill
        if x >= px + pw - 122.0 && x <= px + pw - 50.0 && y >= py + 12.0 && y <= py + 36.0 {
            return Some(73);
        }
        // Sidebar items (0..5 -> zone 10..14) + Widget quick actions (zone 70..71)
        if x >= px + 14.0 && x <= px + 182.0 {
            for i in 0..SIDEBAR_ITEMS.len() {
                let iy = py + 108.0 + i as f32 * 40.0;
                if y >= iy && y <= iy + 34.0 {
                    return Some(10 + i as u8);
                }
            }
            if y >= py + ph - 122.0 && y <= py + ph - 88.0 {
                return Some(70); // + Tambah Widget
            }
            if y >= py + ph - 80.0 && y <= py + ph - 48.0 {
                return Some(71); // Toggle Desktop Widgets
            }
        }
        if self.active_section == 0 {
            let cx = px + 210.0;
            let cw = pw - 234.0;
            if x >= cx + cw - 178.0
                && x <= cx + cw - 16.0
                && y >= py + 470.0
                && y <= py + 504.0
            {
                return Some(72); // Check / Install Update
            }
            return None;
        }
        let cx = px + 210.0;
        let cw = pw - 234.0;
        if x >= cx && x <= cx + cw {
            if y >= py + 76.0 && y <= py + 132.0 {
                let idx = (((x - cx) / (cw / 4.0)) as usize).min(3);
                return Some(20 + idx as u8);
            }
            if y >= py + 166.0 && y <= py + 198.0 {
                return Some(30); // opacity slider
            }
            if y >= py + 232.0 && y <= py + 268.0 {
                return Some(if x < cx + cw * 0.5 { 40 } else { 41 });
            }
            if y >= py + 278.0 && y <= py + 314.0 {
                let idx = (((x - cx) / (cw / 3.0)) as usize).min(2);
                return Some(50 + idx as u8);
            }
            if y >= py + 322.0 && y <= py + 344.0 && x >= cx + cw - 154.0 {
                let rel = ((x - (cx + cw - 154.0)) / 52.0) as usize;
                if rel < 3 {
                    return Some(81 + rel as u8); // 100%, 125%, 150% presets
                }
            }
            if y >= py + 346.0 && y <= py + 378.0 {
                return Some(80); // global UI scale slider
            }
            if y >= py + ph - 98.0 && y <= py + ph - 54.0 {
                return Some(if x < cx + cw * 0.5 { 60 } else { 61 });
            }
        }
        None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> (bool, CustomizeAction) {
        let mut dirty = false;
        let mut act = CustomizeAction::None;
        if self.dragging_window && self.open {
            let next_pos = self.clamp_pos(x - self.drag_offset.0, y - self.drag_offset.1);
            if self.window_pos != Some(next_pos) {
                self.window_pos = Some(next_pos);
                dirty = true;
            }
            return (dirty, CustomizeAction::None);
        }
        if self.dragging_opacity && self.open && self.active_section != 0 && self.active_section != 4
        {
            act = self.apply_opacity_x(x);
            dirty = true;
        } else if self.dragging_scale
            && self.open
            && self.active_section != 0
            && self.active_section != 4
        {
            act = self.apply_ui_scale_x(x);
            dirty = true;
        }
        let next = self.hit_hover_zone(x, y);
        if next != self.hovered_zone {
            self.hovered_zone = next;
            dirty = true;
        }
        (dirty, act)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> CustomizeAction {
        if !self.open {
            return CustomizeAction::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return CustomizeAction::None;
        }
        // Close button top-right
        if x >= px + pw - 48.0 && y <= py + 44.0 {
            self.close();
            return CustomizeAction::None;
        }
        // Header ID / EN language toggle pill
        if x >= px + pw - 122.0 && x <= px + pw - 50.0 && y >= py + 12.0 && y <= py + 36.0 {
            let next = if x < px + pw - 86.0 {
                Language::Id
            } else {
                Language::En
            };
            self.lang = next;
            self.status_line = tr(
                next,
                "Bahasa diubah ke Bahasa Indonesia.",
                "Language switched to English.",
            )
            .to_string();
            return CustomizeAction::SetLanguage(next);
        }
        // Title bar drag handle (like a standard Windows window)
        if y <= py + 48.0 {
            self.dragging_window = true;
            self.drag_offset = (x - px, y - py);
            return CustomizeAction::None;
        }
        // Interactive Sidebar section selector + Desktop Widget quick controls
        if x >= px + 14.0 && x <= px + 182.0 {
            for i in 0..SIDEBAR_ITEMS.len() {
                let iy = py + 108.0 + i as f32 * 40.0;
                if y >= iy && y <= iy + 34.0 {
                    self.active_section = i;
                    self.dragging_opacity = false;
                    if i == 0 {
                        self.ram = query_live_ram_stats();
                        self.last_ram_poll = Instant::now();
                    }
                    self.status_line = format!("Bagian aktif: {}.", SIDEBAR_ITEMS[i]);
                    return CustomizeAction::None;
                }
            }
            if y >= py + ph - 122.0 && y <= py + ph - 88.0 {
                self.status_line = "Membuka pemilih Widget Desktop Nothing...".to_string();
                return CustomizeAction::OpenWidgetPicker;
            }
            if y >= py + ph - 80.0 && y <= py + ph - 48.0 {
                self.widgets_enabled = !self.widgets_enabled;
                self.status_line = if self.widgets_enabled {
                    "Widget Desktop diaktifkan.".to_string()
                } else {
                    "Widget Desktop disembunyikan.".to_string()
                };
                return CustomizeAction::ToggleDesktopWidgets;
            }
        }

        // Profil & RAM tab: update check/install button
        if self.active_section == 0 {
            let cx = px + 210.0;
            let cw = pw - 234.0;
            if x >= cx + cw - 178.0
                && x <= cx + cw - 16.0
                && y >= py + 470.0
                && y <= py + 504.0
            {
                return CustomizeAction::CheckOrInstallUpdate;
            }
            return CustomizeAction::None;
        }

        // Windows Debloat tab (Full Debloat vs Customize)
        if self.active_section == 4 {
            let cx = px + 210.0;
            let cw = pw - 234.0;
            // Mode Switcher Pill (y: py+74..py+108): FULL DEBLOAT | CUSTOMIZE
            if x >= cx && x <= cx + cw && y >= py + 74.0 && y <= py + 108.0 {
                if x < cx + cw * 0.5 {
                    self.debloat_mode = DebloatMode::Full;
                    self.status_line = tr(
                        self.lang,
                        "Mode Full Debloat: bersihkan semua 8 grup app + 8 services secara aman.",
                        "Full Debloat mode: cleanly debloat all 8 app groups + 8 services safely.",
                    )
                    .to_string();
                } else {
                    self.debloat_mode = DebloatMode::Customize;
                    self.status_line = tr(
                        self.lang,
                        "Mode Customize: centang app & services Windows yang ingin dinonaktifkan.",
                        "Customize mode: toggle individual Windows apps & services below.",
                    )
                    .to_string();
                }
                return CustomizeAction::None;
            }

            // Customize checklist clicks (2 columns x 8 rows, y: py+142..py+142+8*32)
            if self.debloat_mode == DebloatMode::Customize
                && x >= cx
                && x <= cx + cw
                && y >= py + 142.0
                && y < py + 142.0 + 8.0 * 32.0
            {
                let row = ((y - (py + 142.0)) / 32.0) as usize;
                if row < 8 {
                    let col_gap = 12.0;
                    let col_w = (cw - col_gap) * 0.5;
                    if x <= cx + col_w {
                        self.debloat_selection.apps[row] = !self.debloat_selection.apps[row];
                    } else if x >= cx + col_w + col_gap {
                        self.debloat_selection.services[row] =
                            !self.debloat_selection.services[row];
                    }
                    let cnt = self.debloat_selection.selected_count();
                    self.status_line = format!(
                        "{} {cnt}/16",
                        tr(self.lang, "Item debloat terpilih:", "Selected debloat items:")
                    );
                    return CustomizeAction::None;
                }
            }

            // Bottom Action Row (y: py+ph-98..py+ph-54): RUN DEBLOAT | RESTORE DEFAULTS
            if x >= cx && x <= cx + cw && y >= py + ph - 98.0 && y <= py + ph - 54.0 {
                if self.debloat_busy {
                    return CustomizeAction::None;
                }
                if x < cx + cw * 0.52 {
                    let sel = match self.debloat_mode {
                        DebloatMode::Full => DebloatSelection::full(),
                        DebloatMode::Customize => self.debloat_selection,
                    };
                    if sel.selected_count() == 0 {
                        self.status_line = tr(
                            self.lang,
                            "Pilih minimal 1 app atau service terlebih dahulu.",
                            "Select at least 1 app or service first.",
                        )
                        .to_string();
                        return CustomizeAction::None;
                    }
                    self.debloat_busy = true;
                    self.status_line = tr(
                        self.lang,
                        "Menjalankan Windows Debloat di background (backup otomatis)...",
                        "Running Windows Debloat in background (auto-backup enabled)...",
                    )
                    .to_string();
                    return CustomizeAction::RunDebloat(sel);
                } else {
                    self.debloat_busy = true;
                    self.status_line = tr(
                        self.lang,
                        "Memulihkan Windows Services & Registry ke default dari backup...",
                        "Restoring Windows Services & Registry defaults from backup...",
                    )
                    .to_string();
                    return CustomizeAction::RestoreDebloatDefaults;
                }
            }
            return CustomizeAction::None;
        }

        let cx = px + 210.0;
        let cw = pw - 234.0;
        // Row 1: 4 Icon Variations (y: py+76..py+132)
        if x >= cx && x <= cx + cw && y >= py + 76.0 && y <= py + 132.0 {
            let idx = (((x - cx) / (cw / 4.0)) as usize).min(3);
            let var = match idx {
                0 => IconVariant::DarkMono,
                1 => IconVariant::LightInvert,
                2 => IconVariant::DarkGlass,
                _ => IconVariant::ActiveRed,
            };
            self.active_section = 1;
            self.icon_variant = var;
            self.status_line = format!("Variasi ikon diubah ke {var:?}.");
            return CustomizeAction::SetIconVariant(var);
        }
        // Row 2: Dock Glass Opacity slider (y: py+166..py+198)
        if x >= cx && x <= cx + cw && y >= py + 166.0 && y <= py + 198.0 {
            self.dragging_opacity = true;
            return self.apply_opacity_x(x);
        }
        // Row 3a: Font Mode toggle (y: py+232..py+268)
        if x >= cx && x <= cx + cw && y >= py + 232.0 && y <= py + 268.0 {
            self.active_section = 3;
            self.font_mode = if x < cx + cw * 0.5 {
                FontMode::EditorialSerif
            } else {
                FontMode::GeometricSans
            };
            self.status_line = format!("Gaya font diubah ke {:?}.", self.font_mode);
            return CustomizeAction::SetFontMode(self.font_mode);
        }
        // Row 3b: Lockscreen Clock Style selector (y: py+278..py+314)
        if x >= cx && x <= cx + cw && y >= py + 278.0 && y <= py + 314.0 {
            let idx = (((x - cx) / (cw / 3.0)) as usize).min(2);
            let style = match idx {
                0 => LockClockStyle::EditorialSerif,
                1 => LockClockStyle::DotMatrix,
                _ => LockClockStyle::Micrographics,
            };
            self.active_section = 3;
            self.lock_clock_style = style;
            self.status_line = format!("Jam Layar Kunci diubah ke {style:?}.");
            return CustomizeAction::SetLockClockStyle(style);
        }
        // Row 4a: Quick UI Scale Preset Pills (`100%` | `125%` | `150%`)
        if y >= py + 322.0 && y <= py + 344.0 && x >= cx + cw - 154.0 && x <= cx + cw {
            let idx = (((x - (cx + cw - 154.0)) / 52.0) as usize).min(2);
            let preset = [1.00_f32, 1.25_f32, 1.50_f32][idx];
            self.ui_scale = preset;
            self.active_section = 2;
            self.status_line = format!(
                "{} {:.0}%",
                tr(self.lang, "Skala Ukuran UI:", "Global UI Scale:"),
                preset * 100.0
            );
            return CustomizeAction::SetUiScale(preset);
        }
        // Row 4b: Global UI Scale Slider (y: py+346..py+378, 75%..=150%)
        if x >= cx && x <= cx + cw && y >= py + 346.0 && y <= py + 378.0 {
            self.dragging_scale = true;
            return self.apply_ui_scale_x(x);
        }
        // Row 5: Atlas Optimizer Buttons (y: py+ph-98..py+ph-54)
        if x >= cx && x <= cx + cw && y >= py + ph - 98.0 && y <= py + ph - 54.0 {
            self.active_section = 4;
            if x < cx + cw * 0.5 {
                self.status_line =
                    "Menerapkan Optimizer RAM Atlas-Style (backup otomatis)...".to_string();
                return CustomizeAction::ApplyAtlasTweaks;
            } else {
                self.status_line =
                    "Memulihkan pengaturan default Windows dari backup...".to_string();
                return CustomizeAction::RestoreWindowsDefaults;
            }
        }
        CustomizeAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 16.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090C, 0.96 * alpha), None) else {
                return;
            };
            let Ok(sb_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E12, alpha), None) else {
                return;
            };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x15151A, alpha), None) else {
                return;
            };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1F1F28, alpha), None)
            else {
                return;
            };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None)
            else {
                return;
            };
            let Ok(hover_border) =
                dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.48 * alpha), None)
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
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.16 * alpha), None) else {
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
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Sidebar
            let sbr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 1.0,
                    top: py + 44.0,
                    right: px + 194.0,
                    bottom: py + ph - 1.0,
                },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&sbr, &sb_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = tfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let tb: Vec<u16> = "●  NOTHING (R)  ·  CUSTOMIZE STUDIO".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tb,
                    &tfmt,
                    &D2D_RECT_F {
                        left: px + 22.0,
                        top: py + 10.0,
                        right: px + pw - 60.0,
                        bottom: py + 38.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            // Subtle top-center window drag grip
            let grip = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + pw * 0.5 - 22.0,
                    top: py + 8.0,
                    right: px + pw * 0.5 + 22.0,
                    bottom: py + 12.0,
                },
                radiusX: 2.0,
                radiusY: 2.0,
            };
            dc.FillRoundedRectangle(&grip, if self.dragging_window { &red } else { &dim });

            // Compact ID / EN language segmented toggle pill in header bar
            let lang_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + pw - 122.0,
                    top: py + 12.0,
                    right: px + pw - 50.0,
                    bottom: py + 36.0,
                },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&lang_rr, &card);
            dc.DrawRoundedRectangle(
                &lang_rr,
                if self.hovered_zone == Some(73) { &hover_border } else { &border },
                1.0,
                None,
            );
            let active_left = self.lang == Language::Id;
            let active_pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: if active_left { px + pw - 120.0 } else { px + pw - 85.0 },
                    top: py + 14.0,
                    right: if active_left { px + pw - 87.0 } else { px + pw - 52.0 },
                    bottom: py + 34.0,
                },
                radiusX: 10.0,
                radiusY: 10.0,
            };
            dc.FillRoundedRectangle(&active_pill, &white);
            if let Ok(lfmt) = fonts.format(FONT_MONO, 9.0, true, true) {
                let _ = lfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let id_u: Vec<u16> = "ID".encode_utf16().collect();
                let en_u: Vec<u16> = "EN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &id_u,
                    &lfmt,
                    &D2D_RECT_F {
                        left: px + pw - 122.0,
                        top: py + 12.0,
                        right: px + pw - 86.0,
                        bottom: py + 36.0,
                    },
                    if active_left { &black } else { &muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                ID2D1RenderTarget::DrawText(
                    dc,
                    &en_u,
                    &lfmt,
                    &D2D_RECT_F {
                        left: px + pw - 86.0,
                        top: py + 12.0,
                        right: px + pw - 50.0,
                        bottom: py + 36.0,
                    },
                    if !active_left { &black } else { &muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Circular Close button
            let close_cx = px + pw - 24.0;
            let close_cy = py + 24.0;
            let close_hovered = self.hovered_zone == Some(1);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: close_cx,
                        y: close_cy,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                },
                if close_hovered { &red } else { &card },
            );
            if let Ok(clfmt) = fonts.format(FONT_MONO, 11.0, true, true) {
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &cl,
                    &clfmt,
                    &D2D_RECT_F {
                        left: close_cx - 12.0,
                        top: close_cy - 12.0,
                        right: close_cx + 12.0,
                        bottom: close_cy + 12.0,
                    },
                    if close_hovered { &white } else { &muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let disp_font = FontPalette::display_font(self.font_mode);
            if let Ok(sfmt) = fonts.format(disp_font, 24.0, false, false) {
                let h: Vec<u16> = tr(self.lang, "Setelan", "Settings").encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &sfmt,
                    &D2D_RECT_F {
                        left: px + 20.0,
                        top: py + 58.0,
                        right: px + 186.0,
                        bottom: py + 94.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Interactive Sidebar Tabs
            if let Ok(bfmt) = fonts.format(FONT_SANS, 11.5, true, false) {
                let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let items = match self.lang {
                    Language::Id => &SIDEBAR_ITEMS,
                    Language::En => &SIDEBAR_ITEMS_EN,
                };
                for (i, item) in items.iter().enumerate() {
                    let iy = py + 108.0 + i as f32 * 40.0;
                    let active = self.active_section == i;
                    let hovered = self.hovered_zone == Some(10 + i as u8);
                    let pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: px + 14.0,
                            top: iy,
                            right: px + 182.0,
                            bottom: iy + 34.0,
                        },
                        radiusX: 17.0,
                        radiusY: 17.0,
                    };
                    if active {
                        dc.FillRoundedRectangle(&pill, &white);
                    } else if hovered {
                        dc.FillRoundedRectangle(&pill, &card_hover);
                    }
                    let label = if active {
                        format!("●  {item}")
                    } else {
                        item.to_string()
                    };
                    let iu: Vec<u16> = label.encode_utf16().collect();
                    let br = if active {
                        &black
                    } else if i == 4 {
                        &red
                    } else if hovered {
                        &white
                    } else {
                        &muted
                    };
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &iu,
                        &bfmt,
                        &D2D_RECT_F {
                            left: px + 24.0,
                            top: iy,
                            right: px + 178.0,
                            bottom: iy + 34.0,
                        },
                        br,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Sidebar Desktop Widgets quick buttons (`+ TAMBAH WIDGET` & `WIDGET: AKTIF/MATI`)
            let wadd_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 14.0,
                    top: py + ph - 122.0,
                    right: px + 182.0,
                    bottom: py + ph - 88.0,
                },
                radiusX: 17.0,
                radiusY: 17.0,
            };
            let wadd_hov = self.hovered_zone == Some(70);
            dc.FillRoundedRectangle(&wadd_rr, &white);
            if wadd_hov {
                dc.DrawRoundedRectangle(&wadd_rr, &red, 1.8, None);
            }
            let wtog_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 14.0,
                    top: py + ph - 80.0,
                    right: px + 182.0,
                    bottom: py + ph - 48.0,
                },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let wtog_hov = self.hovered_zone == Some(71);
            dc.FillRoundedRectangle(&wtog_rr, if wtog_hov { &card_hover } else { &card });
            dc.DrawRoundedRectangle(
                &wtog_rr,
                if self.widgets_enabled { &green } else if wtog_hov { &hover_border } else { &border },
                1.1,
                None,
            );
            if let Ok(wfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let add_u16: Vec<u16> = tr(self.lang, "+ TAMBAH WIDGET", "+ ADD WIDGET")
                    .encode_utf16()
                    .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &add_u16,
                    &wfmt,
                    &wadd_rr.rect,
                    &black,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let tog_lbl = if self.widgets_enabled {
                    tr(self.lang, "WIDGET: AKTIF", "WIDGETS: ON")
                } else {
                    tr(self.lang, "WIDGET: MATI", "WIDGETS: OFF")
                };
                let tog_u16: Vec<u16> = tog_lbl.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tog_u16,
                    &wfmt,
                    &wtog_rr.rect,
                    if self.widgets_enabled { &green } else { &muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Sidebar footer build badge
            if let Ok(ver_fmt) = fonts.format(FONT_MONO, 9.0, false, false) {
                let v: Vec<u16> = format!("DOT-OS v{}  ·  NATIVE D2D", env!("CARGO_PKG_VERSION"))
                    .encode_utf16()
                    .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &v,
                    &ver_fmt,
                    &D2D_RECT_F {
                        left: px + 18.0,
                        top: py + ph - 32.0,
                        right: px + 186.0,
                        bottom: py + ph - 12.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let cx = px + 210.0;
            let cw = pw - 234.0;

            if self.active_section == 0 {
                // Dedicated `Profil & RAM` Hardware + Live Memory Telemetry view
                if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let h1: Vec<u16> = tr(
                        self.lang,
                        "01 · SPESIFIKASI PERANGKAT PC (REAL-TIME)",
                        "01 · PC HARDWARE SPECS (REAL-TIME)",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h1,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 54.0,
                            right: cx + cw,
                            bottom: py + 72.0,
                        },
                        &red,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // 2x2 Spec Bento Cards
                let col_w = (cw - 12.0) * 0.5;
                let spec_cards = [
                    (tr(self.lang, "PROSESOR (CPU)", "PROCESSOR (CPU)"), self.specs.cpu.as_str()),
                    (tr(self.lang, "GRAFIS (GPU)", "GRAPHICS (GPU)"), self.specs.gpu.as_str()),
                    (tr(self.lang, "SISTEM OPERASI", "OPERATING SYSTEM"), self.specs.os_version.as_str()),
                    (tr(self.lang, "LAYAR & THREAD", "DISPLAY & THREADS"), self.specs.display.as_str()),
                ];
                let lbl_fmt = fonts.format(FONT_MONO, 9.5, true, false).ok();
                let val_fmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
                for (i, (label, val)) in spec_cards.iter().enumerate() {
                    let col = (i % 2) as f32;
                    let row = (i / 2) as f32;
                    let sx = cx + col * (col_w + 12.0);
                    let sy = py + 80.0 + row * 82.0;
                    let sr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: sx,
                            top: sy,
                            right: sx + col_w,
                            bottom: sy + 70.0,
                        },
                        radiusX: 18.0,
                        radiusY: 18.0,
                    };
                    dc.FillRoundedRectangle(&sr, &card);
                    dc.DrawRoundedRectangle(&sr, &border, 1.0, None);
                    if let Some(ref fmt) = lbl_fmt {
                        let lu: Vec<u16> = label.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &lu,
                            fmt,
                            &D2D_RECT_F {
                                left: sx + 14.0,
                                top: sy + 10.0,
                                right: sx + col_w - 14.0,
                                bottom: sy + 26.0,
                            },
                            &muted,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    if let Some(ref fmt) = val_fmt {
                        let vu: Vec<u16> = val.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &vu,
                            fmt,
                            &D2D_RECT_F {
                                left: sx + 14.0,
                                top: sy + 28.0,
                                right: sx + col_w - 14.0,
                                bottom: sy + 62.0,
                            },
                            &white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Live System RAM Telemetry Card
                if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let h2: Vec<u16> = tr(
                        self.lang,
                        "02 · PENGGUNAAN RAM SISTEM (LIVE · TIAP 2 DETIK)",
                        "02 · LIVE SYSTEM RAM USAGE (EVERY 2S)",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h2,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 258.0,
                            right: cx + cw,
                            bottom: py + 276.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                let ram_card = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + 284.0,
                        right: cx + cw,
                        bottom: py + 432.0,
                    },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&ram_card, &card);
                dc.DrawRoundedRectangle(&ram_card, &border, 1.1, None);

                let (ram_summary, ram_avail_line) = format_ram_lines(&self.ram);
                if let Ok(nfmt) = fonts.format(FONT_NDOT, 34.0, true, false) {
                    let pct_u16: Vec<u16> = format!("{}%", self.ram.load_pct).encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &pct_u16,
                        &nfmt,
                        &D2D_RECT_F {
                            left: cx + 18.0,
                            top: py + 298.0,
                            right: cx + 160.0,
                            bottom: py + 344.0,
                        },
                        if self.ram.load_pct >= 85 { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(rfmt) = fonts.format(FONT_SANS, 13.0, true, false) {
                    let _ = rfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let su: Vec<u16> = ram_summary.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &su,
                        &rfmt,
                        &D2D_RECT_F {
                            left: cx + 160.0,
                            top: py + 302.0,
                            right: cx + cw - 18.0,
                            bottom: py + 324.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(afmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let _ = afmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let au: Vec<u16> = ram_avail_line.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &au,
                        &afmt,
                        &D2D_RECT_F {
                            left: cx + 160.0,
                            top: py + 324.0,
                            right: cx + cw - 18.0,
                            bottom: py + 344.0,
                        },
                        &green,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // 28-segment Nothing LED Dot-Matrix RAM bar
                let dots = 28usize;
                let lit_cnt = ((self.ram.load_pct.min(100) as f32 / 100.0) * dots as f32).round() as usize;
                let bar_left = cx + 22.0;
                let bar_w = (cw - 44.0).max(160.0);
                let step_x = bar_w / (dots - 1) as f32;
                for i in 0..dots {
                    let dx = bar_left + i as f32 * step_x;
                    let brush = if lit_cnt == 0 {
                        &dim
                    } else if i + 1 == lit_cnt || (i < lit_cnt && self.ram.load_pct >= 85 && i >= (dots * 4 / 5)) {
                        &red
                    } else if i < lit_cnt {
                        &white
                    } else {
                        &dim
                    };
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: dx, y: py + 372.0 },
                            radiusX: 4.0,
                            radiusY: 4.0,
                        },
                        brush,
                    );
                }

                if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                    let note: Vec<u16> = format!(
                        "{} {:.1} GB  ·  {} {:.1} GB  ·  TOTAL {:.1} GB",
                        tr(self.lang, "TERPAKAI", "USED"),
                        self.ram.used_gb,
                        tr(self.lang, "TERSEDIA", "AVAILABLE"),
                        self.ram.avail_gb,
                        self.ram.total_gb
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &note,
                        &mfmt,
                        &D2D_RECT_F {
                            left: cx + 18.0,
                            top: py + 398.0,
                            right: cx + cw - 18.0,
                            bottom: py + 420.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Nothing OS Own RAM Footprint Card
                let app_card = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + 446.0,
                        right: cx + cw,
                        bottom: py + 528.0,
                    },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&app_card, &card);
                dc.DrawRoundedRectangle(&app_card, &border, 1.1, None);

                if let Ok(lfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                    let lbl: Vec<u16> = format!(
                        "{} v{} ({})",
                        tr(self.lang, "JEJAK MEMORI DOT-OS", "DOTS.OS MEMORY FOOTPRINT"),
                        env!("CARGO_PKG_VERSION"),
                        tr(self.lang, "PROSES INI", "THIS PROCESS")
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &lbl,
                        &lfmt,
                        &D2D_RECT_F {
                            left: cx + 18.0,
                            top: py + 460.0,
                            right: cx + cw - 186.0,
                            bottom: py + 478.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(nfmt) = fonts.format(FONT_NDOT, 24.0, true, false) {
                    let foot: Vec<u16> = format_app_ram_mb(self.ram.app_ram_mb)
                        .encode_utf16()
                        .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &foot,
                        &nfmt,
                        &D2D_RECT_F {
                            left: cx + 18.0,
                            top: py + 482.0,
                            right: cx + cw - 186.0,
                            bottom: py + 518.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let upd_btn = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx + cw - 178.0,
                        top: py + 470.0,
                        right: cx + cw - 16.0,
                        bottom: py + 504.0,
                    },
                    radiusX: 17.0,
                    radiusY: 17.0,
                };
                let upd_hov = self.hovered_zone == Some(72);
                let has_upd = self.update_available.is_some();
                dc.FillRoundedRectangle(
                    &upd_btn,
                    if has_upd {
                        &red
                    } else if upd_hov {
                        &white
                    } else {
                        &card_hover
                    },
                );
                dc.DrawRoundedRectangle(
                    &upd_btn,
                    if has_upd || upd_hov { &white } else { &border },
                    1.1,
                    None,
                );
                if let Ok(bfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                    let label = if self.update_busy {
                        if has_upd {
                            tr(self.lang, "MENGUNDUH...", "DOWNLOADING...").to_string()
                        } else {
                            tr(self.lang, "MENGECEK...", "CHECKING...").to_string()
                        }
                    } else if let Some(ref tag) = self.update_available {
                        format!("UPDATE {tag}")
                    } else {
                        tr(self.lang, "CEK UPDATE", "CHECK UPDATE").to_string()
                    };
                    let bt: Vec<u16> = label.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &bt,
                        &bfmt,
                        &upd_btn.rect,
                        if has_upd {
                            &white
                        } else if upd_hov {
                            &black
                        } else {
                            &white
                        },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else if self.active_section == 4 {
                // Dedicated Windows Debloat & Services Tab (Full Debloat vs Customize)
                if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let hdr: Vec<u16> = tr(
                        self.lang,
                        "WINDOWS DEBLOAT · APPS & SERVICES (100% AMAN & REVERSIBLE)",
                        "WINDOWS DEBLOAT · APPS & SERVICES (100% SAFE & REVERSIBLE)",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &hdr,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 52.0,
                            right: cx + cw,
                            bottom: py + 70.0,
                        },
                        &red,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Mode Switcher Pill: FULL DEBLOAT | CUSTOMIZE
                let mode_bg = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + 74.0,
                        right: cx + cw,
                        bottom: py + 108.0,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillRoundedRectangle(&mode_bg, &card);
                dc.DrawRoundedRectangle(&mode_bg, &border, 1.0, None);
                let half_w = (cw - 8.0) * 0.5;
                let modes = [
                    (
                        DebloatMode::Full,
                        tr(self.lang, "FULL DEBLOAT (16 ITEM)", "FULL DEBLOAT (16 ITEMS)"),
                    ),
                    (
                        DebloatMode::Customize,
                        tr(self.lang, "CUSTOMIZE (PILIH MANUAL)", "CUSTOMIZE (PICK ITEMS)"),
                    ),
                ];
                if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                    for (i, (m, lbl)) in modes.iter().enumerate() {
                        let active = self.debloat_mode == *m;
                        let bx = cx + 4.0 + i as f32 * half_w;
                        let br = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: py + 78.0,
                                right: bx + half_w,
                                bottom: py + 104.0,
                            },
                            radiusX: 9.0,
                            radiusY: 9.0,
                        };
                        if active {
                            dc.FillRoundedRectangle(&br, &white);
                        }
                        let t: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &t,
                            &mfmt,
                            &br.rect,
                            if active { &black } else { &muted },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                if self.debloat_mode == DebloatMode::Full {
                    // Clean 2-card Full Debloat Summary
                    let col_gap = 12.0;
                    let col_w = (cw - col_gap) * 0.5;
                    let cards_info = [
                        (
                            tr(self.lang, "8 GRUP APP BAWAAN", "8 BLOATWARE APP GROUPS"),
                            "• Bing News & Weather\n• Xbox Game Bar & TCUI\n• Clipchamp & Solitaire\n• Cortana & Teams Chat\n• Feedback, Get Help & Tips\n• Maps, People & Mail\n• Quick Assist & Dev Home\n• Phone Link & Office Hub",
                        ),
                        (
                            tr(self.lang, "8 SERVICES & TWEAKS", "8 SERVICES & TWEAKS"),
                            "• DiagTrack Telemetry\n• SysMain (Superfetch)\n• Windows Search Index\n• Maps & Location Broker\n• Retail Demo & Error Rep.\n• Fax & Remote Registry\n• Widgets WebView2 & Copilot\n• Telemetry & Bg Apps Policy",
                        ),
                    ];
                    for (i, (title, body)) in cards_info.iter().enumerate() {
                        let bx = cx + i as f32 * (col_w + col_gap);
                        let cr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: py + 124.0,
                                right: bx + col_w,
                                bottom: py + 332.0,
                            },
                            radiusX: 14.0,
                            radiusY: 14.0,
                        };
                        dc.FillRoundedRectangle(&cr, &card);
                        dc.DrawRoundedRectangle(&cr, &border, 1.0, None);
                        if let Ok(tfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                            let tt: Vec<u16> = title.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &tt,
                                &tfmt,
                                &D2D_RECT_F {
                                    left: bx + 14.0,
                                    top: py + 136.0,
                                    right: bx + col_w - 14.0,
                                    bottom: py + 154.0,
                                },
                                &white,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        if let Ok(bfmt) = fonts.format(FONT_SANS, 11.5, false, false) {
                            let bt: Vec<u16> = body.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &bt,
                                &bfmt,
                                &D2D_RECT_F {
                                    left: bx + 14.0,
                                    top: py + 158.0,
                                    right: bx + col_w - 12.0,
                                    bottom: py + 324.0,
                                },
                                &muted,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }

                    // Safety guarantee strip
                    let safe_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx,
                            top: py + 344.0,
                            right: cx + cw,
                            bottom: py + 392.0,
                        },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    dc.FillRoundedRectangle(&safe_rr, &card);
                    dc.DrawRoundedRectangle(&safe_rr, &border, 1.0, None);
                    if let Ok(sfmt) = fonts.format(FONT_SANS, 11.0, false, false) {
                        let st: Vec<u16> = tr(
                            self.lang,
                            "Aman untuk Gaming & Kerja: Microsoft Store, Snipping Tool, Photos, Calculator, Defender & Riot Vanguard TIDAK disentuh. Status asli semua service otomatis di-backup sebelum diubah.",
                            "Safe for Gaming & Work: Microsoft Store, Snipping Tool, Photos, Calculator, Defender & Riot Vanguard are NEVER touched. Original service states are auto-backed up before changes.",
                        )
                        .encode_utf16()
                        .collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &st,
                            &sfmt,
                            &D2D_RECT_F {
                                left: cx + 14.0,
                                top: py + 351.0,
                                right: cx + cw - 14.0,
                                bottom: py + 388.0,
                            },
                            &muted,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                } else {
                    // Customize Interactive 2-Column Checklist (8 Apps + 8 Services)
                    let col_gap = 12.0;
                    let col_w = (cw - col_gap) * 0.5;
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                        let l_hdr: Vec<u16> = tr(
                            self.lang,
                            "WINDOWS APPS (KLIK UNTUK CENTANG)",
                            "WINDOWS APPS (CLICK TO TOGGLE)",
                        )
                        .encode_utf16()
                        .collect();
                        let r_hdr: Vec<u16> = tr(
                            self.lang,
                            "SERVICES & TWEAKS (REVERSIBLE)",
                            "SERVICES & TWEAKS (REVERSIBLE)",
                        )
                        .encode_utf16()
                        .collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &l_hdr,
                            &cfmt,
                            &D2D_RECT_F {
                                left: cx + 2.0,
                                top: py + 120.0,
                                right: cx + col_w,
                                bottom: py + 138.0,
                            },
                            &white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &r_hdr,
                            &cfmt,
                            &D2D_RECT_F {
                                left: cx + col_w + col_gap + 2.0,
                                top: py + 120.0,
                                right: cx + cw,
                                bottom: py + 138.0,
                            },
                            &white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }

                    if let Ok(ifmt) = fonts.format(FONT_SANS, 11.5, false, false) {
                        for row in 0..8 {
                            let ry = py + 142.0 + row as f32 * 32.0;
                            // Left column: App item
                            let app_checked = self.debloat_selection.apps[row];
                            let app_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: cx,
                                    top: ry,
                                    right: cx + col_w,
                                    bottom: ry + 27.0,
                                },
                                radiusX: 8.0,
                                radiusY: 8.0,
                            };
                            dc.FillRoundedRectangle(&app_rr, &card);
                            dc.DrawRoundedRectangle(
                                &app_rr,
                                if app_checked { &red } else { &dim },
                                1.0,
                                None,
                            );
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F {
                                        x: cx + 14.0,
                                        y: ry + 13.5,
                                    },
                                    radiusX: 4.5,
                                    radiusY: 4.5,
                                },
                                if app_checked { &red } else { &dim },
                            );
                            let app_lbl = if self.lang == Language::Id {
                                DEBLOAT_APPS[row].label_id
                            } else {
                                DEBLOAT_APPS[row].label_en
                            };
                            let at: Vec<u16> = app_lbl.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &at,
                                &ifmt,
                                &D2D_RECT_F {
                                    left: cx + 26.0,
                                    top: ry + 5.0,
                                    right: cx + col_w - 8.0,
                                    bottom: ry + 24.0,
                                },
                                if app_checked { &white } else { &muted },
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );

                            // Right column: Service/Tweak item
                            let sx = cx + col_w + col_gap;
                            let svc_checked = self.debloat_selection.services[row];
                            let svc_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: sx,
                                    top: ry,
                                    right: sx + col_w,
                                    bottom: ry + 27.0,
                                },
                                radiusX: 8.0,
                                radiusY: 8.0,
                            };
                            dc.FillRoundedRectangle(&svc_rr, &card);
                            dc.DrawRoundedRectangle(
                                &svc_rr,
                                if svc_checked { &red } else { &dim },
                                1.0,
                                None,
                            );
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F {
                                        x: sx + 14.0,
                                        y: ry + 13.5,
                                    },
                                    radiusX: 4.5,
                                    radiusY: 4.5,
                                },
                                if svc_checked { &red } else { &dim },
                            );
                            let svc_lbl = if self.lang == Language::Id {
                                DEBLOAT_SERVICES[row].label_id
                            } else {
                                DEBLOAT_SERVICES[row].label_en
                            };
                            let st: Vec<u16> = svc_lbl.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &st,
                                &ifmt,
                                &D2D_RECT_F {
                                    left: sx + 26.0,
                                    top: ry + 5.0,
                                    right: sx + col_w - 8.0,
                                    bottom: ry + 24.0,
                                },
                                if svc_checked { &white } else { &muted },
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                }

                // Bottom Action Buttons: RUN DEBLOAT | RESTORE DEFAULTS
                let btn_gap = 12.0;
                let left_w = (cw - btn_gap) * 0.54;
                let right_w = cw - btn_gap - left_w;
                let run_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + ph - 98.0,
                        right: cx + left_w,
                        bottom: py + ph - 54.0,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillRoundedRectangle(&run_rr, if self.debloat_busy { &card } else { &red });
                let rest_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx + left_w + btn_gap,
                        top: py + ph - 98.0,
                        right: cx + left_w + btn_gap + right_w,
                        bottom: py + ph - 54.0,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillRoundedRectangle(&rest_rr, &card);
                dc.DrawRoundedRectangle(&rest_rr, &border, 1.0, None);

                if let Ok(bfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                    let run_lbl = if self.debloat_busy {
                        tr(self.lang, "MEMPROSES DEBLOAT...", "RUNNING DEBLOAT...").to_string()
                    } else if self.debloat_mode == DebloatMode::Full {
                        tr(self.lang, "JALANKAN FULL DEBLOAT", "RUN FULL DEBLOAT").to_string()
                    } else {
                        let cnt = self.debloat_selection.selected_count();
                        format!(
                            "{} ({cnt})",
                            tr(self.lang, "TERAPKAN PILIHAN", "APPLY SELECTED")
                        )
                    };
                    let rt: Vec<u16> = run_lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &rt,
                        &bfmt,
                        &run_rr.rect,
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    let rst: Vec<u16> = tr(
                        self.lang,
                        "PULIHKAN DEFAULT",
                        "RESTORE DEFAULTS",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &rst,
                        &bfmt,
                        &rest_rr.rect,
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                // Customize & Optimizer Controls (Sections 1..=3)
                if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let h1: Vec<u16> = tr(
                        self.lang,
                        "01 · VARIASI PAKET IKON NOTHING (LIVE)",
                        "01 · ICON PACK VARIANT (LIVE)",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h1,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 54.0,
                            right: cx + cw,
                            bottom: py + 72.0,
                        },
                        if self.active_section == 1 { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let h2: Vec<u16> = format!(
                        "02 · {}  ({:.0}%)",
                        tr(self.lang, "TRANSPARANSI DOCK GLASS", "DOCK GLASS OPACITY"),
                        self.dock_opacity * 100.0
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h2,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 144.0,
                            right: cx + cw,
                            bottom: py + 162.0,
                        },
                        if self.active_section == 2 { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let h3: Vec<u16> = tr(
                        self.lang,
                        "03 · GAYA FONT SISTEM & JAM LAYAR KUNCI",
                        "03 · SYSTEM FONT & LOCKSCREEN CLOCK",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h3,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 210.0,
                            right: cx + cw,
                            bottom: py + 228.0,
                        },
                        if self.active_section == 3 { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let h4: Vec<u16> = format!(
                        "04 · {} ({:.0}%)",
                        tr(self.lang, "SKALA UKURAN UI", "GLOBAL UI SCALE"),
                        self.ui_scale * 100.0
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h4,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 324.0,
                            right: cx + cw - 160.0,
                            bottom: py + 342.0,
                        },
                        if self.active_section == 2 || self.dragging_scale { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );

                    let h5: Vec<u16> = tr(
                        self.lang,
                        "05 · OPTIMIZER RAM ALA ATLAS OS (100% REVERSIBLE)",
                        "05 · ATLAS-STYLE RAM OPTIMIZER (100% REVERSIBLE)",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &h5,
                        &hfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 392.0,
                            right: cx + cw,
                            bottom: py + 410.0,
                        },
                        if self.active_section == 4 { &red } else { &white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // 4 Icon Variant Cards
                let vw = (cw - 30.0) / 4.0;
                let variants = [
                    (IconVariant::DarkMono, "Dark Mono"),
                    (IconVariant::LightInvert, "Light Invert"),
                    (IconVariant::DarkGlass, "Glass Dock"),
                    (IconVariant::ActiveRed, "Red Live"),
                ];
                let cfmt = fonts.format(FONT_SANS, 11.5, true, true).ok();
                for (i, (var, lbl)) in variants.iter().enumerate() {
                    let vx = cx + i as f32 * (vw + 10.0);
                    let vr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: vx,
                            top: py + 76.0,
                            right: vx + vw,
                            bottom: py + 132.0,
                        },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    let active = self.icon_variant == *var;
                    let hovered = self.hovered_zone == Some(20 + i as u8);
                    dc.FillRoundedRectangle(
                        &vr,
                        if active {
                            &white
                        } else if hovered {
                            &card_hover
                        } else {
                            &card
                        },
                    );
                    dc.DrawRoundedRectangle(
                        &vr,
                        if active {
                            &red
                        } else if hovered {
                            &hover_border
                        } else {
                            &border
                        },
                        if active { 2.0 } else { 1.0 },
                        None,
                    );
                    if let Some(ref fmt) = cfmt {
                        let lu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &lu,
                            fmt,
                            &vr.rect,
                            if active { &black } else { &white },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Dock Opacity Thick White Slider with Binary-Flip Clipped Label
                let sl_tr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + 166.0,
                        right: cx + cw,
                        bottom: py + 198.0,
                    },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                let sl_hovered = self.hovered_zone == Some(30) || self.dragging_opacity;
                dc.FillRoundedRectangle(&sl_tr, if sl_hovered { &card_hover } else { &card });
                let sl_lbl = format!(
                    "{}  {:.0}%",
                    tr(self.lang, "OPASITAS KACA", "GLASS OPACITY"),
                    self.dock_opacity * 100.0
                );
                let sl_u16: Vec<u16> = sl_lbl.encode_utf16().collect();
                let mfmt_center = fonts.format(FONT_MONO, 10.0, true, true).ok();
                if let Some(ref fmt) = mfmt_center {
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &sl_u16,
                        fmt,
                        &sl_tr.rect,
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let norm = ((self.dock_opacity - 0.30) / 0.65).clamp(0.0, 1.0);
                if norm > 0.01 {
                    let fill_w = norm * cw;
                    let clip_r = D2D_RECT_F {
                        left: cx,
                        top: py + 166.0,
                        right: cx + fill_w,
                        bottom: py + 198.0,
                    };
                    dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    let sl_fg = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx,
                            top: py + 166.0,
                            right: cx + fill_w.max(32.0),
                            bottom: py + 198.0,
                        },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillRoundedRectangle(&sl_fg, &white);
                    if let Some(ref fmt) = mfmt_center {
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &sl_u16,
                            fmt,
                            &sl_tr.rect,
                            &black,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    dc.PopAxisAlignedClip();
                }
                if sl_hovered {
                    dc.DrawRoundedRectangle(&sl_tr, &hover_border, 1.2, None);
                }

                // Font Mode 2 Cards (y: py+232..py+268)
                let fw = (cw - 12.0) * 0.5;
                for (i, (fm, lbl)) in [
                    (FontMode::EditorialSerif, "Newsreader Editorial"),
                    (FontMode::GeometricSans, "Geist Geometris"),
                ]
                .iter()
                .enumerate()
                {
                    let fx = cx + i as f32 * (fw + 12.0);
                    let fr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: fx,
                            top: py + 232.0,
                            right: fx + fw,
                            bottom: py + 268.0,
                        },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    let act = self.font_mode == *fm;
                    let hovered = self.hovered_zone == Some(40 + i as u8);
                    dc.FillRoundedRectangle(
                        &fr,
                        if act {
                            &white
                        } else if hovered {
                            &card_hover
                        } else {
                            &card
                        },
                    );
                    dc.DrawRoundedRectangle(
                        &fr,
                        if act {
                            &red
                        } else if hovered {
                            &hover_border
                        } else {
                            &border
                        },
                        if act { 1.6 } else { 1.0 },
                        None,
                    );
                    if let Some(ref fmt) = cfmt {
                        let lu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &lu,
                            fmt,
                            &fr.rect,
                            if act { &black } else { &white },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Lockscreen Clock Style 3 Cards (y: py+278..py+314)
                let lw = (cw - 20.0) / 3.0;
                for (i, (st, lbl)) in [
                    (LockClockStyle::EditorialSerif, "Jam: Serif"),
                    (LockClockStyle::DotMatrix, "Jam: Dot-Matrix"),
                    (LockClockStyle::Micrographics, "Jam: Micrographics"),
                ]
                .iter()
                .enumerate()
                {
                    let lx = cx + i as f32 * (lw + 10.0);
                    let lr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: lx,
                            top: py + 278.0,
                            right: lx + lw,
                            bottom: py + 314.0,
                        },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    let act = self.lock_clock_style == *st;
                    let hovered = self.hovered_zone == Some(50 + i as u8);
                    dc.FillRoundedRectangle(
                        &lr,
                        if act {
                            &white
                        } else if hovered {
                            &card_hover
                        } else {
                            &card
                        },
                    );
                    dc.DrawRoundedRectangle(
                        &lr,
                        if act {
                            &red
                        } else if hovered {
                            &hover_border
                        } else {
                            &border
                        },
                        if act { 1.6 } else { 1.0 },
                        None,
                    );
                    if let Some(ref fmt) = mfmt_center {
                        let lu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &lu,
                            fmt,
                            &lr.rect,
                            if act { &black } else { &white },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Row 4: Quick Preset Pills (`100%`, `125%`, `150%`) + Global UI Scale Slider (`75%..=150%`)
                let presets = [(1.00_f32, "100%"), (1.25_f32, "125%"), (1.50_f32, "150%")];
                let pfmt = fonts.format(FONT_MONO, 9.0, true, true).ok();
                for (pi, (val, lbl)) in presets.iter().enumerate() {
                    let px_btn = cx + cw - 154.0 + pi as f32 * 52.0;
                    let pr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: px_btn,
                            top: py + 323.0,
                            right: px_btn + 48.0,
                            bottom: py + 342.0,
                        },
                        radiusX: 9.5,
                        radiusY: 9.5,
                    };
                    let act = (self.ui_scale - *val).abs() < 0.025;
                    let hov = self.hovered_zone == Some(81 + pi as u8);
                    dc.FillRoundedRectangle(&pr, if act { &white } else if hov { &card_hover } else { &card });
                    dc.DrawRoundedRectangle(&pr, if act { &red } else if hov { &hover_border } else { &border }, if act { 1.3 } else { 0.8 }, None);
                    if let Some(ref fmt) = pfmt {
                        let pu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &pu, fmt, &pr.rect, if act { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }

                let sc_tr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + 346.0,
                        right: cx + cw,
                        bottom: py + 378.0,
                    },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                let sc_hov = self.hovered_zone == Some(80) || self.dragging_scale;
                dc.FillRoundedRectangle(&sc_tr, if sc_hov { &card_hover } else { &card });
                let hint = if self.ui_scale <= 0.90 {
                    "COMPACT"
                } else if self.ui_scale <= 1.12 {
                    tr(self.lang, "1080P STANDAR", "1080P STANDARD")
                } else if self.ui_scale <= 1.35 {
                    "2K / 1440P"
                } else {
                    tr(self.lang, "4K / BESAR", "4K / LARGE")
                };
                let sc_lbl = format!(
                    "{}  {:.0}%  ·  {hint}",
                    tr(self.lang, "SKALA UI", "UI SCALE"),
                    self.ui_scale * 100.0
                );
                let sc_u16: Vec<u16> = sc_lbl.encode_utf16().collect();
                if let Some(ref fmt) = mfmt_center {
                    ID2D1RenderTarget::DrawText(dc, &sc_u16, fmt, &sc_tr.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                let sc_norm = ((self.ui_scale - 0.75) / 0.75).clamp(0.0, 1.0);
                if sc_norm > 0.01 {
                    let fill_w = sc_norm * cw;
                    let clip_r = D2D_RECT_F {
                        left: cx,
                        top: py + 346.0,
                        right: cx + fill_w,
                        bottom: py + 378.0,
                    };
                    dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    let sc_fg = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx,
                            top: py + 346.0,
                            right: cx + fill_w.max(32.0),
                            bottom: py + 378.0,
                        },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillRoundedRectangle(&sc_fg, &white);
                    if let Some(ref fmt) = mfmt_center {
                        ID2D1RenderTarget::DrawText(dc, &sc_u16, fmt, &sc_tr.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    dc.PopAxisAlignedClip();
                }
                if sc_hov {
                    dc.DrawRoundedRectangle(&sc_tr, &hover_border, 1.2, None);
                }

                // Atlas Optimizer Summary + Apply / Restore Buttons
                if let Ok(sfmt) = fonts.format(FONT_SANS, 11.0, false, false) {
                    let info: Vec<u16> = tr(
                        self.lang,
                        "Matikan Windows Widgets/WebView2, Copilot & Background Apps secara aman\ndengan backup otomatis di %APPDATA%\\NothingDesktopOS\\optimizer-backup.json.",
                        "Safely disable Windows Widgets/WebView2, Copilot & Background Apps\nwith automatic backup in %APPDATA%\\NothingDesktopOS\\optimizer-backup.json.",
                    )
                    .encode_utf16()
                    .collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &info,
                        &sfmt,
                        &D2D_RECT_F {
                            left: cx,
                            top: py + 414.0,
                            right: cx + cw,
                            bottom: py + 462.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let bw = (cw - 12.0) * 0.5;
                let b1 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: py + ph - 98.0,
                        right: cx + bw,
                        bottom: py + ph - 54.0,
                    },
                    radiusX: 22.0,
                    radiusY: 22.0,
                };
                let b2 = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx + bw + 12.0,
                        top: py + ph - 98.0,
                        right: cx + cw,
                        bottom: py + ph - 54.0,
                    },
                    radiusX: 22.0,
                    radiusY: 22.0,
                };
                let b1_hov = self.hovered_zone == Some(60);
                let b2_hov = self.hovered_zone == Some(61);
                dc.FillRoundedRectangle(&b1, &white);
                if b1_hov {
                    dc.DrawRoundedRectangle(&b1, &red, 2.0, None);
                }
                dc.FillRoundedRectangle(&b2, if b2_hov { &red } else { &card });
                dc.DrawRoundedRectangle(&b2, &red, 1.3, None);
                if let Ok(bfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                    let t1: Vec<u16> = tr(
                        self.lang,
                        "TERAPKAN OPTIMIZER RAM",
                        "APPLY RAM OPTIMIZER",
                    )
                    .encode_utf16()
                    .collect();
                    let t2: Vec<u16> = tr(
                        self.lang,
                        "PULIHKAN DEFAULT WINDOWS",
                        "RESTORE WINDOWS DEFAULTS",
                    )
                    .encode_utf16()
                    .collect();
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

            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let st: Vec<u16> = self.status_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &st,
                    &mfmt,
                    &D2D_RECT_F {
                        left: cx,
                        top: py + ph - 40.0,
                        right: cx + cw,
                        bottom: py + ph - 16.0,
                    },
                    &green,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }
}

fn read_hklm_string(subkey: &str, value_name: &str) -> Option<String> {
    let sk = HSTRING::from(subkey);
    let vn = HSTRING::from(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &sk, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut rtype = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let ok = RegQueryValueExW(hkey, &vn, None, Some(&mut rtype), None, Some(&mut size)).is_ok();
        let out = if ok && size >= 2 && size < 4096 {
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(
                hkey,
                &vn,
                None,
                Some(&mut rtype),
                Some(buf.as_mut_ptr()),
                Some(&mut size),
            )
            .is_ok()
            {
                let u16s: Vec<u16> = buf
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&w| w != 0)
                    .collect();
                let s = String::from_utf16_lossy(&u16s).trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            } else {
                None
            }
        } else {
            None
        };
        let _ = RegCloseKey(hkey);
        out
    }
}

fn query_gpu_name() -> String {
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut fallback: Option<String> = None;
            let mut idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                idx += 1;
                if let Ok(desc) = adapter.GetDesc1() {
                    let nul = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    let name = String::from_utf16_lossy(&desc.Description[..nul])
                        .trim()
                        .to_string();
                    if name.is_empty() {
                        continue;
                    }
                    let is_sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
                    if !is_sw {
                        return name;
                    }
                    if fallback.is_none() {
                        fallback = Some(name);
                    }
                }
            }
            if let Some(fb) = fallback {
                return fb;
            }
        }
    }
    read_hklm_string(
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000",
        "DriverDesc",
    )
    .unwrap_or_else(|| "Direct3D 11 GPU".to_string())
}

fn query_os_version() -> String {
    let subkey = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build_str = read_hklm_string(subkey, "CurrentBuildNumber").unwrap_or_default();
    let build_num: u32 = build_str.parse().unwrap_or(0);
    let mut product = read_hklm_string(subkey, "ProductName")
        .unwrap_or_else(|| "Windows".to_string());
    if build_num >= 22000 && product.contains("Windows 10") {
        product = product.replace("Windows 10", "Windows 11");
    }
    let display_ver = read_hklm_string(subkey, "DisplayVersion").unwrap_or_default();
    match (display_ver.is_empty(), build_str.is_empty()) {
        (false, false) => format!("{product} {display_ver} (Build {build_str})"),
        (true, false) => format!("{product} (Build {build_str})"),
        _ => product,
    }
}

pub fn query_pc_specs(screen_w: u32, screen_h: u32) -> PcSpecs {
    let cpu = read_hklm_string(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
    .unwrap_or_else(|| "x86_64 Processor".to_string());
    let gpu = query_gpu_name();
    let os_version = query_os_version();
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let display = format!("{screen_w} × {screen_h} px  ·  {threads} Threads");
    PcSpecs {
        cpu,
        gpu,
        os_version,
        display,
    }
}

pub fn query_live_ram_stats() -> LiveRamStats {
    let mut total_gb = 0.0_f32;
    let mut avail_gb = 0.0_f32;
    let mut used_gb = 0.0_f32;
    let mut load_pct = 0u32;
    let mut app_ram_mb = 0.0_f32;

    unsafe {
        let mut ms: MemoryStatusEx = std::mem::zeroed();
        ms.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
        if GlobalMemoryStatusEx(&mut ms) != 0 && ms.ull_total_phys > 0 {
            const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;
            let total = ms.ull_total_phys as f64 / BYTES_PER_GB;
            let avail = ms.ull_avail_phys as f64 / BYTES_PER_GB;
            let used = (total - avail).max(0.0);
            total_gb = total as f32;
            avail_gb = avail as f32;
            used_gb = used as f32;
            load_pct = ms.dw_memory_load.min(100);
        }

        let mut pmc: ProcessMemoryCounters = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            app_ram_mb = (pmc.working_set_size as f64 / (1024.0 * 1024.0)) as f32;
        }
    }

    LiveRamStats {
        total_gb,
        used_gb,
        avail_gb,
        load_pct,
        app_ram_mb,
    }
}

pub fn format_ram_lines(ram: &LiveRamStats) -> (String, String) {
    (
        format!("{:.1} GB / {:.1} GB TERPAKAI", ram.used_gb, ram.total_gb),
        format!("TERSEDIA {:.1} GB", ram.avail_gb),
    )
}

pub fn format_app_ram_mb(mb: f32) -> String {
    format!("NOTHING OS RAM: {:.1} MB", mb.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_ffi_structs_match_win64_abi_and_read_live_ram() {
        assert_eq!(std::mem::size_of::<MemoryStatusEx>(), 64);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<ProcessMemoryCounters>(), 72);

        let ram = query_live_ram_stats();
        assert!(ram.total_gb > 0.5, "expected real system RAM > 0.5 GB");
        assert!(ram.app_ram_mb > 0.5, "expected non-zero process working set MB");

        let (summary, avail) = format_ram_lines(&LiveRamStats {
            total_gb: 16.0,
            used_gb: 7.4,
            avail_gb: 8.6,
            load_pct: 46,
            app_ram_mb: 24.5,
        });
        assert_eq!(summary, "7.4 GB / 16.0 GB TERPAKAI");
        assert_eq!(avail, "TERSEDIA 8.6 GB");
        assert_eq!(format_app_ram_mb(24.5), "NOTHING OS RAM: 24.5 MB");
    }

    #[test]
    fn customize_studio_switches_profile_and_customize_tabs_cleanly() {
        let cfg = AppConfig::default();
        let mut studio = CustomizeStudio::new(1920, 1080, &cfg);
        studio.open_panel();
        // Opens on `Profil & RAM` (section 0) with populated real specs
        assert_eq!(studio.active_section, 0);
        assert!(!studio.specs.cpu.is_empty());
        assert!(!studio.specs.gpu.is_empty());

        let (px, py, pw, _) = studio.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;

        // Clicking inside content area on Profil & RAM does not trigger Customize controls
        assert_eq!(
            studio.hit_test_click(cx + cw * 0.5, py + 180.0),
            CustomizeAction::None
        );

        // Sidebar item 3 (`Font & Layar Kunci`) switches to Customize controls
        let _ = studio.hit_test_click(px + 60.0, py + 108.0 + 3.0 * 40.0 + 16.0);
        assert_eq!(studio.active_section, 3);

        // Lockscreen clock style middle button selects DotMatrix
        assert_eq!(
            studio.hit_test_click(cx + cw * 0.5, py + 296.0),
            CustomizeAction::SetLockClockStyle(LockClockStyle::DotMatrix)
        );
        assert_eq!(studio.lock_clock_style, LockClockStyle::DotMatrix);

        // Opacity slider click + drag scrubs smoothly
        let act = studio.hit_test_click(cx + cw * 0.5, py + 180.0);
        assert!(matches!(act, CustomizeAction::SetDockOpacity(_)));
        assert!(studio.dragging_opacity);
        let (dirty, drag_act) = studio.on_mouse_move(cx + cw * 0.9, py + 180.0);
        assert!(dirty);
        assert!(matches!(drag_act, CustomizeAction::SetDockOpacity(v) if v > 0.85));
        studio.on_mouse_up();
        assert!(!studio.dragging_opacity);

        // Global UI Scale slider & quick preset pill (125% for 2K)
        let sc_act = studio.hit_test_click(cx + cw - 80.0, py + 332.0);
        assert_eq!(sc_act, CustomizeAction::SetUiScale(1.25));
        assert!((studio.ui_scale - 1.25).abs() < 0.01);
        let sc_drag_start = studio.hit_test_click(cx + cw * 0.5, py + 362.0);
        assert!(matches!(sc_drag_start, CustomizeAction::SetUiScale(_)));
        assert!(studio.dragging_scale);
        let (sc_dirty, sc_drag_act) = studio.on_mouse_move(cx + cw, py + 362.0);
        assert!(sc_dirty);
        assert_eq!(sc_drag_act, CustomizeAction::SetUiScale(1.50));
        studio.on_mouse_up();
        assert!(!studio.dragging_scale);

        // Switching back to `Profil & RAM` (item 0) works cleanly
        let _ = studio.hit_test_click(px + 60.0, py + 108.0 + 16.0);
        assert_eq!(studio.active_section, 0);

        // Sidebar Desktop Widgets buttons (`+ TAMBAH WIDGET` & `WIDGET: AKTIF/MATI`)
        let (_, _, _, ph) = studio.panel_rect();
        assert_eq!(
            studio.hit_test_click(px + 80.0, py + ph - 104.0),
            CustomizeAction::OpenWidgetPicker
        );
        assert_eq!(
            studio.hit_test_click(px + 80.0, py + ph - 64.0),
            CustomizeAction::ToggleDesktopWidgets
        );
        assert!(!studio.widgets_enabled);

        // Title bar drag moves Settings window smoothly and clamps on screen.
        let (x0, y0, _, _) = studio.panel_rect();
        let _ = studio.hit_test_click(x0 + 140.0, y0 + 20.0);
        assert!(studio.dragging_window);
        let (d, _) = studio.on_mouse_move(x0 + 260.0, y0 + 90.0);
        assert!(d);
        let (x1, y1, _, _) = studio.panel_rect();
        assert!((x1 - (x0 + 120.0)).abs() < 1.0);
        assert!((y1 - (y0 + 70.0)).abs() < 1.0);
        studio.on_mouse_up();
        assert!(!studio.dragging_window);

        // Sidebar item 4 (`Windows Debloat`) supports Full Debloat vs Customize toggle + Apply
        let (px, py, pw, ph) = studio.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;
        let _ = studio.hit_test_click(px + 60.0, py + 108.0 + 4.0 * 40.0 + 16.0);
        assert_eq!(studio.active_section, 4);
        assert_eq!(studio.debloat_mode, DebloatMode::Full);

        // Switch to Customize mode
        let _ = studio.hit_test_click(cx + cw * 0.75, py + 90.0);
        assert_eq!(studio.debloat_mode, DebloatMode::Customize);
        let before = studio.debloat_selection.apps[0];
        // Toggle first Windows app checkbox
        let _ = studio.hit_test_click(cx + 40.0, py + 154.0);
        assert_eq!(studio.debloat_selection.apps[0], !before);
        // Click Apply Selected -> emits RunDebloat with custom selection
        let run_act = studio.hit_test_click(cx + 80.0, py + ph - 76.0);
        assert_eq!(run_act, CustomizeAction::RunDebloat(studio.debloat_selection));
        assert!(studio.debloat_busy);
    }
}
