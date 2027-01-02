//! Customizable Desktop Widgets for Nothing Desktop OS (Nothing OS 5.0 Dark Glass aesthetic).
//!
//! Features:
//! - 5 Nothing-style desktop widgets: `Clock`, `SystemRam`, `Weather`, `QuickNote`, `Media`.
//! - Preset sizes (`Small1x1` 156×156, `Wide2x1` 328×156, `Large2x2` 328×328) + live bottom-right
//!   corner drag resizing clamped smoothly to `136..=440` px.
//! - Free drag-to-arrange with `16px` grid snap on release and screen-bounds clamping.
//! - Hover / edit-mode `[×]` remove badge, `[⤢]` preset-cycle badge, and floating `TAMBAH WIDGET`
//!   picker modal.
//! - Atomic JSON persistence (`.tmp` + `sync_all` + rename) to `%APPDATA%\NothingDesktopOS\widgets.json`.
//! - Lazy `GlobalMemoryStatusEx` polling (every 2s only when enabled and a `SystemRam` widget exists).

use std::fs;
use std::io::Write;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FILL_MODE_WINDING, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1Geometry, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS1_NONE,
    D2D1_LAYER_PARAMETERS1, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

use crate::config::{tr, Language, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;
use crate::shell::widgets_extra::ExtraWidgetState;

/// Minimum width or height (px) when corner-resizing a desktop widget.
pub const WIDGET_MIN_SIZE: f32 = 136.0;
/// Maximum width or height (px) when corner-resizing a desktop widget.
pub const WIDGET_MAX_SIZE: f32 = 440.0;
/// Grid spacing (px) used to snap widget `(x, y)` coordinates on drag release.
pub const WIDGET_GRID_SNAP: f32 = 16.0;

const MARGIN_LEFT: f32 = 16.0;
const MARGIN_RIGHT: f32 = 16.0;
const MARGIN_TOP: f32 = 56.0;
const MARGIN_BOTTOM: f32 = 96.0;
const BADGE_SIZE: f32 = 22.0;
const RESIZE_GRIP_SIZE: f32 = 18.0;
const RAM_POLL_INTERVAL: Duration = Duration::from_secs(2);
const NOTE_POLL_INTERVAL: Duration = Duration::from_secs(5);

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

#[derive(Debug, Clone, Copy, Default)]
struct RamSnapshot {
    total_gb: f32,
    used_gb: f32,
    avail_gb: f32,
    load_pct: u32,
    app_ram_mb: f32,
}

fn query_ram_snapshot() -> RamSnapshot {
    let mut snap = RamSnapshot::default();
    unsafe {
        let mut ms: MemoryStatusEx = std::mem::zeroed();
        ms.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
        if GlobalMemoryStatusEx(&mut ms) != 0 && ms.ull_total_phys > 0 {
            const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;
            let total = ms.ull_total_phys as f64 / BYTES_PER_GB;
            let avail = ms.ull_avail_phys as f64 / BYTES_PER_GB;
            snap.total_gb = total as f32;
            snap.avail_gb = avail as f32;
            snap.used_gb = (total - avail).max(0.0) as f32;
            snap.load_pct = ms.dw_memory_load.min(100);
        }
        let mut pmc: ProcessMemoryCounters = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            snap.app_ram_mb = (pmc.working_set_size as f64 / (1024.0 * 1024.0)) as f32;
        }
    }
    snap
}

fn send_media_key(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Available desktop widget types (5 core + 20 adaptive resizable widgets = 25 total).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetKind {
    Clock,
    SystemRam,
    Weather,
    QuickNote,
    Media,
    // 01-05: Sistem & Performa PC
    CpuLoad,
    GpuTemp,
    StorageDrives,
    NetworkSpeed,
    BatteryPower,
    // 06-10: Waktu, Fokus & Kalender
    AnalogClock,
    WorldClock,
    PomodoroFocus,
    Stopwatch,
    MiniCalendar,
    // 11-15: Produktivitas & Catatan Cepat
    ChecklistTodo,
    CountdownEvent,
    ClipboardVault,
    MiniCalculator,
    DailyQuote,
    // 16-20: Kontrol, Media & Gaya Hidup
    VolumeDial,
    QuickLaunch4,
    GamingPing,
    PhotoFrame,
    QuickActions,
}

const PICKER_CATEGORIES: [&str; 5] = ["SEMUA", "SISTEM", "WAKTU", "KERJA", "KONTROL"];
const PICKER_CATEGORIES_EN: [&str; 5] = ["ALL", "SYSTEM", "TIME", "WORK", "CONTROL"];
const PICKER_VISIBLE_ROWS: usize = 6;

impl WidgetKind {
    /// All 25 supported desktop widget kinds in picker display order.
    pub const ALL: [WidgetKind; 25] = [
        WidgetKind::Clock,
        WidgetKind::SystemRam,
        WidgetKind::Weather,
        WidgetKind::QuickNote,
        WidgetKind::Media,
        WidgetKind::CpuLoad,
        WidgetKind::GpuTemp,
        WidgetKind::StorageDrives,
        WidgetKind::NetworkSpeed,
        WidgetKind::BatteryPower,
        WidgetKind::AnalogClock,
        WidgetKind::WorldClock,
        WidgetKind::PomodoroFocus,
        WidgetKind::Stopwatch,
        WidgetKind::MiniCalendar,
        WidgetKind::ChecklistTodo,
        WidgetKind::CountdownEvent,
        WidgetKind::ClipboardVault,
        WidgetKind::MiniCalculator,
        WidgetKind::DailyQuote,
        WidgetKind::VolumeDial,
        WidgetKind::QuickLaunch4,
        WidgetKind::GamingPing,
        WidgetKind::PhotoFrame,
        WidgetKind::QuickActions,
    ];

    /// Category index matching `PICKER_CATEGORIES` (1=Sistem, 2=Waktu, 3=Kerja, 4=Kontrol).
    pub fn category(self) -> usize {
        match self {
            WidgetKind::SystemRam
            | WidgetKind::CpuLoad
            | WidgetKind::GpuTemp
            | WidgetKind::StorageDrives
            | WidgetKind::NetworkSpeed
            | WidgetKind::BatteryPower => 1,
            WidgetKind::Clock
            | WidgetKind::Weather
            | WidgetKind::AnalogClock
            | WidgetKind::WorldClock
            | WidgetKind::PomodoroFocus
            | WidgetKind::Stopwatch
            | WidgetKind::MiniCalendar => 2,
            WidgetKind::QuickNote
            | WidgetKind::ChecklistTodo
            | WidgetKind::CountdownEvent
            | WidgetKind::ClipboardVault
            | WidgetKind::MiniCalculator
            | WidgetKind::DailyQuote => 3,
            WidgetKind::Media
            | WidgetKind::VolumeDial
            | WidgetKind::QuickLaunch4
            | WidgetKind::GamingPing
            | WidgetKind::PhotoFrame
            | WidgetKind::QuickActions => 4,
        }
    }

    /// Display label shown in the Widget Picker.
    pub fn label(self) -> &'static str {
        self.label_lang(Language::Id)
    }

    /// Localized display label shown in the Widget Picker.
    pub fn label_lang(self, lang: Language) -> &'static str {
        match self {
            WidgetKind::Clock => tr(lang, "Jam Nothing", "Nothing Clock"),
            WidgetKind::SystemRam => tr(lang, "Monitor RAM", "RAM Monitor"),
            WidgetKind::Weather => tr(lang, "Cuaca Lokal", "Local Weather"),
            WidgetKind::QuickNote => tr(lang, "Catatan Cepat", "Quick Note"),
            WidgetKind::Media => tr(lang, "Kontrol Media", "Media Control"),
            WidgetKind::CpuLoad => "CPU Load Dial",
            WidgetKind::GpuTemp => "CPU & GPU Temp",
            WidgetKind::StorageDrives => "Storage Drives",
            WidgetKind::NetworkSpeed => "Network Speed",
            WidgetKind::BatteryPower => "Battery & Power",
            WidgetKind::AnalogClock => "Analog Clock",
            WidgetKind::WorldClock => "World Clock",
            WidgetKind::PomodoroFocus => "Pomodoro Focus",
            WidgetKind::Stopwatch => "Stopwatch",
            WidgetKind::MiniCalendar => "Mini Calendar",
            WidgetKind::ChecklistTodo => "Checklist To-Do",
            WidgetKind::CountdownEvent => "Countdown Event",
            WidgetKind::ClipboardVault => "Clipboard Vault",
            WidgetKind::MiniCalculator => "Mini Calculator",
            WidgetKind::DailyQuote => "Daily Quote",
            WidgetKind::VolumeDial => "Volume Dial",
            WidgetKind::QuickLaunch4 => "Quick Launch 4",
            WidgetKind::GamingPing => "Gaming Ping",
            WidgetKind::PhotoFrame => "Photo Frame",
            WidgetKind::QuickActions => "Quick Actions",
        }
    }

    /// Short description shown in the Widget Picker.
    pub fn subtitle(self) -> &'static str {
        self.subtitle_lang(Language::Id)
    }

    /// Localized short description shown in the Widget Picker.
    pub fn subtitle_lang(self, lang: Language) -> &'static str {
        match self {
            WidgetKind::Clock => tr(lang, "Jam NDOT 47, tanggal & dial analog", "NDOT 47 clock, date & analog dial"),
            WidgetKind::SystemRam => tr(lang, "Pemakaian RAM real-time & LED bar", "Real-time RAM usage & LED bar"),
            WidgetKind::Weather => tr(lang, "Suhu lokal & prakiraan harian", "Local temperature & daily forecast"),
            WidgetKind::QuickNote => tr(lang, "Pratinjau otomatis Nothing Notes", "Auto preview of Nothing Notes"),
            WidgetKind::Media => tr(lang, "Putar / jeda & lompat trek cepat", "Play / pause & quick track skip"),
            WidgetKind::CpuLoad => tr(lang, "Beban CPU real-time & grafik LED core", "Live CPU load & core LED graph"),
            WidgetKind::GpuTemp => tr(lang, "Suhu CPU & GPU real-time (°C) + VRAM", "Live CPU & GPU temperatures (°C) + VRAM"),
            WidgetKind::StorageDrives => tr(lang, "Auto-detect kapasitas bebas SSD & HDD", "Auto-detect free SSD & HDD space"),
            WidgetKind::NetworkSpeed => tr(lang, "Kecepatan unduh & unggah real-time", "Live download & upload speeds"),
            WidgetKind::BatteryPower => tr(lang, "Binary Flip daya baterai & status AC", "Binary Flip battery & AC status"),
            WidgetKind::AnalogClock => tr(lang, "Jam analog minimalis dengan titik detik", "Minimal analog clock with second dot"),
            WidgetKind::WorldClock => tr(lang, "Pantau 1–4 zona waktu dunia sekaligus", "Track 1–4 world time zones"),
            WidgetKind::PomodoroFocus => tr(lang, "Timer fokus 1-klik + preset 25/50/5m", "1-click focus timer + 25/50/5m presets"),
            WidgetKind::Stopwatch => tr(lang, "Stopwatch cepat + catatan 4 lap", "Quick stopwatch + 4 lap history"),
            WidgetKind::MiniCalendar => tr(lang, "Tanggal harian, mingguan & grid bulan", "Daily, weekly & full month grid"),
            WidgetKind::ChecklistTodo => tr(lang, "Binary Flip checklist tugas 1-klik", "Binary Flip 1-click task checklist"),
            WidgetKind::CountdownEvent => tr(lang, "Hitung mundur jadwal / deadline penting", "Count down days to deadlines"),
            WidgetKind::ClipboardVault => tr(lang, "Riwayat 3 teks terakhir + 1-klik salin", "Last 3 copied items, 1-click copy"),
            WidgetKind::MiniCalculator => tr(lang, "Hitung cepat langsung di desktop", "Quick math right on your desktop"),
            WidgetKind::DailyQuote => tr(lang, "Kutipan editorial harian Newsreader", "Daily Newsreader editorial quote"),
            WidgetKind::VolumeDial => tr(lang, "Scroll / klik atur volume master PC", "Scroll / click master PC volume"),
            WidgetKind::QuickLaunch4 => tr(lang, "4 pintasan aplikasi favorit 1-klik", "4 favorite app shortcuts, 1-click"),
            WidgetKind::GamingPing => tr(lang, "Cek ping & kestabilan koneksi live", "Live ping & connection stability"),
            WidgetKind::PhotoFrame => tr(lang, "Bingkai visual galeri interaktif", "Interactive gallery visual frame"),
            WidgetKind::QuickActions => tr(lang, "Lock, Screenshot, Sleep & Mute 1-klik", "1-click Lock, Screenshot, Sleep & Mute"),
        }
    }

    /// Stem of the downloaded SVG icon in `assets/icons/`.
    pub fn icon_name(self) -> &'static str {
        match self {
            WidgetKind::Clock => "clock",
            WidgetKind::SystemRam => "monitor",
            WidgetKind::Weather => "weather",
            WidgetKind::QuickNote => "notes",
            WidgetKind::Media => "music",
            WidgetKind::CpuLoad => "task_manager",
            WidgetKind::GpuTemp => "nvidia",
            WidgetKind::StorageDrives => "disk_cleanup",
            WidgetKind::NetworkSpeed => "cloudflare",
            WidgetKind::BatteryPower => "power",
            WidgetKind::AnalogClock => "clock",
            WidgetKind::WorldClock => "browser",
            WidgetKind::PomodoroFocus => "recorder",
            WidgetKind::Stopwatch => "clock",
            WidgetKind::MiniCalendar => "calendar",
            WidgetKind::ChecklistTodo => "list",
            WidgetKind::CountdownEvent => "calendar",
            WidgetKind::ClipboardVault => "notes",
            WidgetKind::MiniCalculator => "calculator",
            WidgetKind::DailyQuote => "notes",
            WidgetKind::VolumeDial => "headphones",
            WidgetKind::QuickLaunch4 => "layout_grid",
            WidgetKind::GamingPing => "game_bar",
            WidgetKind::PhotoFrame => "gallery",
            WidgetKind::QuickActions => "lock",
        }
    }

    /// Sensible initial size preset when newly added to the desktop.
    pub fn default_size(self) -> WidgetSize {
        match self {
            WidgetKind::Clock
            | WidgetKind::Weather
            | WidgetKind::CpuLoad
            | WidgetKind::BatteryPower
            | WidgetKind::AnalogClock
            | WidgetKind::Stopwatch
            | WidgetKind::VolumeDial => WidgetSize::Small1x1,
            WidgetKind::MiniCalendar
            | WidgetKind::ChecklistTodo
            | WidgetKind::ClipboardVault
            | WidgetKind::MiniCalculator
            | WidgetKind::PhotoFrame => WidgetSize::Large2x2,
            WidgetKind::SystemRam
            | WidgetKind::QuickNote
            | WidgetKind::Media
            | WidgetKind::GpuTemp
            | WidgetKind::StorageDrives
            | WidgetKind::NetworkSpeed
            | WidgetKind::WorldClock
            | WidgetKind::PomodoroFocus
            | WidgetKind::CountdownEvent
            | WidgetKind::DailyQuote
            | WidgetKind::QuickLaunch4
            | WidgetKind::GamingPing
            | WidgetKind::QuickActions => WidgetSize::Wide2x1,
        }
    }
}

/// Standard Nothing OS grid size presets for desktop widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetSize {
    Small1x1,
    Wide2x1,
    Large2x2,
}

impl WidgetSize {
    /// Returns `(width, height)` in logical pixels for the preset.
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            WidgetSize::Small1x1 => (156.0, 156.0),
            WidgetSize::Wide2x1 => (328.0, 156.0),
            WidgetSize::Large2x2 => (328.0, 328.0),
        }
    }

    /// Cycles `Small1x1 -> Wide2x1 -> Large2x2 -> Small1x1`.
    pub fn next(self) -> Self {
        match self {
            WidgetSize::Small1x1 => WidgetSize::Wide2x1,
            WidgetSize::Wide2x1 => WidgetSize::Large2x2,
            WidgetSize::Large2x2 => WidgetSize::Small1x1,
        }
    }

    /// Short size badge text.
    pub fn label(self) -> &'static str {
        match self {
            WidgetSize::Small1x1 => "1×1",
            WidgetSize::Wide2x1 => "2×1",
            WidgetSize::Large2x2 => "2×2",
        }
    }

    /// Picks the closest preset for a custom `(w, h)` size.
    pub fn nearest(w: f32, h: f32) -> Self {
        if h >= 240.0 {
            WidgetSize::Large2x2
        } else if w >= 240.0 {
            WidgetSize::Wide2x1
        } else {
            WidgetSize::Small1x1
        }
    }
}

/// Persisted state for one desktop widget instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesktopWidgetInstance {
    pub id: u32,
    pub kind: WidgetKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub size_preset: WidgetSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interaction {
    None,
    Dragging {
        id: u32,
        offset_x: i32,
        offset_y: i32,
    },
    Resizing {
        id: u32,
        start_x: i32,
        start_y: i32,
        orig_w: i32,
        orig_h: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoverControl {
    None,
    Body(u32),
    Remove(u32),
    CycleSize(u32),
    ResizeGrip(u32),
    MediaPrev(u32),
    MediaPlayPause(u32),
    MediaNext(u32),
    EditBarAdd,
    EditBarDone,
    PickerClose,
    PickerCategory(usize),
    PickerRow(usize),
    PickerEditToggle,
    PickerReset,
}

/// Returns `%APPDATA%\NothingDesktopOS\widgets.json`.
pub fn default_widgets_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("NothingDesktopOS").join("widgets.json")
}

/// Snaps a coordinate to the nearest `16px` desktop grid line.
pub fn snap_to_grid(v: f32) -> f32 {
    if !v.is_finite() {
        return MARGIN_LEFT;
    }
    (v / WIDGET_GRID_SNAP).round() * WIDGET_GRID_SNAP
}

fn clamp_widget_bounds(w: &mut DesktopWidgetInstance, screen_w: u32, screen_h: u32) {
    let sw = (screen_w as f32).max(640.0);
    let sh = (screen_h as f32).max(480.0);

    w.w = if w.w.is_finite() {
        w.w.clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE)
    } else {
        w.size_preset.dimensions().0
    };
    w.h = if w.h.is_finite() {
        w.h.clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE)
    } else {
        w.size_preset.dimensions().1
    };

    let max_x = (sw - w.w - MARGIN_RIGHT).max(MARGIN_LEFT);
    let max_y = (sh - w.h - MARGIN_BOTTOM).max(MARGIN_TOP);
    w.x = if w.x.is_finite() {
        w.x.clamp(MARGIN_LEFT, max_x)
    } else {
        MARGIN_LEFT
    };
    w.y = if w.y.is_finite() {
        w.y.clamp(MARGIN_TOP, max_y)
    } else {
        MARGIN_TOP
    };
}

/// Builds the default first-run desktop widget layout (top-right Clock `1×1` + SystemRam `2×1`).
pub fn default_widget_layout(screen_w: u32, screen_h: u32) -> Vec<DesktopWidgetInstance> {
    let sw = (screen_w as f32).max(800.0);
    let right_edge = (sw - 28.0).max(360.0);

    let (clk_w, clk_h) = WidgetSize::Small1x1.dimensions();
    let (ram_w, ram_h) = WidgetSize::Wide2x1.dimensions();

    let mut clk = DesktopWidgetInstance {
        id: 1,
        kind: WidgetKind::Clock,
        x: snap_to_grid((right_edge - clk_w).max(MARGIN_LEFT)),
        y: snap_to_grid(64.0),
        w: clk_w,
        h: clk_h,
        size_preset: WidgetSize::Small1x1,
    };
    let mut ram = DesktopWidgetInstance {
        id: 2,
        kind: WidgetKind::SystemRam,
        x: snap_to_grid((right_edge - ram_w).max(MARGIN_LEFT)),
        y: snap_to_grid(64.0 + clk_h + 16.0),
        w: ram_w,
        h: ram_h,
        size_preset: WidgetSize::Wide2x1,
    };
    clamp_widget_bounds(&mut clk, screen_w, screen_h);
    clamp_widget_bounds(&mut ram, screen_w, screen_h);
    vec![clk, ram]
}

/// Loads desktop widgets from `path`, falling back to [`default_widget_layout`] when missing or corrupt.
pub fn load_widgets_from(path: &Path, screen_w: u32, screen_h: u32) -> Vec<DesktopWidgetInstance> {
    let Ok(raw) = fs::read_to_string(path) else {
        return default_widget_layout(screen_w, screen_h);
    };
    let Ok(mut list) = serde_json::from_str::<Vec<DesktopWidgetInstance>>(&raw) else {
        return default_widget_layout(screen_w, screen_h);
    };
    let mut next_id = 1u32;
    let mut seen_ids = std::collections::HashSet::new();
    for item in &mut list {
        if item.id == 0 || !seen_ids.insert(item.id) {
            while !seen_ids.insert(next_id) {
                next_id = next_id.saturating_add(1);
            }
            item.id = next_id;
        }
        clamp_widget_bounds(item, screen_w, screen_h);
    }
    list
}

/// Atomically persists desktop widget layout as pretty JSON via sibling `.tmp` + `sync_all` + rename.
pub fn save_widgets_atomic(path: &Path, widgets: &[DesktopWidgetInstance]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "widgets.json".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    let json = serde_json::to_vec_pretty(widgets)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&json)?;
        file.sync_all()?;
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

fn read_quick_note_preview(storage_path: &Path) -> String {
    let note_path = storage_path
        .parent()
        .map(|p| p.join("notes.txt"))
        .unwrap_or_else(|| PathBuf::from("notes.txt"));
    if let Ok(raw) = fs::read_to_string(&note_path) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let preview: String = trimmed.chars().take(240).collect();
            return preview;
        }
    }
    "Fokus Hari Ini\n• Desktop bersih & ringan\n• Alt+Space untuk Spotlight".to_string()
}

fn extract_temp_from_date(date_line: &str) -> String {
    for tok in date_line.split_whitespace() {
        if tok.contains('°') {
            return tok.to_string();
        }
    }
    "24\u{00B0}C".to_string()
}

fn pt_in(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn rects_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 + 8.0
        && a.0 + a.2 + 8.0 > b.0
        && a.1 < b.1 + b.3 + 8.0
        && a.1 + a.3 + 8.0 > b.1
}

/// Subtracts an occluder rectangle `cut` from visible rectangle `r`, pushing up to 4 non-overlapping
/// remaining sub-rectangles into `out`.
fn subtract_rect(
    r: (f32, f32, f32, f32),
    cut: (f32, f32, f32, f32),
    out: &mut Vec<(f32, f32, f32, f32)>,
) {
    let (rx, ry, rw, rh) = r;
    let rr = rx + rw;
    let rb = ry + rh;
    let (cx, cy, cw, ch) = cut;
    let cr = cx + cw;
    let cb = cy + ch;

    if cw <= 0.0 || ch <= 0.0 || rr <= cx || rx >= cr || rb <= cy || ry >= cb {
        out.push(r);
        return;
    }

    let ix0 = rx.max(cx);
    let iy0 = ry.max(cy);
    let ix1 = rr.min(cr);
    let iy1 = rb.min(cb);

    if iy0 > ry + 2.0 {
        out.push((rx, ry, rw, iy0 - ry));
    }
    if rb > iy1 + 2.0 {
        out.push((rx, iy1, rw, rb - iy1));
    }
    if ix0 > rx + 2.0 && iy1 > iy0 + 2.0 {
        out.push((rx, iy0, ix0 - rx, iy1 - iy0));
    }
    if rr > ix1 + 2.0 && iy1 > iy0 + 2.0 {
        out.push((ix1, iy0, rr - ix1, iy1 - iy0));
    }
}

/// Interactive Desktop Widgets manager (render, drag-to-arrange, corner resize, preset cycle, picker).
#[derive(Debug, Clone)]
pub struct DesktopWidgets {
    pub enabled: bool,
    pub edit_mode: bool,
    pub picker_open: bool,
    pub lang: Language,
    pub widgets: Vec<DesktopWidgetInstance>,
    screen_w: u32,
    screen_h: u32,
    storage_path: PathBuf,
    next_id: u32,
    occluders: Vec<(f32, f32, f32, f32)>,
    interaction: Interaction,
    hover: HoverControl,
    picker_category: usize,
    picker_scroll: usize,
    picker_anim: Spring1D,
    edit_anim: Spring1D,
    ram: RamSnapshot,
    last_ram_poll: Instant,
    note_preview: String,
    last_note_poll: Instant,
    media_playing: bool,
    eq_phase: f32,
    extra: ExtraWidgetState,
    dirty_flag: bool,
}

impl DesktopWidgets {
    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
        for w in &mut self.widgets {
            clamp_widget_bounds(w, screen_w, screen_h);
        }
        self.dirty_flag = true;
    }

    /// Creates the desktop widgets manager backed by `%APPDATA%\NothingDesktopOS\widgets.json`.
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self::new_with_path(screen_w, screen_h, default_widgets_path())
    }

    /// Creates a desktop widgets manager backed by a custom JSON path (useful for tests).
    pub fn new_with_path(screen_w: u32, screen_h: u32, storage_path: PathBuf) -> Self {
        let widgets = load_widgets_from(&storage_path, screen_w, screen_h);
        let next_id = widgets.iter().map(|w| w.id).max().unwrap_or(0).saturating_add(1);
        let has_ram = widgets.iter().any(|w| w.kind == WidgetKind::SystemRam);
        let has_note = widgets.iter().any(|w| w.kind == WidgetKind::QuickNote);
        let ram = if has_ram {
            query_ram_snapshot()
        } else {
            RamSnapshot::default()
        };
        let note_preview = if has_note {
            read_quick_note_preview(&storage_path)
        } else {
            "Fokus Hari Ini\n• Desktop bersih & ringan\n• Alt+Space untuk Spotlight".to_string()
        };
        let extra = ExtraWidgetState::new(&storage_path);
        Self {
            enabled: true,
            edit_mode: false,
            picker_open: false,
            lang: Language::Id,
            widgets,
            screen_w,
            screen_h,
            storage_path,
            next_id,
            occluders: Vec::new(),
            interaction: Interaction::None,
            hover: HoverControl::None,
            picker_category: 0,
            picker_scroll: 0,
            picker_anim: Spring1D::new(0.0),
            edit_anim: Spring1D::new(0.0),
            ram,
            last_ram_poll: Instant::now(),
            note_preview,
            last_note_poll: Instant::now(),
            media_playing: true,
            eq_phase: 0.0,
            extra,
            dirty_flag: true,
        }
    }

    /// Enables or disables rendering and desktop hit-testing of widgets.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.edit_mode = false;
            self.edit_anim.set_target(0.0);
            self.interaction = Interaction::None;
            self.hover = HoverControl::None;
        }
        self.dirty_flag = true;
    }

    /// Toggles desktop widgets visibility and returns the new state.
    pub fn toggle_enabled(&mut self) -> bool {
        let next = !self.enabled;
        self.set_enabled(next);
        next
    }

    /// Toggles desktop widget edit mode and returns the new state.
    pub fn toggle_edit_mode(&mut self) -> bool {
        if !self.enabled {
            self.enabled = true;
        }
        self.edit_mode = !self.edit_mode;
        self.edit_anim.set_target(if self.edit_mode { 1.0 } else { 0.0 });
        self.dirty_flag = true;
        self.edit_mode
    }

    /// Opens the floating `TAMBAH WIDGET` picker modal.
    pub fn open_picker(&mut self) {
        self.picker_open = true;
        self.picker_anim.set_target(1.0);
        self.dirty_flag = true;
    }

    /// Closes the floating `TAMBAH WIDGET` picker modal.
    pub fn close_picker(&mut self) {
        self.picker_open = false;
        self.picker_anim.set_target(0.0);
        if matches!(
            self.hover,
            HoverControl::PickerClose
                | HoverControl::PickerCategory(_)
                | HoverControl::PickerRow(_)
                | HoverControl::PickerEditToggle
                | HoverControl::PickerReset
        ) {
            self.hover = HoverControl::None;
        }
        self.dirty_flag = true;
    }

    /// Toggles the floating `TAMBAH WIDGET` picker modal.
    pub fn toggle_picker(&mut self) {
        if self.picker_open {
            self.close_picker();
        } else {
            self.open_picker();
        }
    }

    /// Returns `true` while the user is dragging or resizing a widget.
    pub fn is_dragging(&self) -> bool {
        !matches!(self.interaction, Interaction::None)
    }

    /// Returns `true` when widget modal/edit springs or active timers are animating.
    pub fn is_animating(&self) -> bool {
        !self.picker_anim.is_settled()
            || !self.edit_anim.is_settled()
            || self.is_dragging()
            || (self.enabled && self.extra.is_timer_active())
    }

    /// Returns and clears the internal dirty flag (set when RAM/note telemetry refreshes).
    pub fn take_dirty(&mut self) -> bool {
        let d = self.dirty_flag;
        self.dirty_flag = false;
        d
    }

    /// Persists the current widget list atomically to `widgets.json`.
    pub fn save(&self) -> std::io::Result<()> {
        save_widgets_atomic(&self.storage_path, &self.widgets)
    }

    /// Adds a new widget of `kind` in a non-overlapping desktop slot, persists atomically, and returns its ID.
    pub fn add_widget(&mut self, kind: WidgetKind) -> u32 {
        let preset = kind.default_size();
        let (w, h) = preset.dimensions();
        let (x, y) = self.find_spawn_position(w, h);
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let mut inst = DesktopWidgetInstance {
            id,
            kind,
            x,
            y,
            w,
            h,
            size_preset: preset,
        };
        clamp_widget_bounds(&mut inst, self.screen_w, self.screen_h);
        self.widgets.push(inst);
        if kind == WidgetKind::SystemRam {
            self.ram = query_ram_snapshot();
            self.last_ram_poll = Instant::now();
        } else if kind == WidgetKind::QuickNote {
            self.note_preview = read_quick_note_preview(&self.storage_path);
            self.last_note_poll = Instant::now();
        }
        let _ = self.save();
        self.dirty_flag = true;
        id
    }

    /// Removes widget `id` and persists atomically. Returns `true` if a widget was removed.
    pub fn remove_widget(&mut self, id: u32) -> bool {
        let before = self.widgets.len();
        self.widgets.retain(|w| w.id != id);
        if self.widgets.len() != before {
            if matches!(
                self.interaction,
                Interaction::Dragging { id: did, .. } | Interaction::Resizing { id: did, .. } if did == id
            ) {
                self.interaction = Interaction::None;
            }
            self.hover = HoverControl::None;
            let _ = self.save();
            self.dirty_flag = true;
            true
        } else {
            false
        }
    }

    /// Cycles widget `id` through `Small1x1 -> Wide2x1 -> Large2x2` and persists atomically.
    pub fn cycle_widget_size(&mut self, id: u32) -> bool {
        let sw = self.screen_w;
        let sh = self.screen_h;
        if let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) {
            let next = w.size_preset.next();
            let (nw, nh) = next.dimensions();
            w.size_preset = next;
            w.w = nw;
            w.h = nh;
            clamp_widget_bounds(w, sw, sh);
            let _ = self.save();
            self.dirty_flag = true;
            true
        } else {
            false
        }
    }

    /// Resets widgets to the default Clock + SystemRam layout and persists atomically.
    pub fn reset_default_layout(&mut self) {
        self.widgets = default_widget_layout(self.screen_w, self.screen_h);
        self.next_id = self
            .widgets
            .iter()
            .map(|w| w.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.interaction = Interaction::None;
        self.hover = HoverControl::None;
        self.ram = query_ram_snapshot();
        self.last_ram_poll = Instant::now();
        let _ = self.save();
        self.dirty_flag = true;
    }

    fn find_spawn_position(&self, w: f32, h: f32) -> (f32, f32) {
        let sw = (self.screen_w as f32).max(800.0);
        let sh = (self.screen_h as f32).max(600.0);
        let max_x = (sw - w - MARGIN_RIGHT).max(MARGIN_LEFT);
        let max_y = (sh - h - MARGIN_BOTTOM).max(MARGIN_TOP);

        // Scan right-to-left columns, top-to-bottom on a clean 16px grid.
        let mut col_x = snap_to_grid((sw - w - 28.0).clamp(MARGIN_LEFT, max_x));
        for _ in 0..6 {
            let mut row_y = snap_to_grid(64.0);
            while row_y <= max_y {
                let candidate = (col_x, row_y, w, h);
                if !self
                    .widgets
                    .iter()
                    .any(|o| rects_overlap(candidate, (o.x, o.y, o.w, o.h)))
                {
                    return (col_x, row_y);
                }
                row_y += 176.0;
            }
            if col_x <= MARGIN_LEFT + 16.0 {
                break;
            }
            col_x = snap_to_grid((col_x - 352.0).max(MARGIN_LEFT));
        }

        // Fallback cascade near top-right if desktop is full.
        let cascade = (self.widgets.len() as f32 % 5.0) * 32.0;
        let x = snap_to_grid((max_x - cascade).clamp(MARGIN_LEFT, max_x));
        let y = snap_to_grid((64.0 + cascade).clamp(MARGIN_TOP, max_y));
        (x, y)
    }

    fn bring_to_front(&mut self, id: u32) {
        if let Some(idx) = self.widgets.iter().position(|w| w.id == id) {
            if idx + 1 < self.widgets.len() {
                let item = self.widgets.remove(idx);
                self.widgets.push(item);
            }
        }
    }

    /// Bounding rectangle `(x, y, w, h)` of the floating `TAMBAH WIDGET` picker modal.
    pub fn picker_rect(&self) -> (f32, f32, f32, f32) {
        let pw = 480.0_f32.min((self.screen_w as f32 - 32.0).max(360.0));
        let ph = 548.0_f32.min((self.screen_h as f32 - 96.0).max(440.0));
        let px = ((self.screen_w as f32 - pw) * 0.5).max(16.0);
        let py = ((self.screen_h as f32 - ph) * 0.48).max(56.0);
        (px, py, pw, ph)
    }

    fn picker_filtered_kinds(&self) -> Vec<WidgetKind> {
        if self.picker_category == 0 {
            WidgetKind::ALL.to_vec()
        } else {
            WidgetKind::ALL
                .iter()
                .copied()
                .filter(|k| k.category() == self.picker_category)
                .collect()
        }
    }

    fn picker_category_rect(&self, idx: usize) -> (f32, f32, f32, f32) {
        let (px, py, pw, _) = self.picker_rect();
        let inner_w = pw - 36.0;
        let gap = 6.0;
        let tab_w = (inner_w - gap * (PICKER_CATEGORIES.len() as f32 - 1.0))
            / PICKER_CATEGORIES.len() as f32;
        (px + 18.0 + idx as f32 * (tab_w + gap), py + 70.0, tab_w, 28.0)
    }

    /// Scrolls the 25-widget picker list by `delta_rows` (negative = up, positive = down).
    pub fn scroll_picker(&mut self, delta_rows: isize) -> bool {
        if !self.picker_open {
            return false;
        }
        let total = self.picker_filtered_kinds().len();
        let max_off = total.saturating_sub(PICKER_VISIBLE_ROWS);
        let next = if delta_rows < 0 {
            self.picker_scroll.saturating_sub((-delta_rows) as usize)
        } else {
            (self.picker_scroll + delta_rows as usize).min(max_off)
        };
        if next != self.picker_scroll {
            self.picker_scroll = next;
            self.dirty_flag = true;
            true
        } else {
            false
        }
    }

    /// Handles mouse wheel over visible desktop widgets (e.g. VolumeDial / QuickActions).
    pub fn on_mouse_wheel(&mut self, x: f32, y: f32, delta_steps: i8) -> bool {
        if !self.enabled || self.picker_open || self.edit_mode || self.is_point_occluded(x, y) {
            return false;
        }
        let hit = self
            .widgets
            .iter()
            .rev()
            .find(|w| self.is_widget_visible(w) && pt_in(x, y, (w.x, w.y, w.w, w.h)))
            .cloned();
        if let Some(w) = hit {
            if self.extra.handle_wheel(&w, delta_steps) {
                self.dirty_flag = true;
                return true;
            }
        }
        false
    }

    fn edit_bar_rect(&self) -> (f32, f32, f32, f32) {
        let bw = 316.0;
        let bh = 34.0;
        let bx = ((self.screen_w as f32 - bw) * 0.5).max(16.0);
        (bx, 56.0, bw, bh)
    }

    fn edit_bar_add_rect(&self) -> (f32, f32, f32, f32) {
        let (bx, by, bw, _) = self.edit_bar_rect();
        (bx + bw - 148.0, by + 5.0, 72.0, 24.0)
    }

    fn edit_bar_done_rect(&self) -> (f32, f32, f32, f32) {
        let (bx, by, bw, _) = self.edit_bar_rect();
        (bx + bw - 70.0, by + 5.0, 62.0, 24.0)
    }

    fn remove_badge_rect(w: &DesktopWidgetInstance) -> (f32, f32, f32, f32) {
        (w.x + w.w - BADGE_SIZE - 8.0, w.y + 8.0, BADGE_SIZE, BADGE_SIZE)
    }

    fn cycle_badge_rect(w: &DesktopWidgetInstance) -> (f32, f32, f32, f32) {
        (
            w.x + w.w - BADGE_SIZE * 2.0 - 14.0,
            w.y + 8.0,
            BADGE_SIZE,
            BADGE_SIZE,
        )
    }

    fn resize_grip_rect(w: &DesktopWidgetInstance) -> (f32, f32, f32, f32) {
        (
            w.x + w.w - RESIZE_GRIP_SIZE - 4.0,
            w.y + w.h - RESIZE_GRIP_SIZE - 4.0,
            RESIZE_GRIP_SIZE,
            RESIZE_GRIP_SIZE,
        )
    }

    fn media_button_rects(
        w: &DesktopWidgetInstance,
    ) -> (
        Option<(f32, f32, f32, f32)>,
        (f32, f32, f32, f32),
        Option<(f32, f32, f32, f32)>,
    ) {
        if w.w < 220.0 && w.h < 220.0 {
            let play = (w.x + w.w * 0.5 - 20.0, w.y + w.h - 54.0, 40.0, 40.0);
            (None, play, None)
        } else if w.h < 220.0 {
            let cy = w.y + w.h * 0.5;
            let next = (w.x + w.w - 44.0, cy - 16.0, 32.0, 32.0);
            let play = (w.x + w.w - 86.0, cy - 19.0, 38.0, 38.0);
            let prev = (w.x + w.w - 122.0, cy - 16.0, 32.0, 32.0);
            (Some(prev), play, Some(next))
        } else {
            let cx = w.x + w.w * 0.5;
            let by = w.y + w.h - 58.0;
            let prev = (cx - 72.0, by + 4.0, 34.0, 34.0);
            let play = (cx - 21.0, by, 42.0, 42.0);
            let next = (cx + 38.0, by + 4.0, 34.0, 34.0);
            (Some(prev), play, Some(next))
        }
    }

    fn picker_close_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, pw, _) = self.picker_rect();
        (px + pw - 40.0, py + 16.0, 24.0, 24.0)
    }

    fn picker_row_rect(&self, visible_slot: usize) -> (f32, f32, f32, f32) {
        let (px, py, pw, _) = self.picker_rect();
        (px + 18.0, py + 110.0 + visible_slot as f32 * 60.0, pw - 44.0, 52.0)
    }

    fn picker_edit_toggle_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, _, ph) = self.picker_rect();
        (px + 18.0, py + ph - 52.0, 174.0, 34.0)
    }

    fn picker_reset_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, pw, ph) = self.picker_rect();
        (px + pw - 150.0, py + ph - 52.0, 132.0, 34.0)
    }

    /// Computes the exact uncovered sub-rectangles of widget `w` after subtracting all desktop
    /// window occluders lying above `WorkerW`/`Progman`.
    /// When edit mode, picker, or dragging is active, the entire widget rectangle is visible.
    pub fn visible_subrects(&self, w: &DesktopWidgetInstance) -> Vec<(f32, f32, f32, f32)> {
        let base = (w.x, w.y, w.w, w.h);
        if self.picker_open || self.edit_mode || self.is_dragging() || self.occluders.is_empty() {
            return vec![base];
        }
        let mut pieces = vec![base];
        let mut next = Vec::new();
        for &occ in &self.occluders {
            next.clear();
            for piece in &pieces {
                subtract_rect(*piece, occ, &mut next);
            }
            std::mem::swap(&mut pieces, &mut next);
            if pieces.is_empty() || pieces.len() > 64 {
                break;
            }
        }
        pieces
            .into_iter()
            .filter(|&(_, _, rw, rh)| rw > 2.0 && rh > 2.0)
            .collect()
    }

    /// Returns `true` when `(x, y)` is covered by an active desktop window above the desktop.
    pub fn is_point_occluded(&self, x: f32, y: f32) -> bool {
        if self.picker_open || self.edit_mode || self.is_dragging() {
            return false;
        }
        self.occluders
            .iter()
            .any(|&(ox, oy, ow, oh)| ow > 0.0 && oh > 0.0 && pt_in(x, y, (ox, oy, ow, oh)))
    }

    /// Returns `true` when at least part of widget `w` is uncovered and should render.
    /// Partially overlapped widgets remain visible on their uncovered region via D2D geometric masking.
    pub fn is_widget_visible(&self, w: &DesktopWidgetInstance) -> bool {
        !self.visible_subrects(w).is_empty()
    }

    fn widget_visibility_signature(&self) -> Vec<Vec<(i32, i32, i32, i32)>> {
        self.widgets
            .iter()
            .map(|w| {
                self.visible_subrects(w)
                    .into_iter()
                    .map(|(x, y, rw, rh)| (x.round() as i32, y.round() as i32, rw.round() as i32, rh.round() as i32))
                    .collect()
            })
            .collect()
    }

    /// Updates desktop window occluder rectangles `(x, y, w, h)` lying above `WorkerW`/`Progman`.
    /// Returns `true` ONLY when at least one widget's visible/masked region or hover state actually changed.
    pub fn set_occluders(&mut self, rects: &[(f32, f32, f32, f32)]) -> bool {
        let before_vis: Vec<bool> = self.widgets.iter().map(|w| self.is_widget_visible(w)).collect();
        let before_sig = self.widget_visibility_signature();
        self.occluders.clear();
        self.occluders.extend_from_slice(rects);
        let after_vis: Vec<bool> = self.widgets.iter().map(|w| self.is_widget_visible(w)).collect();
        let after_sig = self.widget_visibility_signature();

        let mut hover_cleared = false;
        if let Some(hid) = self.hovered_widget_id() {
            let still_visible = self
                .widgets
                .iter()
                .find(|w| w.id == hid)
                .is_some_and(|w| self.is_widget_visible(w));
            if !still_visible {
                self.hover = HoverControl::None;
                hover_cleared = true;
            }
        }

        let changed = before_sig != after_sig || hover_cleared;
        if changed {
            let ram_became_visible = self
                .widgets
                .iter()
                .enumerate()
                .any(|(i, w)| w.kind == WidgetKind::SystemRam && !before_vis[i] && after_vis[i]);
            if ram_became_visible {
                self.ram = query_ram_snapshot();
                self.last_ram_poll = Instant::now();
            }
            self.dirty_flag = true;
        }
        changed
    }

    /// Returns `true` when `(x, y)` lies over any visible uncovered interactive widget, edit bar, active drag, or picker modal.
    pub fn point_over_widgets(&self, x: f32, y: f32) -> bool {
        if self.is_dragging() {
            return true;
        }
        if self.picker_open {
            return pt_in(x, y, self.picker_rect());
        }
        if !self.enabled {
            return false;
        }
        if self.edit_mode && pt_in(x, y, self.edit_bar_rect()) {
            return true;
        }
        if self.is_point_occluded(x, y) {
            return false;
        }
        self.widgets
            .iter()
            .any(|w| self.is_widget_visible(w) && pt_in(x, y, (w.x, w.y, w.w, w.h)))
    }

    /// Handles left mouse press. Returns `true` if widgets or picker consumed the click.
    pub fn on_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if self.picker_open {
            if pt_in(x, y, self.picker_close_rect()) {
                self.close_picker();
                return true;
            }
            for cat in 0..PICKER_CATEGORIES.len() {
                if pt_in(x, y, self.picker_category_rect(cat)) {
                    self.picker_category = cat;
                    self.picker_scroll = 0;
                    self.dirty_flag = true;
                    return true;
                }
            }
            let filtered = self.picker_filtered_kinds();
            let max_off = filtered.len().saturating_sub(PICKER_VISIBLE_ROWS);
            let scroll = self.picker_scroll.min(max_off);
            for (slot, kind) in filtered
                .iter()
                .copied()
                .skip(scroll)
                .take(PICKER_VISIBLE_ROWS)
                .enumerate()
            {
                if pt_in(x, y, self.picker_row_rect(slot)) {
                    self.enabled = true;
                    self.add_widget(kind);
                    self.edit_mode = true;
                    self.edit_anim.set_target(1.0);
                    self.close_picker();
                    return true;
                }
            }
            if pt_in(x, y, self.picker_edit_toggle_rect()) {
                self.toggle_edit_mode();
                return true;
            }
            if pt_in(x, y, self.picker_reset_rect()) {
                self.enabled = true;
                self.reset_default_layout();
                return true;
            }
            if pt_in(x, y, self.picker_rect()) {
                return true;
            }
            self.close_picker();
            return true;
        }

        if !self.enabled {
            return false;
        }

        if self.edit_mode {
            if pt_in(x, y, self.edit_bar_add_rect()) {
                self.open_picker();
                return true;
            }
            if pt_in(x, y, self.edit_bar_done_rect()) {
                self.toggle_edit_mode();
                return true;
            }
            if pt_in(x, y, self.edit_bar_rect()) {
                return true;
            }
        }

        if self.is_point_occluded(x, y) {
            return false;
        }

        // Hit-test topmost visible widget first.
        let hit_id = self
            .widgets
            .iter()
            .rev()
            .find(|w| self.is_widget_visible(w) && pt_in(x, y, (w.x, w.y, w.w, w.h)))
            .map(|w| w.id);

        let Some(id) = hit_id else {
            return false;
        };

        let Some(w_snapshot) = self.widgets.iter().find(|w| w.id == id).cloned() else {
            return false;
        };

        if pt_in(x, y, Self::remove_badge_rect(&w_snapshot)) {
            return self.remove_widget(id);
        }

        if pt_in(x, y, Self::cycle_badge_rect(&w_snapshot)) {
            return self.cycle_widget_size(id);
        }

        if pt_in(x, y, Self::resize_grip_rect(&w_snapshot)) {
            self.bring_to_front(id);
            self.interaction = Interaction::Resizing {
                id,
                start_x: x.round() as i32,
                start_y: y.round() as i32,
                orig_w: w_snapshot.w.round() as i32,
                orig_h: w_snapshot.h.round() as i32,
            };
            self.dirty_flag = true;
            return true;
        }

        if !self.edit_mode {
            if w_snapshot.kind == WidgetKind::Media {
                let (prev_r, play_r, next_r) = Self::media_button_rects(&w_snapshot);
                if prev_r.is_some_and(|r| pt_in(x, y, r)) {
                    send_media_key(VK_MEDIA_PREV_TRACK);
                    self.dirty_flag = true;
                    return true;
                }
                if pt_in(x, y, play_r) {
                    send_media_key(VK_MEDIA_PLAY_PAUSE);
                    self.media_playing = !self.media_playing;
                    self.dirty_flag = true;
                    return true;
                }
                if next_r.is_some_and(|r| pt_in(x, y, r)) {
                    send_media_key(VK_MEDIA_NEXT_TRACK);
                    self.dirty_flag = true;
                    return true;
                }
            } else if self
                .extra
                .handle_click(&w_snapshot, x, y, &self.storage_path)
            {
                self.dirty_flag = true;
                return true;
            }
        }

        self.bring_to_front(id);
        self.interaction = Interaction::Dragging {
            id,
            offset_x: (x - w_snapshot.x).round() as i32,
            offset_y: (y - w_snapshot.y).round() as i32,
        };
        self.dirty_flag = true;
        true
    }

    /// Handles pointer movement (live drag, live corner resize, or hover highlights).
    /// Returns `true` iff visual state changed.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        match self.interaction {
            Interaction::Dragging {
                id,
                offset_x,
                offset_y,
            } => {
                let sw = self.screen_w;
                let sh = self.screen_h;
                if let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) {
                    let old_x = w.x;
                    let old_y = w.y;
                    w.x = x - offset_x as f32;
                    w.y = y - offset_y as f32;
                    clamp_widget_bounds(w, sw, sh);
                    if (w.x - old_x).abs() > 0.1 || (w.y - old_y).abs() > 0.1 {
                        self.dirty_flag = true;
                        return true;
                    }
                }
                return false;
            }
            Interaction::Resizing {
                id,
                start_x,
                start_y,
                orig_w,
                orig_h,
            } => {
                let sw = (self.screen_w as f32).max(640.0);
                let sh = (self.screen_h as f32).max(480.0);
                if let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) {
                    let old_w = w.w;
                    let old_h = w.h;
                    let dx = x - start_x as f32;
                    let dy = y - start_y as f32;
                    let max_w = (sw - w.x - MARGIN_RIGHT).clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE);
                    let max_h = (sh - w.y - MARGIN_BOTTOM).clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE);
                    w.w = (orig_w as f32 + dx).clamp(WIDGET_MIN_SIZE, max_w);
                    w.h = (orig_h as f32 + dy).clamp(WIDGET_MIN_SIZE, max_h);
                    w.size_preset = WidgetSize::nearest(w.w, w.h);
                    if (w.w - old_w).abs() > 0.1 || (w.h - old_h).abs() > 0.1 {
                        self.dirty_flag = true;
                        return true;
                    }
                }
                return false;
            }
            Interaction::None => {}
        }

        let next_hover = self.compute_hover(x, y);
        if next_hover != self.hover {
            self.hover = next_hover;
            self.dirty_flag = true;
            true
        } else {
            false
        }
    }

    fn compute_hover(&self, x: f32, y: f32) -> HoverControl {
        if self.picker_open {
            if pt_in(x, y, self.picker_close_rect()) {
                return HoverControl::PickerClose;
            }
            for cat in 0..PICKER_CATEGORIES.len() {
                if pt_in(x, y, self.picker_category_rect(cat)) {
                    return HoverControl::PickerCategory(cat);
                }
            }
            let vis_count = self.picker_filtered_kinds().len().min(PICKER_VISIBLE_ROWS);
            for slot in 0..vis_count {
                if pt_in(x, y, self.picker_row_rect(slot)) {
                    return HoverControl::PickerRow(slot);
                }
            }
            if pt_in(x, y, self.picker_edit_toggle_rect()) {
                return HoverControl::PickerEditToggle;
            }
            if pt_in(x, y, self.picker_reset_rect()) {
                return HoverControl::PickerReset;
            }
            return HoverControl::None;
        }

        if !self.enabled {
            return HoverControl::None;
        }

        if self.edit_mode {
            if pt_in(x, y, self.edit_bar_add_rect()) {
                return HoverControl::EditBarAdd;
            }
            if pt_in(x, y, self.edit_bar_done_rect()) {
                return HoverControl::EditBarDone;
            }
        }

        if self.is_point_occluded(x, y) {
            return HoverControl::None;
        }

        for w in self.widgets.iter().rev() {
            if !self.is_widget_visible(w) || !pt_in(x, y, (w.x, w.y, w.w, w.h)) {
                continue;
            }
            if pt_in(x, y, Self::remove_badge_rect(w)) {
                return HoverControl::Remove(w.id);
            }
            if pt_in(x, y, Self::cycle_badge_rect(w)) {
                return HoverControl::CycleSize(w.id);
            }
            if pt_in(x, y, Self::resize_grip_rect(w)) {
                return HoverControl::ResizeGrip(w.id);
            }
            if !self.edit_mode && w.kind == WidgetKind::Media {
                let (prev_r, play_r, next_r) = Self::media_button_rects(w);
                if prev_r.is_some_and(|r| pt_in(x, y, r)) {
                    return HoverControl::MediaPrev(w.id);
                }
                if pt_in(x, y, play_r) {
                    return HoverControl::MediaPlayPause(w.id);
                }
                if next_r.is_some_and(|r| pt_in(x, y, r)) {
                    return HoverControl::MediaNext(w.id);
                }
            }
            return HoverControl::Body(w.id);
        }

        HoverControl::None
    }

    /// Ends active drag/resize, snaps moved widgets to the `16px` grid, and persists atomically.
    pub fn on_mouse_up(&mut self) -> bool {
        let prev = self.interaction;
        self.interaction = Interaction::None;
        let sw = self.screen_w;
        let sh = self.screen_h;
        match prev {
            Interaction::Dragging { id, .. } => {
                if let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) {
                    w.x = snap_to_grid(w.x);
                    w.y = snap_to_grid(w.y);
                    clamp_widget_bounds(w, sw, sh);
                }
                let _ = self.save();
                self.dirty_flag = true;
                true
            }
            Interaction::Resizing { id, .. } => {
                if let Some(w) = self.widgets.iter_mut().find(|w| w.id == id) {
                    w.w = w.w.clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE).round();
                    w.h = w.h.clamp(WIDGET_MIN_SIZE, WIDGET_MAX_SIZE).round();
                    w.size_preset = WidgetSize::nearest(w.w, w.h);
                    clamp_widget_bounds(w, sw, sh);
                }
                let _ = self.save();
                self.dirty_flag = true;
                true
            }
            Interaction::None => false,
        }
    }

    /// Advances smooth springs and lazily polls `GlobalMemoryStatusEx` every 2s only when needed.
    pub fn step(&mut self, dt: f32) {
        self.picker_anim.step(dt, 320.0, 28.0);
        self.edit_anim.step(dt, 280.0, 26.0);

        if !self.enabled {
            return;
        }

        if dt.is_finite() && dt > 0.0 && self.media_playing {
            self.eq_phase = (self.eq_phase + dt * 3.2) % std::f32::consts::TAU;
        }

        let now = Instant::now();
        if self
            .widgets
            .iter()
            .any(|w| w.kind == WidgetKind::SystemRam && self.is_widget_visible(w))
            && now.duration_since(self.last_ram_poll) >= RAM_POLL_INTERVAL
        {
            self.ram = query_ram_snapshot();
            self.last_ram_poll = now;
            self.dirty_flag = true;
        }

        if self
            .widgets
            .iter()
            .any(|w| w.kind == WidgetKind::QuickNote && self.is_widget_visible(w))
            && now.duration_since(self.last_note_poll) >= NOTE_POLL_INTERVAL
        {
            let next_note = read_quick_note_preview(&self.storage_path);
            if next_note != self.note_preview {
                self.note_preview = next_note;
                self.dirty_flag = true;
            }
            self.last_note_poll = now;
        }

        let occ_ref = &self.occluders;
        let reveal_all = self.picker_open || self.edit_mode || self.is_dragging();
        if self.extra.step(dt, &self.widgets, |w| {
            if reveal_all || occ_ref.is_empty() {
                return true;
            }
            let mut pieces = vec![(w.x, w.y, w.w, w.h)];
            let mut next = Vec::new();
            for &occ in occ_ref {
                next.clear();
                for p in &pieces {
                    subtract_rect(*p, occ, &mut next);
                }
                std::mem::swap(&mut pieces, &mut next);
                if pieces.is_empty() {
                    return false;
                }
            }
            pieces.iter().any(|&(_, _, rw, rh)| rw > 2.0 && rh > 2.0)
        }) {
            self.dirty_flag = true;
        }
    }

    fn hovered_widget_id(&self) -> Option<u32> {
        match self.hover {
            HoverControl::Body(id)
            | HoverControl::Remove(id)
            | HoverControl::CycleSize(id)
            | HoverControl::ResizeGrip(id)
            | HoverControl::MediaPrev(id)
            | HoverControl::MediaPlayPause(id)
            | HoverControl::MediaNext(id) => Some(id),
            _ => None,
        }
    }

    fn active_widget_id(&self) -> Option<u32> {
        match self.interaction {
            Interaction::Dragging { id, .. } | Interaction::Resizing { id, .. } => Some(id),
            Interaction::None => None,
        }
    }

    /// Clears any active hover chrome on desktop widgets (returns `true` if hover state changed).
    pub fn clear_hover(&mut self) -> bool {
        if self.hover != HoverControl::None {
            self.hover = HoverControl::None;
            self.dirty_flag = true;
            true
        } else {
            false
        }
    }

    /// Renders all enabled desktop widgets, edit-mode HUD, and the floating `TAMBAH WIDGET` picker.
    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        time_hm: &str,
        date_line: &str,
    ) {
        self.render_widgets_only(dc, fonts, svgs, time_hm, date_line);
        self.render_overlays_only(dc, fonts, svgs);
    }

    /// Renders only the desktop widget cards (intended for the native desktop-layer `widget_surface`
    /// in normal mode, or the topmost `surface` while editing/dragging).
    pub fn render_widgets_only(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        time_hm: &str,
        date_line: &str,
    ) {
        if !self.enabled {
            return;
        }
        for w in &self.widgets {
            let subrects = self.visible_subrects(w);
            if subrects.is_empty() {
                continue;
            }
            let fully_unoccluded = subrects.len() == 1
                && (subrects[0].0 - w.x).abs() < 0.5
                && (subrects[0].1 - w.y).abs() < 0.5
                && (subrects[0].2 - w.w).abs() < 0.5
                && (subrects[0].3 - w.h).abs() < 0.5;
            if fully_unoccluded {
                self.render_widget(dc, fonts, svgs, w, time_hm, date_line);
            } else {
                self.render_widget_masked(dc, fonts, svgs, w, &subrects, time_hm, date_line);
            }
        }
    }

    /// Renders only the floating Edit Bar and `TAMBAH WIDGET` Picker modal (always on topmost surface).
    pub fn render_overlays_only(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
    ) {
        if self.enabled && self.edit_anim.value > 0.02 {
            self.render_edit_bar(dc, fonts, self.edit_anim.value.clamp(0.0, 1.0));
        }
        if self.picker_anim.value > 0.02 {
            self.render_picker(dc, fonts, svgs, self.picker_anim.value.clamp(0.0, 1.0));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_widget_masked(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        subrects: &[(f32, f32, f32, f32)],
        time_hm: &str,
        date_line: &str,
    ) {
        unsafe {
            let Ok(factory) = dc.GetFactory() else {
                return;
            };
            let mut geoms: Vec<Option<ID2D1Geometry>> = Vec::with_capacity(subrects.len());
            for &(rx, ry, rw, rh) in subrects {
                let r = D2D_RECT_F {
                    left: rx,
                    top: ry,
                    right: rx + rw,
                    bottom: ry + rh,
                };
                if let Ok(rg) = factory.CreateRectangleGeometry(&r) {
                    geoms.push(Some(rg.into()));
                }
            }
            if geoms.is_empty() {
                return;
            }
            let Ok(group) = factory.CreateGeometryGroup(D2D1_FILL_MODE_WINDING, &geoms) else {
                return;
            };
            let mask_geom: ID2D1Geometry = group.into();
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: w.x - 4.0,
                    top: w.y - 4.0,
                    right: w.x + w.w + 4.0,
                    bottom: w.y + w.h + 4.0,
                },
                geometricMask: ManuallyDrop::new(Some(mask_geom)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.PushLayer(&params, None);
            self.render_widget(dc, fonts, svgs, w, time_hm, date_line);
            dc.PopLayer();
            let mut p = params;
            ManuallyDrop::drop(&mut p.geometricMask);
            ManuallyDrop::drop(&mut p.opacityBrush);
        }
    }

    fn render_widget(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        time_hm: &str,
        date_line: &str,
    ) {
        let is_hovered = self.hovered_widget_id() == Some(w.id);
        let is_active = self.active_widget_id() == Some(w.id);
        let is_resizing = matches!(self.interaction, Interaction::Resizing { id, .. } if id == w.id);
        let show_chrome = self.edit_mode || is_hovered || is_active;

        let radius = if w.w <= 176.0 && w.h <= 176.0 {
            34.0
        } else {
            28.0
        };

        unsafe {
            let bg_alpha = if is_active { 0.94 } else { 0.86 };
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, bg_alpha), None) else { return };
            let Ok(inner_card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, 0.92), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(
                &hex_color(
                    if is_active || self.edit_mode {
                        COLOR_NOTHING_RED
                    } else {
                        0xFFFFFF
                    },
                    if is_active {
                        0.85
                    } else if self.edit_mode {
                        0.55
                    } else if is_hovered {
                        0.34
                    } else {
                        0.18
                    },
                ),
                None,
            ) else {
                return;
            };
            let Ok(dot_subtle) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.06), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.96), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, 0.92), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, 1.0), None) else { return };

            let card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x,
                    top: w.y,
                    right: w.x + w.w,
                    bottom: w.y + w.h,
                },
                radiusX: radius,
                radiusY: radius,
            };
            dc.FillRoundedRectangle(&card, &bg);

            // Subtle Nothing dot-matrix corner texture (3×3 micro dots at top-left interior).
            for row in 0..3 {
                for col in 0..3 {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: w.x + 18.0 + col as f32 * 6.0,
                                y: w.y + w.h - 24.0 + row as f32 * 6.0,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        },
                        &dot_subtle,
                    );
                }
            }

            dc.DrawRoundedRectangle(&card, &border, if is_active { 1.6 } else { 1.1 }, None);

            match w.kind {
                WidgetKind::Clock => {
                    self.render_clock_body(dc, fonts, svgs, w, time_hm, date_line, &white, &muted, &red, &inner_card);
                }
                WidgetKind::SystemRam => {
                    self.render_ram_body(dc, fonts, svgs, w, &white, &muted, &red, &inner_card);
                }
                WidgetKind::Weather => {
                    self.render_weather_body(dc, fonts, svgs, w, date_line, &white, &muted, &red, &inner_card);
                }
                WidgetKind::QuickNote => {
                    self.render_note_body(dc, fonts, svgs, w, &white, &muted, &red, &inner_card);
                }
                WidgetKind::Media => {
                    self.render_media_body(dc, fonts, svgs, w, &white, &muted, &red, &inner_card);
                }
                _ => {
                    self.extra
                        .render_body(dc, fonts, svgs, w, &white, &muted, &red, &inner_card);
                }
            }

            if show_chrome {
                self.render_widget_chrome(dc, fonts, w, is_resizing, &white, &muted, &red);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_clock_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        time_hm: &str,
        date_line: &str,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        inner_card: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let st = GetLocalTime();
        let compact_square = w.w < 230.0 && w.h < 230.0;
        let tall = w.h >= 230.0;

        if compact_square {
            // 12-dot Nothing watchface perimeter ring
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.5;
            let ring_r = w.w.min(w.h) * 0.42;
            let active_tick = (st.wSecond as usize / 5) % 12;
            if let Ok(dim_dot) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.16), None) {
                for i in 0..12 {
                    let ang = (i as f32 / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let px = cx + ang.cos() * ring_r;
                    let py = cy + ang.sin() * ring_r;
                    let is_now = i == active_tick;
                    let r = if is_now { 2.6 } else if i % 3 == 0 { 1.8 } else { 1.2 };
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: px, y: py },
                            radiusX: r,
                            radiusY: r,
                        },
                        if is_now { red } else { &dim_dot },
                    );
                }
            }

            svgs.draw_icon(dc, "clock", cx - 8.0, w.y + 24.0, 16.0, "#9CA3AF");
            if let Ok(fmt) = fonts.format(FONT_NDOT, 34.0, true, true) {
                let tu: Vec<u16> = time_hm.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &fmt,
                    &D2D_RECT_F {
                        left: w.x + 12.0,
                        top: cy - 22.0,
                        right: w.x + w.w - 12.0,
                        bottom: cy + 18.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            let short_date = date_line.split(')').next().map(|s| format!("{s})")).unwrap_or_else(|| date_line.to_string());
            if let Ok(dfmt) = fonts.format(FONT_MONO, 9.0, true, true) {
                let du: Vec<u16> = short_date.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &du,
                    &dfmt,
                    &D2D_RECT_F {
                        left: w.x + 14.0,
                        top: cy + 20.0,
                        right: w.x + w.w - 14.0,
                        bottom: w.y + w.h - 20.0,
                    },
                    red,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else if !tall {
            // Wide 2×1 pill layout
            svgs.draw_icon(dc, "clock", w.x + 18.0, w.y + 18.0, 18.0, "#FFFFFF");
            if let Ok(hfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let lbl: Vec<u16> = "NOTHING CLOCK".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &lbl,
                    &hfmt,
                    &D2D_RECT_F {
                        left: w.x + 42.0,
                        top: w.y + 20.0,
                        right: w.x + w.w - 64.0,
                        bottom: w.y + 36.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if let Ok(tfmt) = fonts.format(FONT_NDOT, 46.0, true, false) {
                let _ = tfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let tu: Vec<u16> = time_hm.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tfmt,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + 42.0,
                        right: w.x + w.w * 0.62,
                        bottom: w.y + 106.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Right telemetry sub-card
            let sub = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + w.w * 0.60,
                    top: w.y + 44.0,
                    right: w.x + w.w - 16.0,
                    bottom: w.y + w.h - 20.0,
                },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&sub, inner_card);

            if let Ok(dfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let sec = format!(":{:02} DETIK", st.wSecond);
                let su: Vec<u16> = sec.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &su,
                    &dfmt,
                    &D2D_RECT_F {
                        left: sub.rect.left + 6.0,
                        top: sub.rect.top + 10.0,
                        right: sub.rect.right - 6.0,
                        bottom: sub.rect.top + 32.0,
                    },
                    red,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 10-dot seconds progress strip inside sub-card
            let lit = ((st.wSecond as usize) * 10 / 60).min(9);
            if let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.18), None) {
                let bar_w = (sub.rect.right - sub.rect.left - 20.0).max(40.0);
                let step_x = bar_w / 9.0;
                for i in 0..10 {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: sub.rect.left + 10.0 + i as f32 * step_x,
                                y: sub.rect.bottom - 20.0,
                            },
                            radiusX: if i == lit { 2.5 } else { 1.8 },
                            radiusY: if i == lit { 2.5 } else { 1.8 },
                        },
                        if i <= lit { red } else { &dim },
                    );
                }
            }

            if let Ok(dfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let du: Vec<u16> = date_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &du,
                    &dfmt,
                    &D2D_RECT_F {
                        left: w.x + 20.0,
                        top: w.y + w.h - 36.0,
                        right: w.x + w.w * 0.58,
                        bottom: w.y + w.h - 14.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else {
            // Large 2×2 Analog + Digital hybrid
            svgs.draw_icon(dc, "clock", w.x + 20.0, w.y + 20.0, 18.0, "#FFFFFF");
            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let lbl: Vec<u16> = "NOTHING CHRONO".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &lbl,
                    &hfmt,
                    &D2D_RECT_F {
                        left: w.x + 44.0,
                        top: w.y + 22.0,
                        right: w.x + w.w - 64.0,
                        bottom: w.y + 40.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let cx = w.x + w.w * 0.5;
            let dial_cy = w.y + w.h * 0.43;
            let dial_r = (w.w.min(w.h) * 0.25).clamp(44.0, 74.0);
            if let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20), None) {
                for i in 0..12 {
                    let ang = (i as f32 / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let r = if i % 3 == 0 { 2.6 } else { 1.5 };
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: cx + ang.cos() * dial_r,
                                y: dial_cy + ang.sin() * dial_r,
                            },
                            radiusX: r,
                            radiusY: r,
                        },
                        if i == 0 { red } else { &dim },
                    );
                }
            }

            let h_ang = (((st.wHour % 12) as f32 + st.wMinute as f32 / 60.0) / 12.0)
                * std::f32::consts::TAU
                - std::f32::consts::FRAC_PI_2;
            let m_ang = (st.wMinute as f32 / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let s_ang = (st.wSecond as f32 / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;

            let center = D2D_POINT_2F { x: cx, y: dial_cy };
            dc.DrawLine(
                center,
                D2D_POINT_2F {
                    x: cx + h_ang.cos() * (dial_r * 0.52),
                    y: dial_cy + h_ang.sin() * (dial_r * 0.52),
                },
                white,
                3.0,
                None,
            );
            dc.DrawLine(
                center,
                D2D_POINT_2F {
                    x: cx + m_ang.cos() * (dial_r * 0.76),
                    y: dial_cy + m_ang.sin() * (dial_r * 0.76),
                },
                white,
                2.0,
                None,
            );
            dc.DrawLine(
                center,
                D2D_POINT_2F {
                    x: cx + s_ang.cos() * (dial_r * 0.84),
                    y: dial_cy + s_ang.sin() * (dial_r * 0.84),
                },
                red,
                1.2,
                None,
            );
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                red,
            );

            if let Ok(tfmt) = fonts.format(FONT_NDOT, 38.0, true, true) {
                let tu: Vec<u16> = time_hm.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tfmt,
                    &D2D_RECT_F {
                        left: w.x + 16.0,
                        top: w.y + w.h - 92.0,
                        right: w.x + w.w - 16.0,
                        bottom: w.y + w.h - 46.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(dfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let du: Vec<u16> = date_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &du,
                    &dfmt,
                    &D2D_RECT_F {
                        left: w.x + 16.0,
                        top: w.y + w.h - 42.0,
                        right: w.x + w.w - 16.0,
                        bottom: w.y + w.h - 18.0,
                    },
                    red,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_ram_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        inner_card: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let compact_square = w.w < 230.0 && w.h < 230.0;
        let tall = w.h >= 230.0;
        let load = self.ram.load_pct.min(100);
        let high_load = load >= 75;
        let accent = if high_load { red } else { white };

        if compact_square {
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.52;
            let ring_r = w.w.min(w.h) * 0.39;
            let total_dots = 16usize;
            let lit_dots = ((load as usize * total_dots) + 50) / 100;
            if let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.14), None) {
                for i in 0..total_dots {
                    let ang = (i as f32 / total_dots as f32) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let br = if i < lit_dots {
                        if i >= 12 { red } else { white }
                    } else {
                        &dim
                    };
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: cx + ang.cos() * ring_r,
                                y: cy + ang.sin() * ring_r,
                            },
                            radiusX: if i < lit_dots { 2.5 } else { 1.6 },
                            radiusY: if i < lit_dots { 2.5 } else { 1.6 },
                        },
                        br,
                    );
                }
            }
            svgs.draw_icon(dc, "monitor", w.x + 16.0, w.y + 16.0, 16.0, "#9CA3AF");
            if let Ok(pfmt) = fonts.format(FONT_NDOT, 30.0, true, true) {
                let ps: Vec<u16> = format!("{load}%").encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ps,
                    &pfmt,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: cy - 22.0,
                        right: w.x + w.w - 18.0,
                        bottom: cy + 14.0,
                    },
                    accent,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.0, true, true) {
                let s: Vec<u16> = format!("RAM {:.1}G", self.ram.used_gb).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &mfmt,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: cy + 14.0,
                        right: w.x + w.w - 18.0,
                        bottom: cy + 32.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else if !tall {
            // Wide 2×1 RAM Telemetry card
            svgs.draw_icon(dc, "monitor", w.x + 18.0, w.y + 18.0, 18.0, "#FFFFFF");
            if let Ok(hfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let h: Vec<u16> = "SISTEM RAM · LIVE".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &hfmt,
                    &D2D_RECT_F {
                        left: w.x + 42.0,
                        top: w.y + 20.0,
                        right: w.x + w.w - 64.0,
                        bottom: w.y + 36.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(pfmt) = fonts.format(FONT_NDOT, 42.0, true, false) {
                let ps: Vec<u16> = format!("{load}%").encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ps,
                    &pfmt,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + 42.0,
                        right: w.x + 140.0,
                        bottom: w.y + 92.0,
                    },
                    accent,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(rfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = rfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let line1: Vec<u16> =
                    format!("{:.1} / {:.1} GB", self.ram.used_gb, self.ram.total_gb)
                        .encode_utf16()
                        .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &line1,
                    &rfmt,
                    &D2D_RECT_F {
                        left: w.x + 132.0,
                        top: w.y + 48.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + 68.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let line2: Vec<u16> = format!(
                    "SISA {:.1} GB · OS {:.0} MB",
                    self.ram.avail_gb, self.ram.app_ram_mb
                )
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &line2,
                    &rfmt,
                    &D2D_RECT_F {
                        left: w.x + 124.0,
                        top: w.y + 68.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + 88.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 18-segment Nothing LED bar
            let segs = 18usize;
            let lit = ((load as usize * segs) + 50) / 100;
            let bar_left = w.x + 18.0;
            let bar_w = (w.w - 36.0).max(80.0);
            let gap = 4.0;
            let seg_w = ((bar_w - gap * (segs as f32 - 1.0)) / segs as f32).max(3.0);
            let bar_y = w.y + w.h - 38.0;
            if let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.14), None) {
                for i in 0..segs {
                    let sx = bar_left + i as f32 * (seg_w + gap);
                    let br = if i < lit {
                        if i >= 14 { red } else { white }
                    } else {
                        &dim
                    };
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: sx,
                                top: bar_y,
                                right: sx + seg_w,
                                bottom: bar_y + 16.0,
                            },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        br,
                    );
                }
            }
        } else {
            // Large 2×2 Hardware Dashboard widget
            svgs.draw_icon(dc, "monitor", w.x + 20.0, w.y + 20.0, 20.0, "#FFFFFF");
            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let h: Vec<u16> = "MEMORI SISTEM".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &hfmt,
                    &D2D_RECT_F {
                        left: w.x + 48.0,
                        top: w.y + 22.0,
                        right: w.x + w.w - 64.0,
                        bottom: w.y + 40.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(pfmt) = fonts.format(FONT_NDOT, 54.0, true, false) {
                let ps: Vec<u16> = format!("{load}%").encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ps,
                    &pfmt,
                    &D2D_RECT_F {
                        left: w.x + 20.0,
                        top: w.y + 52.0,
                        right: w.x + w.w - 20.0,
                        bottom: w.y + 118.0,
                    },
                    accent,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let segs = 20usize;
            let lit = ((load as usize * segs) + 50) / 100;
            let bar_left = w.x + 20.0;
            let bar_w = (w.w - 40.0).max(80.0);
            let gap = 4.0;
            let seg_w = ((bar_w - gap * (segs as f32 - 1.0)) / segs as f32).max(3.0);
            let bar_y = w.y + 132.0;
            if let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.14), None) {
                for i in 0..segs {
                    let sx = bar_left + i as f32 * (seg_w + gap);
                    let br = if i < lit {
                        if i >= 15 { red } else { white }
                    } else {
                        &dim
                    };
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: sx,
                                top: bar_y,
                                right: sx + seg_w,
                                bottom: bar_y + 18.0,
                            },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        br,
                    );
                }
            }

            let card_w = (w.w - 50.0) * 0.5;
            let card_y = w.y + 170.0;
            for (idx, (title, val)) in [
                ("TERPAKAI", format!("{:.1} GB", self.ram.used_gb)),
                ("TERSEDIA", format!("{:.1} GB", self.ram.avail_gb)),
            ]
            .into_iter()
            .enumerate()
            {
                let cx = w.x + 20.0 + idx as f32 * (card_w + 10.0);
                let sub = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx,
                        top: card_y,
                        right: cx + card_w,
                        bottom: card_y + 76.0,
                    },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                dc.FillRoundedRectangle(&sub, inner_card);
                if let Ok(tf) = fonts.format(FONT_MONO, 9.0, true, false) {
                    let tu: Vec<u16> = title.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &tu,
                        &tf,
                        &D2D_RECT_F {
                            left: cx + 12.0,
                            top: card_y + 12.0,
                            right: cx + card_w - 10.0,
                            bottom: card_y + 28.0,
                        },
                        muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(vf) = fonts.format(FONT_NDOT, 22.0, true, false) {
                    let vu: Vec<u16> = val.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &vu,
                        &vf,
                        &D2D_RECT_F {
                            left: cx + 12.0,
                            top: card_y + 34.0,
                            right: cx + card_w - 10.0,
                            bottom: card_y + 66.0,
                        },
                        if idx == 0 { red } else { white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let foot = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + 20.0,
                    top: w.y + w.h - 54.0,
                    right: w.x + w.w - 20.0,
                    bottom: w.y + w.h - 20.0,
                },
                radiusX: 14.0,
                radiusY: 14.0,
            };
            dc.FillRoundedRectangle(&foot, inner_card);
            if let Ok(ff) = fonts.format(FONT_MONO, 9.5, true, true) {
                let fs: Vec<u16> = format!(
                    "TOTAL {:.1} GB · NOTHING OS {:.1} MB",
                    self.ram.total_gb, self.ram.app_ram_mb
                )
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &fs,
                    &ff,
                    &foot.rect,
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_weather_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        date_line: &str,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        inner_card: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let temp = extract_temp_from_date(date_line);
        let compact_square = w.w < 230.0 && w.h < 230.0;
        let tall = w.h >= 230.0;

        if compact_square {
            svgs.draw_icon(dc, "weather", w.x + 18.0, w.y + 18.0, 32.0, "#FFFFFF");
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: w.x + 56.0,
                        y: w.y + 24.0,
                    },
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                red,
            );
            if let Ok(tf) = fonts.format(FONT_NDOT, 36.0, true, false) {
                let tu: Vec<u16> = temp.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + 56.0,
                        right: w.x + w.w - 14.0,
                        bottom: w.y + 102.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(mf) = fonts.format(FONT_MONO, 9.0, true, false) {
                let s: Vec<u16> = "CERAH BERAWAN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &mf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + w.h - 42.0,
                        right: w.x + w.w - 14.0,
                        bottom: w.y + w.h - 26.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let hl: Vec<u16> = "T:29°  R:21°".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &hl,
                    &mf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + w.h - 26.0,
                        right: w.x + w.w - 14.0,
                        bottom: w.y + w.h - 10.0,
                    },
                    red,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else if !tall {
            svgs.draw_icon(dc, "weather", w.x + 20.0, w.y + 22.0, 36.0, "#FFFFFF");
            if let Ok(tf) = fonts.format(FONT_NDOT, 42.0, true, false) {
                let tu: Vec<u16> = temp.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 64.0,
                        top: w.y + 18.0,
                        right: w.x + 180.0,
                        bottom: w.y + 68.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(sf) = fonts.format(FONT_MONO, 9.5, true, false) {
                let cond: Vec<u16> = "CUACA LOKAL · CERAH BERAWAN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &cond,
                    &sf,
                    &D2D_RECT_F {
                        left: w.x + 20.0,
                        top: w.y + 68.0,
                        right: w.x + w.w - 20.0,
                        bottom: w.y + 84.0,
                    },
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            let slot_w = (w.w - 52.0) / 3.0;
            for (i, (hr, t)) in [("SIANG", "27°"), ("SORE", "25°"), ("MALAM", "22°")]
                .into_iter()
                .enumerate()
            {
                let sx = w.x + 18.0 + i as f32 * (slot_w + 8.0);
                let sub = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: sx,
                        top: w.y + w.h - 60.0,
                        right: sx + slot_w,
                        bottom: w.y + w.h - 16.0,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillRoundedRectangle(&sub, inner_card);
                if let Ok(mf) = fonts.format(FONT_MONO, 8.5, true, true) {
                    let hu: Vec<u16> = hr.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &hu,
                        &mf,
                        &D2D_RECT_F {
                            left: sx,
                            top: sub.rect.top + 5.0,
                            right: sx + slot_w,
                            bottom: sub.rect.top + 20.0,
                        },
                        muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(vf) = fonts.format(FONT_NDOT, 15.0, true, true) {
                    let tu: Vec<u16> = t.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &tu,
                        &vf,
                        &D2D_RECT_F {
                            left: sx,
                            top: sub.rect.top + 20.0,
                            right: sx + slot_w,
                            bottom: sub.rect.bottom - 3.0,
                        },
                        if i == 0 { red } else { white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        } else {
            svgs.draw_icon(dc, "weather", w.x + 22.0, w.y + 24.0, 44.0, "#FFFFFF");
            if let Ok(tf) = fonts.format(FONT_NDOT, 52.0, true, false) {
                let tu: Vec<u16> = temp.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 76.0,
                        top: w.y + 20.0,
                        right: w.x + w.w - 20.0,
                        bottom: w.y + 82.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(sf) = fonts.format(FONT_SERIF, 18.0, false, false) {
                let desc: Vec<u16> = "Cerah Berawan · Lokal".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &desc,
                    &sf,
                    &D2D_RECT_F {
                        left: w.x + 22.0,
                        top: w.y + 88.0,
                        right: w.x + w.w - 22.0,
                        bottom: w.y + 116.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            let slot_w = (w.w - 56.0) / 3.0;
            for (i, (hr, t)) in [("12:00", "27°"), ("15:00", "28°"), ("18:00", "23°")]
                .into_iter()
                .enumerate()
            {
                let sx = w.x + 20.0 + i as f32 * (slot_w + 8.0);
                let sub = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: sx,
                        top: w.y + 132.0,
                        right: sx + slot_w,
                        bottom: w.y + 216.0,
                    },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                dc.FillRoundedRectangle(&sub, inner_card);
                if let Ok(mf) = fonts.format(FONT_MONO, 9.5, true, true) {
                    let hu: Vec<u16> = hr.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &hu,
                        &mf,
                        &D2D_RECT_F {
                            left: sx,
                            top: sub.rect.top + 12.0,
                            right: sx + slot_w,
                            bottom: sub.rect.top + 32.0,
                        },
                        muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(vf) = fonts.format(FONT_NDOT, 24.0, true, true) {
                    let tu: Vec<u16> = t.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &tu,
                        &vf,
                        &D2D_RECT_F {
                            left: sx,
                            top: sub.rect.top + 38.0,
                            right: sx + slot_w,
                            bottom: sub.rect.bottom - 10.0,
                        },
                        if i == 1 { red } else { white },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            let foot = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + 20.0,
                    top: w.y + w.h - 68.0,
                    right: w.x + w.w - 20.0,
                    bottom: w.y + w.h - 22.0,
                },
                radiusX: 14.0,
                radiusY: 14.0,
            };
            dc.FillRoundedRectangle(&foot, inner_card);
            if let Ok(mf) = fonts.format(FONT_MONO, 9.5, true, true) {
                let stats: Vec<u16> = "KELEMBAPAN 64%  ·  ANGIN 9 KM/J  ·  UV 4"
                    .encode_utf16()
                    .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &stats,
                    &mf,
                    &foot.rect,
                    muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_note_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        inner_card: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        svgs.draw_icon(dc, "notes", w.x + 18.0, w.y + 18.0, 18.0, "#FFFFFF");
        if let Ok(hfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
            let lbl = if w.w < 200.0 { "CATATAN" } else { "CATATAN CEPAT · NOTES" };
            let lu: Vec<u16> = lbl.encode_utf16().collect();
            ID2D1RenderTarget::DrawText(
                dc,
                &lu,
                &hfmt,
                &D2D_RECT_F {
                    left: w.x + 42.0,
                    top: w.y + 20.0,
                    right: w.x + w.w - 64.0,
                    bottom: w.y + 38.0,
                },
                muted,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        let box_rect = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: w.x + 16.0,
                top: w.y + 44.0,
                right: w.x + w.w - 16.0,
                bottom: w.y + w.h - 18.0,
            },
            radiusX: 16.0,
            radiusY: 16.0,
        };
        dc.FillRoundedRectangle(&box_rect, inner_card);
        // Signature Nothing Red editorial bar on the left edge of the note box
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: box_rect.rect.left + 8.0,
                    top: box_rect.rect.top + 10.0,
                    right: box_rect.rect.left + 11.0,
                    bottom: box_rect.rect.bottom - 10.0,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            },
            red,
        );

        let font_size = if w.h >= 240.0 { 13.5 } else { 12.0 };
        if let Ok(bfmt) = fonts.format(FONT_SANS, font_size, false, false) {
            let _ = bfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let nu: Vec<u16> = self.note_preview.encode_utf16().collect();
            ID2D1RenderTarget::DrawText(
                dc,
                &nu,
                &bfmt,
                &D2D_RECT_F {
                    left: box_rect.rect.left + 20.0,
                    top: box_rect.rect.top + 10.0,
                    right: box_rect.rect.right - 12.0,
                    bottom: box_rect.rect.bottom - 10.0,
                },
                white,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_media_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        inner_card: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let compact_square = w.w < 220.0 && w.h < 220.0;
        let tall = w.h >= 220.0;
        let (prev_r, play_r, next_r) = Self::media_button_rects(w);
        let play_icon = if self.media_playing { "pause" } else { "play" };

        if compact_square {
            svgs.draw_icon(dc, "music", w.x + 18.0, w.y + 18.0, 22.0, "#FFFFFF");
            if let Ok(mf) = fonts.format(FONT_MONO, 9.5, true, false) {
                let st_txt = if self.media_playing { "DIPUTAR" } else { "JEDA" };
                let su: Vec<u16> = st_txt.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &su,
                    &mf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + 48.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + 66.0,
                    },
                    if self.media_playing { red } else { muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(tf) = fonts.format(FONT_SANS, 13.0, true, false) {
                let s: Vec<u16> = "Nothing Audio".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + 66.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + 88.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        } else if !tall {
            let art = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + 18.0,
                    top: w.y + 24.0,
                    right: w.x + 70.0,
                    bottom: w.y + 76.0,
                },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&art, inner_card);
            svgs.draw_icon(dc, "music", w.x + 30.0, w.y + 36.0, 28.0, "#FFFFFF");

            if let Ok(mf) = fonts.format(FONT_MONO, 9.0, true, false) {
                let s: Vec<u16> = if self.media_playing {
                    "● NOW PLAYING"
                } else {
                    "● DIJEDA"
                }
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &mf,
                    &D2D_RECT_F {
                        left: w.x + 82.0,
                        top: w.y + 28.0,
                        right: w.x + w.w - 130.0,
                        bottom: w.y + 44.0,
                    },
                    if self.media_playing { red } else { muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(tf) = fonts.format(FONT_SANS, 15.0, true, false) {
                let s: Vec<u16> = "Nothing Audio".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 82.0,
                        top: w.y + 46.0,
                        right: w.x + w.w - 130.0,
                        bottom: w.y + 70.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 12-bar LED equalizer strip along bottom
            self.render_media_eq_bars(dc, w.x + 20.0, w.y + w.h - 42.0, (w.w - 156.0).max(60.0), 22.0, 12, white, red);
        } else {
            // Large 2×2 Media Card
            let stage = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + 20.0,
                    top: w.y + 20.0,
                    right: w.x + w.w - 20.0,
                    bottom: w.y + w.h - 122.0,
                },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&stage, inner_card);
            let scx = (stage.rect.left + stage.rect.right) * 0.5;
            let scy = (stage.rect.top + stage.rect.bottom) * 0.5 - 12.0;
            svgs.draw_icon(dc, "music", scx - 24.0, scy - 24.0, 48.0, "#FFFFFF");
            self.render_media_eq_bars(
                dc,
                stage.rect.left + 24.0,
                stage.rect.bottom - 38.0,
                (stage.rect.right - stage.rect.left - 48.0).max(80.0),
                24.0,
                16,
                white,
                red,
            );

            if let Ok(mf) = fonts.format(FONT_MONO, 9.5, true, true) {
                let s: Vec<u16> = if self.media_playing {
                    "● NOTHING AUDIO · DIPUTAR"
                } else {
                    "● NOTHING AUDIO · DIJEDA"
                }
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &mf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + w.h - 108.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + w.h - 88.0,
                    },
                    if self.media_playing { red } else { muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(tf) = fonts.format(FONT_SANS, 16.0, true, true) {
                let s: Vec<u16> = "Kontrol Media Sistem".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &tf,
                    &D2D_RECT_F {
                        left: w.x + 18.0,
                        top: w.y + w.h - 88.0,
                        right: w.x + w.w - 18.0,
                        bottom: w.y + w.h - 64.0,
                    },
                    white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Draw transport buttons (Prev / Play-Pause / Next)
        let Ok(btn_hover) = dc.CreateSolidColorBrush(&hex_color(0x262632, 0.96), None) else { return };
        if let Some(pr) = prev_r {
            let hov = self.hover == HoverControl::MediaPrev(w.id);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: pr.0 + pr.2 * 0.5,
                        y: pr.1 + pr.3 * 0.5,
                    },
                    radiusX: pr.2 * 0.5,
                    radiusY: pr.3 * 0.5,
                },
                if hov { &btn_hover } else { inner_card },
            );
            svgs.draw_icon(dc, "skip_back", pr.0 + 8.0, pr.1 + 8.0, pr.2 - 16.0, "#FFFFFF");
        }
        {
            let hov = self.hover == HoverControl::MediaPlayPause(w.id);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: play_r.0 + play_r.2 * 0.5,
                        y: play_r.1 + play_r.3 * 0.5,
                    },
                    radiusX: play_r.2 * 0.5,
                    radiusY: play_r.3 * 0.5,
                },
                if hov { white } else { red },
            );
            let tint = if hov { "#09090D" } else { "#FFFFFF" };
            svgs.draw_icon(
                dc,
                play_icon,
                play_r.0 + play_r.2 * 0.26,
                play_r.1 + play_r.3 * 0.26,
                play_r.2 * 0.48,
                tint,
            );
        }
        if let Some(nr) = next_r {
            let hov = self.hover == HoverControl::MediaNext(w.id);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: nr.0 + nr.2 * 0.5,
                        y: nr.1 + nr.3 * 0.5,
                    },
                    radiusX: nr.2 * 0.5,
                    radiusY: nr.3 * 0.5,
                },
                if hov { &btn_hover } else { inner_card },
            );
            svgs.draw_icon(dc, "skip_forward", nr.0 + 8.0, nr.1 + 8.0, nr.2 - 16.0, "#FFFFFF");
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_media_eq_bars(
        &self,
        dc: &ID2D1DeviceContext5,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        bars: usize,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let gap = 4.0;
        let bw = ((width - gap * (bars as f32 - 1.0)) / bars as f32).max(2.5);
        for i in 0..bars {
            let norm = if self.media_playing {
                let s = (self.eq_phase + i as f32 * 0.65).sin() * 0.5 + 0.5;
                0.25 + 0.75 * s
            } else {
                0.22
            };
            let bh = (height * norm).max(4.0);
            let bx = x + i as f32 * (bw + gap);
            let br = if i % 4 == 2 && self.media_playing { red } else { white };
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: y + height - bh,
                        right: bx + bw,
                        bottom: y + height,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                },
                br,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn render_widget_chrome(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        is_resizing: bool,
        white: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        muted: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let Ok(badge_bg) = dc.CreateSolidColorBrush(&hex_color(0x16161E, 0.94), None) else { return };
        let Ok(badge_border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.28), None) else { return };
        let Ok(badge_hover) = dc.CreateSolidColorBrush(&hex_color(0x282834, 0.98), None) else { return };

        // `[×]` Remove badge
        let rem = Self::remove_badge_rect(w);
        let rem_hov = self.hover == HoverControl::Remove(w.id);
        let rem_ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: rem.0 + rem.2 * 0.5,
                y: rem.1 + rem.3 * 0.5,
            },
            radiusX: rem.2 * 0.5,
            radiusY: rem.3 * 0.5,
        };
        dc.FillEllipse(&rem_ell, if rem_hov { red } else { &badge_bg });
        dc.DrawEllipse(&rem_ell, if rem_hov { red } else { &badge_border }, 1.0, None);
        if let Ok(fmt) = fonts.format(FONT_MONO, 12.0, true, true) {
            let s: Vec<u16> = "×".encode_utf16().collect();
            ID2D1RenderTarget::DrawText(
                dc,
                &s,
                &fmt,
                &D2D_RECT_F {
                    left: rem.0,
                    top: rem.1 - 1.0,
                    right: rem.0 + rem.2,
                    bottom: rem.1 + rem.3,
                },
                white,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // `[⤢]` Preset-cycle badge
        let cyc = Self::cycle_badge_rect(w);
        let cyc_hov = self.hover == HoverControl::CycleSize(w.id);
        let cyc_ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: cyc.0 + cyc.2 * 0.5,
                y: cyc.1 + cyc.3 * 0.5,
            },
            radiusX: cyc.2 * 0.5,
            radiusY: cyc.3 * 0.5,
        };
        dc.FillEllipse(&cyc_ell, if cyc_hov { &badge_hover } else { &badge_bg });
        dc.DrawEllipse(&cyc_ell, if cyc_hov { white } else { &badge_border }, 1.0, None);
        if let Ok(fmt) = fonts.format(FONT_MONO, 11.0, true, true) {
            let s: Vec<u16> = "⤢".encode_utf16().collect();
            ID2D1RenderTarget::DrawText(
                dc,
                &s,
                &fmt,
                &D2D_RECT_F {
                    left: cyc.0,
                    top: cyc.1,
                    right: cyc.0 + cyc.2,
                    bottom: cyc.1 + cyc.3,
                },
                if cyc_hov { red } else { white },
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        // Bottom-right 18×18 diagonal dot-matrix resize grip
        let grip = Self::resize_grip_rect(w);
        let grip_hov = is_resizing || self.hover == HoverControl::ResizeGrip(w.id);
        let grip_br = if grip_hov { red } else { muted };
        let gx = grip.0 + grip.2 - 3.0;
        let gy = grip.1 + grip.3 - 3.0;
        for (dx, dy) in [
            (0.0, 0.0),
            (-5.0, 0.0),
            (0.0, -5.0),
            (-10.0, 0.0),
            (-5.0, -5.0),
            (0.0, -10.0),
        ] {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: gx + dx,
                        y: gy + dy,
                    },
                    radiusX: if grip_hov { 1.7 } else { 1.3 },
                    radiusY: if grip_hov { 1.7 } else { 1.3 },
                },
                grip_br,
            );
        }

        // Live dimensions tag while resizing or preset label in edit_mode
        if is_resizing || self.edit_mode {
            let tag_text = if is_resizing {
                format!("{}×{}", w.w.round() as u32, w.h.round() as u32)
            } else {
                w.size_preset.label().to_string()
            };
            let tag_w = if is_resizing { 66.0 } else { 36.0 };
            let tag = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: w.x + 10.0,
                    top: w.y + w.h - 24.0,
                    right: w.x + 10.0 + tag_w,
                    bottom: w.y + w.h - 8.0,
                },
                radiusX: 8.0,
                radiusY: 8.0,
            };
            dc.FillRoundedRectangle(&tag, &badge_bg);
            if let Ok(tf) = fonts.format(FONT_MONO, 8.5, true, true) {
                let tu: Vec<u16> = tag_text.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &tf,
                    &tag.rect,
                    if is_resizing { red } else { white },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    fn render_edit_bar(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, alpha: f32) {
        let (bx, by, bw, bh) = self.edit_bar_rect();
        let by = by - (1.0 - alpha) * 10.0;
        let add_r = self.edit_bar_add_rect();
        let done_r = self.edit_bar_done_rect();

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.94 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, 0.65 * alpha), None) else { return };
            let Ok(chip) = dc.CreateSolidColorBrush(&hex_color(0x181822, alpha), None) else { return };
            let Ok(chip_hov) = dc.CreateSolidColorBrush(&hex_color(0x252533, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };

            let pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx,
                    top: by,
                    right: bx + bw,
                    bottom: by + bh,
                },
                radiusX: 17.0,
                radiusY: 17.0,
            };
            dc.FillRoundedRectangle(&pill, &bg);
            dc.DrawRoundedRectangle(&pill, &border, 1.2, None);

            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: bx + 16.0,
                        y: by + bh * 0.5,
                    },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &red,
            );

            if let Ok(fmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let lbl: Vec<u16> = "ATUR WIDGET".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &lbl,
                    &fmt,
                    &D2D_RECT_F {
                        left: bx + 26.0,
                        top: by,
                        right: bx + bw - 154.0,
                        bottom: by + bh,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let add_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: add_r.0,
                    top: by + 5.0,
                    right: add_r.0 + add_r.2,
                    bottom: by + 29.0,
                },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(
                &add_rr,
                if self.hover == HoverControl::EditBarAdd {
                    &chip_hov
                } else {
                    &chip
                },
            );
            let done_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: done_r.0,
                    top: by + 5.0,
                    right: done_r.0 + done_r.2,
                    bottom: by + 29.0,
                },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(
                &done_rr,
                if self.hover == HoverControl::EditBarDone {
                    &red
                } else {
                    &chip
                },
            );

            if let Ok(bfmt) = fonts.format(FONT_MONO, 9.0, true, true) {
                let a: Vec<u16> = "+ TAMBAH".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &a,
                    &bfmt,
                    &add_rr.rect,
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let d: Vec<u16> = "SELESAI".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &d,
                    &bfmt,
                    &done_rr.rect,
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    fn render_picker(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        alpha: f32,
    ) {
        let (px, py, pw, ph) = self.picker_rect();
        let offset_y = (1.0 - alpha) * 14.0;
        let py = py + offset_y;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.96 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.24 * alpha), None) else { return };
            let Ok(row_bg) = dc.CreateSolidColorBrush(&hex_color(0x14141B, alpha), None) else { return };
            let Ok(row_hov) = dc.CreateSolidColorBrush(&hex_color(0x1E1E28, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px,
                    top: py,
                    right: px + pw,
                    bottom: py + ph,
                },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&card, &bg);
            dc.DrawRoundedRectangle(&card, &border, 1.2, None);

            // Header
            if let Ok(tf) = fonts.format(FONT_NDOT, 22.0, true, false) {
                let s: Vec<u16> = "TAMBAH WIDGET".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &tf,
                    &D2D_RECT_F {
                        left: px + 22.0,
                        top: py + 16.0,
                        right: px + pw - 52.0,
                        bottom: py + 44.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(sf) = fonts.format(FONT_MONO, 9.5, true, false) {
                let sub: Vec<u16> = format!(
                    "{} WIDGET AKTIF · 25 OPSI · SCROLL & RESIZE BEBAS",
                    self.widgets.len()
                )
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &sub,
                    &sf,
                    &D2D_RECT_F {
                        left: px + 22.0,
                        top: py + 44.0,
                        right: px + pw - 22.0,
                        bottom: py + 62.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 5 Category Filter Tabs
            let cat_labels = match self.lang {
                Language::Id => &PICKER_CATEGORIES,
                Language::En => &PICKER_CATEGORIES_EN,
            };
            for (ci, clbl) in cat_labels.iter().enumerate() {
                let tr = self.picker_category_rect(ci);
                let active = self.picker_category == ci;
                let hovered = self.hover == HoverControl::PickerCategory(ci);
                let trr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: tr.0,
                        top: tr.1 + offset_y,
                        right: tr.0 + tr.2,
                        bottom: tr.1 + offset_y + tr.3,
                    },
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                dc.FillRoundedRectangle(
                    &trr,
                    if active {
                        &white
                    } else if hovered {
                        &row_hov
                    } else {
                        &row_bg
                    },
                );
                if active {
                    dc.DrawRoundedRectangle(&trr, &red, 1.0, None);
                }
                if let Ok(tf) = fonts.format(FONT_MONO, 9.0, true, true) {
                    let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let u: Vec<u16> = clbl.encode_utf16().collect();
                    let brush_ref = if active {
                        dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None).ok()
                    } else {
                        None
                    };
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &u,
                        &tf,
                        &trr.rect,
                        brush_ref.as_ref().unwrap_or(&muted),
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Close `[×]` button
            let cr = self.picker_close_rect();
            let cr_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: cr.0 + cr.2 * 0.5,
                    y: cr.1 + offset_y + cr.3 * 0.5,
                },
                radiusX: cr.2 * 0.5,
                radiusY: cr.3 * 0.5,
            };
            dc.FillEllipse(
                &cr_ell,
                if self.hover == HoverControl::PickerClose {
                    &red
                } else {
                    &row_bg
                },
            );
            if let Ok(cf) = fonts.format(FONT_MONO, 13.0, true, true) {
                let s: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &s,
                    &cf,
                    &D2D_RECT_F {
                        left: cr.0,
                        top: cr.1 + offset_y - 1.0,
                        right: cr.0 + cr.2,
                        bottom: cr.1 + offset_y + cr.3,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Scrollable Filtered Widget Rows (6 visible at once)
            let filtered = self.picker_filtered_kinds();
            let max_off = filtered.len().saturating_sub(PICKER_VISIBLE_ROWS);
            let scroll = self.picker_scroll.min(max_off);

            for (slot, kind) in filtered
                .iter()
                .copied()
                .skip(scroll)
                .take(PICKER_VISIBLE_ROWS)
                .enumerate()
            {
                let r = self.picker_row_rect(slot);
                let ry = r.1 + offset_y;
                let hovered = self.hover == HoverControl::PickerRow(slot);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: r.0,
                        top: ry,
                        right: r.0 + r.2,
                        bottom: ry + r.3,
                    },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                dc.FillRoundedRectangle(&rr, if hovered { &row_hov } else { &row_bg });
                dc.DrawRoundedRectangle(&rr, if hovered { &red } else { &border }, 1.0, None);

                svgs.draw_icon_alpha(dc, kind.icon_name(), r.0 + 14.0, ry + 14.0, 24.0, "#FFFFFF", alpha);

                if let Ok(lf) = fonts.format(FONT_SANS, 13.5, true, false) {
                    let lu: Vec<u16> = kind.label_lang(self.lang).encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &lu,
                        &lf,
                        &D2D_RECT_F {
                            left: r.0 + 48.0,
                            top: ry + 8.0,
                            right: r.0 + r.2 - 76.0,
                            bottom: ry + 28.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                if let Ok(df) = fonts.format(FONT_MONO, 9.0, false, false) {
                    let du: Vec<u16> = kind.subtitle_lang(self.lang).encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &du,
                        &df,
                        &D2D_RECT_F {
                            left: r.0 + 48.0,
                            top: ry + 28.0,
                            right: r.0 + r.2 - 76.0,
                            bottom: ry + 45.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Size tag + `+` circle
                if let Ok(pf) = fonts.format(FONT_MONO, 9.0, true, true) {
                    let ps: Vec<u16> = kind.default_size().label().encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &ps,
                        &pf,
                        &D2D_RECT_F {
                            left: r.0 + r.2 - 70.0,
                            top: ry + 14.0,
                            right: r.0 + r.2 - 38.0,
                            bottom: ry + 38.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let plus_ell = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: r.0 + r.2 - 22.0,
                        y: ry + r.3 * 0.5,
                    },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillEllipse(&plus_ell, if hovered { &red } else { &bg });
                if let Ok(pf) = fonts.format(FONT_MONO, 14.0, true, true) {
                    let s: Vec<u16> = "+".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &s,
                        &pf,
                        &D2D_RECT_F {
                            left: r.0 + r.2 - 34.0,
                            top: ry + r.3 * 0.5 - 12.0,
                            right: r.0 + r.2 - 10.0,
                            bottom: ry + r.3 * 0.5 + 12.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Scrollbar track + thumb when list overflows 6 rows
            if filtered.len() > PICKER_VISIBLE_ROWS {
                let track_x = px + pw - 16.0;
                let track_top = py + 110.0;
                let track_h = PICKER_VISIBLE_ROWS as f32 * 60.0 - 8.0;
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: track_x,
                            top: track_top,
                            right: track_x + 4.0,
                            bottom: track_top + track_h,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &row_bg,
                );
                let thumb_h =
                    (track_h * (PICKER_VISIBLE_ROWS as f32 / filtered.len() as f32)).max(28.0);
                let frac = if max_off > 0 {
                    scroll as f32 / max_off as f32
                } else {
                    0.0
                };
                let thumb_y = track_top + frac * (track_h - thumb_h);
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: track_x,
                            top: thumb_y,
                            right: track_x + 4.0,
                            bottom: thumb_y + thumb_h,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &red,
                );
            }

            // Footer buttons: MODE EDIT + RESET DEFAULT
            let er = self.picker_edit_toggle_rect();
            let err = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: er.0,
                    top: er.1 + offset_y,
                    right: er.0 + er.2,
                    bottom: er.1 + offset_y + er.3,
                },
                radiusX: 14.0,
                radiusY: 14.0,
            };
            dc.FillRoundedRectangle(
                &err,
                if self.edit_mode {
                    &red
                } else if self.hover == HoverControl::PickerEditToggle {
                    &row_hov
                } else {
                    &row_bg
                },
            );
            dc.DrawRoundedRectangle(&err, &border, 1.0, None);

            let rr_r = self.picker_reset_rect();
            let reset_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rr_r.0,
                    top: rr_r.1 + offset_y,
                    right: rr_r.0 + rr_r.2,
                    bottom: rr_r.1 + offset_y + rr_r.3,
                },
                radiusX: 14.0,
                radiusY: 14.0,
            };
            dc.FillRoundedRectangle(
                &reset_rr,
                if self.hover == HoverControl::PickerReset {
                    &row_hov
                } else {
                    &row_bg
                },
            );
            dc.DrawRoundedRectangle(&reset_rr, &border, 1.0, None);

            if let Ok(ff) = fonts.format(FONT_MONO, 9.5, true, true) {
                let edit_lbl = if self.edit_mode {
                    "MODE EDIT: AKTIF"
                } else {
                    "MODE EDIT: MATI"
                };
                let eu: Vec<u16> = edit_lbl.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &eu,
                    &ff,
                    &err.rect,
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let ru: Vec<u16> = "RESET DEFAULT".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ru,
                    &ff,
                    &reset_rr.rect,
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
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_widgets_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!(
                "nothing_os_widgets_{}_{}_{}",
                tag,
                std::process::id(),
                nanos
            ))
            .join("widgets.json")
    }

    #[test]
    fn atomic_save_load_roundtrip_and_corrupt_fallback() {
        let path = temp_widgets_path("roundtrip");
        let dir = path.parent().unwrap().to_path_buf();

        // Missing file -> sensible default layout (Clock 1x1 + SystemRam 2x1).
        let defaults = load_widgets_from(&path, 1920, 1080);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0].kind, WidgetKind::Clock);
        assert_eq!(defaults[0].size_preset, WidgetSize::Small1x1);
        assert_eq!(defaults[1].kind, WidgetKind::SystemRam);
        assert_eq!(defaults[1].size_preset, WidgetSize::Wide2x1);

        // Save custom widgets atomically and reload.
        let custom = vec![
            DesktopWidgetInstance {
                id: 7,
                kind: WidgetKind::Weather,
                x: 128.0,
                y: 96.0,
                w: 220.0,
                h: 180.0,
                size_preset: WidgetSize::Small1x1,
            },
            DesktopWidgetInstance {
                id: 9,
                kind: WidgetKind::Media,
                x: 400.0,
                y: 128.0,
                w: 328.0,
                h: 328.0,
                size_preset: WidgetSize::Large2x2,
            },
        ];
        save_widgets_atomic(&path, &custom).expect("atomic save must succeed");
        assert!(
            !path.with_file_name("widgets.json.tmp").exists(),
            "tmp file must be renamed away"
        );
        let reloaded = load_widgets_from(&path, 1920, 1080);
        assert_eq!(reloaded, custom);

        // Corrupt JSON -> graceful fallback to defaults.
        fs::write(&path, "{ invalid json !!!").expect("write corrupt file");
        let fallback = load_widgets_from(&path, 1920, 1080);
        assert_eq!(fallback.len(), 2);
        assert_eq!(fallback[0].kind, WidgetKind::Clock);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drag_move_snaps_to_16px_grid_clamps_and_persists() {
        let path = temp_widgets_path("drag_snap");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path.clone());

        let target = dw.widgets[0].clone();
        let start_x = target.x + 40.0;
        let start_y = target.y + 40.0;

        assert!(dw.point_over_widgets(start_x, start_y));
        assert!(dw.on_mouse_down(start_x, start_y));
        assert!(dw.is_dragging());

        // Drag to an unaligned position; verify live update.
        assert!(dw.on_mouse_move(start_x - 307.0, start_y + 115.0));
        assert!(dw.on_mouse_up());
        assert!(!dw.is_dragging());

        // Moved widget was brought to front (last in z-order) and snapped to 16px grid.
        let moved = dw.widgets.iter().find(|w| w.id == target.id).unwrap();
        assert_eq!(moved.x % WIDGET_GRID_SNAP, 0.0);
        assert_eq!(moved.y % WIDGET_GRID_SNAP, 0.0);

        // Drag far off-screen -> clamped inside safe screen margins.
        let cx = moved.x + 30.0;
        let cy = moved.y + 30.0;
        assert!(dw.on_mouse_down(cx, cy));
        assert!(dw.on_mouse_move(-5000.0, -5000.0));
        assert!(dw.on_mouse_up());
        let clamped = dw.widgets.iter().find(|w| w.id == target.id).unwrap();
        assert!(clamped.x >= MARGIN_LEFT);
        assert!(clamped.y >= MARGIN_TOP);

        // Persisted state matches reloaded file.
        let reloaded = load_widgets_from(&path, 1920, 1080);
        let saved = reloaded.iter().find(|w| w.id == target.id).unwrap();
        assert_eq!(saved.x, clamped.x);
        assert_eq!(saved.y, clamped.y);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resize_preset_cycle_and_corner_drag_clamping() {
        let path = temp_widgets_path("resize");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path.clone());

        let id = dw.widgets[0].id;
        assert_eq!(dw.widgets[0].size_preset, WidgetSize::Small1x1);

        // Click `[⤢]` preset cycle badge -> Wide2x1 -> Large2x2 -> Small1x1.
        let cyc = DesktopWidgets::cycle_badge_rect(&dw.widgets[0]);
        assert!(dw.on_mouse_down(cyc.0 + 10.0, cyc.1 + 10.0));
        assert_eq!(dw.widgets[0].size_preset, WidgetSize::Wide2x1);
        assert_eq!((dw.widgets[0].w, dw.widgets[0].h), (328.0, 156.0));

        let cyc2 = DesktopWidgets::cycle_badge_rect(&dw.widgets[0]);
        assert!(dw.on_mouse_down(cyc2.0 + 10.0, cyc2.1 + 10.0));
        assert_eq!(dw.widgets[0].size_preset, WidgetSize::Large2x2);
        assert_eq!((dw.widgets[0].w, dw.widgets[0].h), (328.0, 328.0));

        let cyc3 = DesktopWidgets::cycle_badge_rect(&dw.widgets[0]);
        assert!(dw.on_mouse_down(cyc3.0 + 10.0, cyc3.1 + 10.0));
        assert_eq!(dw.widgets[0].size_preset, WidgetSize::Small1x1);
        assert_eq!((dw.widgets[0].w, dw.widgets[0].h), (156.0, 156.0));

        // Move widget left so corner resize has full room up to 440px.
        dw.widgets[0].x = 200.0;
        dw.widgets[0].y = 120.0;
        let grip = DesktopWidgets::resize_grip_rect(&dw.widgets[0]);
        let gx = grip.0 + 8.0;
        let gy = grip.1 + 8.0;

        assert!(dw.on_mouse_down(gx, gy));
        assert!(dw.is_dragging());

        // Shrink way below minimum -> clamped to 136×136.
        assert!(dw.on_mouse_move(gx - 300.0, gy - 300.0));
        let resized = dw.widgets.iter().find(|w| w.id == id).unwrap();
        assert_eq!(resized.w, WIDGET_MIN_SIZE);
        assert_eq!(resized.h, WIDGET_MIN_SIZE);

        // Expand way above maximum -> clamped to 440×440.
        assert!(dw.on_mouse_move(gx + 600.0, gy + 600.0));
        let resized_max = dw.widgets.iter().find(|w| w.id == id).unwrap();
        assert_eq!(resized_max.w, WIDGET_MAX_SIZE);
        assert_eq!(resized_max.h, WIDGET_MAX_SIZE);
        assert!(dw.on_mouse_up());

        let reloaded = load_widgets_from(&path, 1920, 1080);
        let saved = reloaded.iter().find(|w| w.id == id).unwrap();
        assert_eq!((saved.w, saved.h), (WIDGET_MAX_SIZE, WIDGET_MAX_SIZE));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picker_add_and_remove_badge_and_hit_testing() {
        let path = temp_widgets_path("add_remove");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path.clone());

        assert_eq!(dw.widgets.len(), 2);
        // Empty top-left corner is click-through.
        assert!(!dw.point_over_widgets(24.0, 80.0));

        // Open picker -> clicking Weather row adds a Weather widget, enters edit mode & closes picker.
        dw.open_picker();
        assert!(dw.picker_open);
        let weather_row = dw.picker_row_rect(2);
        assert!(dw.point_over_widgets(weather_row.0 + 20.0, weather_row.1 + 20.0));
        assert!(dw.on_mouse_down(weather_row.0 + 20.0, weather_row.1 + 20.0));
        assert!(!dw.picker_open);
        assert!(dw.edit_mode);
        assert_eq!(dw.widgets.len(), 3);
        assert_eq!(dw.widgets[2].kind, WidgetKind::Weather);

        // Open picker -> clicking outside closes picker cleanly.
        dw.open_picker();
        assert!(dw.on_mouse_down(8.0, 8.0));
        assert!(!dw.picker_open);

        // Click `[×]` remove badge on the newly added Weather widget.
        let rem = DesktopWidgets::remove_badge_rect(&dw.widgets[2]);
        assert!(dw.on_mouse_down(rem.0 + 10.0, rem.1 + 10.0));
        assert_eq!(dw.widgets.len(), 2);

        // Persisted JSON has 2 widgets.
        let reloaded = load_widgets_from(&path, 1920, 1080);
        assert_eq!(reloaded.len(), 2);

        // Disabling widgets makes them click-through.
        dw.set_enabled(false);
        let w0 = &dw.widgets[0];
        assert!(!dw.point_over_widgets(w0.x + 20.0, w0.y + 20.0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_widget_svg_icons_exist_in_assets() {
        let icons_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("icons");
        for kind in WidgetKind::ALL {
            let p = icons_dir.join(format!("{}.svg", kind.icon_name()));
            assert!(p.is_file(), "missing widget icon: {}", p.display());
        }
        for media_icon in ["play", "pause", "skip_back", "skip_forward"] {
            let p = icons_dir.join(format!("{media_icon}.svg"));
            assert!(p.is_file(), "missing media icon: {}", p.display());
        }
    }

    #[test]
    fn occluders_hide_overlapped_widgets_and_edit_mode_reveals_all() {
        let path = temp_widgets_path("occluders");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path);
        assert_eq!(dw.widgets.len(), 2);

        let clk = dw.widgets[0].clone();
        let ram = dw.widgets[1].clone();
        let clk_pt = (clk.x + 30.0, clk.y + 30.0);
        let ram_pt = (ram.x + 30.0, ram.y + 30.0);

        // Hover Clock before occlusion so we can verify hover clears on occlusion.
        assert!(dw.on_mouse_move(clk_pt.0, clk_pt.1));
        assert!(dw.is_widget_visible(&clk));
        assert!(dw.point_over_widgets(clk_pt.0, clk_pt.1));

        // Maximized window hides all widgets and makes them 100% click-through.
        let maximized = [(0.0, 0.0, 1920.0, 1080.0)];
        assert!(dw.set_occluders(&maximized));
        assert!(!dw.set_occluders(&maximized), "identical occluders must not trigger redraws");
        assert!(!dw.is_widget_visible(&clk));
        assert!(!dw.is_widget_visible(&ram));
        assert!(!dw.point_over_widgets(clk_pt.0, clk_pt.1));
        assert!(!dw.point_over_widgets(ram_pt.0, ram_pt.1));
        assert!(!dw.on_mouse_down(clk_pt.0, clk_pt.1));

        // Edit mode & picker reveal all widgets even while an app is maximized.
        dw.toggle_edit_mode();
        assert!(dw.is_widget_visible(&clk));
        assert!(dw.is_widget_visible(&ram));
        assert!(dw.point_over_widgets(clk_pt.0, clk_pt.1));
        dw.toggle_edit_mode();
        assert!(!dw.is_widget_visible(&clk));

        dw.open_picker();
        assert!(dw.is_widget_visible(&clk));
        assert!(dw.is_widget_visible(&ram));
        dw.close_picker();
        assert!(!dw.is_widget_visible(&clk));

        // Split-screen left half leaves right-side widgets visible & interactive.
        let left_half = [(0.0, 0.0, 960.0, 1080.0)];
        assert!(dw.set_occluders(&left_half));
        assert!(dw.is_widget_visible(&clk));
        assert!(dw.is_widget_visible(&ram));
        assert!(dw.point_over_widgets(clk_pt.0, clk_pt.1));

        // Partial window overlapping ONLY Clock hides Clock while keeping SystemRam interactive.
        let top_right_small = [(clk.x - 10.0, clk.y - 10.0, clk.w + 20.0, clk.h + 10.0)];
        assert!(dw.set_occluders(&top_right_small));
        assert!(!dw.is_widget_visible(&clk));
        assert!(dw.is_widget_visible(&ram));
        assert!(!dw.point_over_widgets(clk_pt.0, clk_pt.1));
        assert!(dw.point_over_widgets(ram_pt.0, ram_pt.1));

        // Win+D (0 occluders) restores all widgets cleanly.
        assert!(dw.set_occluders(&[]));
        assert!(dw.is_widget_visible(&clk));
        assert!(dw.is_widget_visible(&ram));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_occlusion_keeps_uncovered_widget_region_visible_and_interactive() {
        let path = temp_widgets_path("partial_occlude");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path);
        let ram = dw.widgets[1].clone(); // Wide 328x156

        // Cover ONLY the left half of SystemRam widget.
        let left_half_cover = [(ram.x - 20.0, ram.y - 10.0, ram.w * 0.5 + 20.0, ram.h + 20.0)];
        assert!(dw.set_occluders(&left_half_cover));

        // Widget must STILL be visible on its uncovered right half!
        assert!(dw.is_widget_visible(&ram));
        let subs = dw.visible_subrects(&ram);
        assert_eq!(subs.len(), 1);
        assert!(subs[0].0 >= ram.x + ram.w * 0.5 - 1.0);

        // Covered left half is click-through; uncovered right half remains interactive.
        let covered_pt = (ram.x + 20.0, ram.y + 40.0);
        let uncovered_pt = (ram.x + ram.w - 20.0, ram.y + 40.0);
        assert!(!dw.point_over_widgets(covered_pt.0, covered_pt.1));
        assert!(dw.point_over_widgets(uncovered_pt.0, uncovered_pt.1));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_25_widgets_can_be_added_filtered_scrolled_and_resized() {
        let path = temp_widgets_path("all25");
        let dir = path.parent().unwrap().to_path_buf();
        let mut dw = DesktopWidgets::new_with_path(1920, 1080, path);
        assert_eq!(WidgetKind::ALL.len(), 25);

        dw.open_picker();
        assert!(dw.scroll_picker(3));
        assert!(dw.scroll_picker(-3));

        // Filter category 1 (Sistem) -> 6 widgets including CpuLoad.
        let cat1 = dw.picker_category_rect(1);
        assert!(dw.on_mouse_down(cat1.0 + 10.0, cat1.1 + 10.0));
        assert_eq!(dw.picker_filtered_kinds().len(), 6);

        // Add all 20 new widgets and verify every single one cycles sizes cleanly.
        for &kind in &WidgetKind::ALL[5..] {
            let id = dw.add_widget(kind);
            let before = dw.widgets.iter().find(|w| w.id == id).unwrap().size_preset;
            assert!(dw.cycle_widget_size(id));
            let after = dw.widgets.iter().find(|w| w.id == id).unwrap().size_preset;
            assert_eq!(after, before.next());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
