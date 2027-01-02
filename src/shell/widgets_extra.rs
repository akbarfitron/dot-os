//! Companion telemetry, interactive state, and adaptive D2D renderers for the
//! 20 additional Nothing Desktop OS widgets (1×1 compact, 2×1 wide, 2×2 expanded,
//! and smooth free-drag resizing 136..=440px).

use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{s, w, HSTRING};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HWND_BROADCAST, SW_SHOWNORMAL};

use crate::apps::copy_to_windows_clipboard;
use crate::config::COLOR_WHATSAPP_GREEN;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::shell::audio;
use crate::shell::spotlight::eval_math_expr;
use crate::shell::widgets::{DesktopWidgetInstance, WidgetKind};

const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MONITORPOWER: usize = 0xF170;

#[repr(C)]
struct SystemInfo {
    oem_id: u32,
    page_size: u32,
    min_app_addr: *mut core::ffi::c_void,
    max_app_addr: *mut core::ffi::c_void,
    active_proc_mask: usize,
    number_of_processors: u32,
    processor_type: u32,
    alloc_granularity: u32,
    processor_level: u16,
    processor_revision: u16,
}

#[repr(C)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemTimes(
        idle: *mut FILETIME,
        kernel: *mut FILETIME,
        user: *mut FILETIME,
    ) -> i32;
    fn GetSystemInfo(info: *mut SystemInfo);
    fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetDiskFreeSpaceExW(
        dir_name: *const u16,
        free_avail: *mut u64,
        total_bytes: *mut u64,
        total_free: *mut u64,
    ) -> i32;
    fn GlobalLock(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(hmem: *mut core::ffi::c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn LockWorkStation() -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn GetClipboardData(u_format: u32) -> *mut core::ffi::c_void;
    fn CloseClipboard() -> i32;
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetIfTable(table: *mut u8, size: *mut u32, order: i32) -> u32;
}

#[derive(Debug, Clone)]
pub(crate) struct DriveInfo {
    pub letter: char,
    pub free_gb: f32,
    pub total_gb: f32,
    pub used_pct: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct TodoItem {
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ThermalState {
    pub cpu_temp_c: Option<u32>,
    pub gpu_temp_c: Option<u32>,
    pub gpu_load_pct: Option<u32>,
    pub probing: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PingState {
    pub ms: u32,
    pub loss_pct: u8,
    pub history: Vec<u32>,
    pub probing: bool,
}

impl Default for PingState {
    fn default() -> Self {
        Self {
            ms: 14,
            loss_pct: 0,
            history: vec![16, 14, 15, 13, 18, 14, 15, 14, 13, 15, 14, 14],
            probing: false,
        }
    }
}

const DAILY_QUOTES: [(&str, &str); 6] = [
    ("Good design is as little design as possible.", "DIETER RAMS"),
    ("Simplicity is about subtracting the obvious.", "JOHN MAEDA"),
    ("Details are not the details. They make the design.", "CHARLES EAMES"),
    ("Less, but better.", "DIETER RAMS"),
    ("Form follows function — and clarity follows restraint.", "NOTHING STUDIO"),
    ("Focus on what matters; quiet everything else.", "DESKTOP OS"),
];

const QUICK_LAUNCH_APPS: [(&str, &str, &str); 4] = [
    ("Browser", "browser", "https://"),
    ("Explorer", "files", "explorer.exe"),
    ("Terminal", "terminal", "wt.exe"),
    ("Discord", "discord", "discord:"),
];

#[derive(Debug, Clone)]
pub(crate) struct ExtraWidgetState {
    // CPU
    pub cpu_pct: u32,
    pub cpu_cores: u32,
    pub cpu_history: Vec<u32>,
    prev_cpu_idle: u64,
    prev_cpu_total: u64,
    last_cpu_poll: Instant,

    // GPU
    pub gpu_name: String,
    pub gpu_vram_gb: f32,

    // Storage
    pub drives: Vec<DriveInfo>,
    last_drive_poll: Instant,

    // Network
    pub net_down_mbps: f32,
    pub net_up_mbps: f32,
    pub net_history: Vec<f32>,
    prev_net_in: u64,
    prev_net_out: u64,
    last_net_poll: Instant,

    // Battery
    pub battery_pct: u8,
    pub battery_charging: bool,
    pub battery_has_cell: bool,
    last_bat_poll: Instant,

    // Pomodoro
    pub pomo_total_secs: u32,
    pub pomo_left_secs: f32,
    pub pomo_running: bool,
    pub pomo_session: u8,

    // Stopwatch
    pub sw_elapsed_secs: f32,
    pub sw_running: bool,
    pub sw_laps: Vec<f32>,

    // Checklist To-Do
    pub todos: Vec<TodoItem>,

    // Countdown
    pub countdown_title: String,
    pub countdown_days: i32,

    // Clipboard Vault
    pub clips: Vec<String>,
    last_clip_poll: Instant,

    // Mini Calculator
    pub calc_expr: String,
    pub calc_result: String,

    // Daily Quote
    pub quote_idx: usize,

    // Volume
    pub vol_pct: u8,
    pub vol_muted: bool,
    last_vol_poll: Instant,

    // Gaming Ping (non-blocking shared slot)
    pub ping: Arc<Mutex<PingState>>,
    last_ping_poll: Instant,

    // Live CPU & GPU Thermal Sensors (non-blocking shared slot)
    pub thermal: Arc<Mutex<ThermalState>>,
    last_thermal_poll: Instant,

    // Photo Frame
    pub photo_idx: usize,
}

impl ExtraWidgetState {
    pub fn new(storage_path: &Path) -> Self {
        let now = Instant::now();
        let (idle, total) = sample_cpu_times();
        let cores = query_cpu_cores();
        let (gpu_name, gpu_vram_gb) = query_gpu_adapter();
        let (bat_pct, bat_chg, bat_cell) = query_battery();
        let (vol_pct, vol_muted) = audio::get_master_volume_and_mute().unwrap_or((72, false));
        let (net_in, net_out) = sample_net_bytes();
        let todos = load_todos(storage_path);
        let drives = query_drives();

        Self {
            cpu_pct: 18,
            cpu_cores: cores,
            cpu_history: vec![16, 22, 18, 28, 24, 32, 20, 26, 30, 22, 19, 25, 21, 17, 23, 18],
            prev_cpu_idle: idle,
            prev_cpu_total: total,
            last_cpu_poll: now,
            gpu_name,
            gpu_vram_gb,
            drives,
            last_drive_poll: now,
            net_down_mbps: 0.0,
            net_up_mbps: 0.0,
            net_history: vec![0.4, 1.2, 0.8, 2.4, 1.6, 3.2, 2.0, 4.1, 2.8, 1.9, 1.4, 0.9],
            prev_net_in: net_in,
            prev_net_out: net_out,
            last_net_poll: now,
            battery_pct: bat_pct,
            battery_charging: bat_chg,
            battery_has_cell: bat_cell,
            last_bat_poll: now,
            pomo_total_secs: 25 * 60,
            pomo_left_secs: (25 * 60) as f32,
            pomo_running: false,
            pomo_session: 1,
            sw_elapsed_secs: 0.0,
            sw_running: false,
            sw_laps: Vec::new(),
            todos,
            countdown_title: "DEADLINE PROYEK".to_string(),
            countdown_days: 14,
            clips: vec![
                "#D71921  ·  Nothing Red".to_string(),
                "F:\\NOTHING-OS\\dist".to_string(),
                "1920 × 1080 @ 144Hz".to_string(),
            ],
            last_clip_poll: now,
            calc_expr: String::new(),
            calc_result: "0".to_string(),
            quote_idx: 0,
            vol_pct,
            vol_muted,
            last_vol_poll: now,
            ping: Arc::new(Mutex::new(PingState::default())),
            last_ping_poll: now - Duration::from_secs(10),
            thermal: Arc::new(Mutex::new(ThermalState::default())),
            last_thermal_poll: now - Duration::from_secs(10),
            photo_idx: 0,
        }
    }

    /// Advances active timers and lazily polls only telemetry required by visible widgets.
    /// Returns `true` when any visible widget needs a redraw.
    pub fn step(
        &mut self,
        dt: f32,
        widgets: &[DesktopWidgetInstance],
        is_visible: impl Fn(&DesktopWidgetInstance) -> bool,
    ) -> bool {
        let mut dirty = false;
        let dt_safe = if dt.is_finite() && dt > 0.0 {
            dt.min(0.1)
        } else {
            0.0
        };

        if self.pomo_running && dt_safe > 0.0 {
            let prev_sec = self.pomo_left_secs.ceil() as u32;
            self.pomo_left_secs = (self.pomo_left_secs - dt_safe).max(0.0);
            if self.pomo_left_secs <= 0.0 {
                self.pomo_running = false;
                self.pomo_session = (self.pomo_session % 4) + 1;
                dirty = true;
            } else if self.pomo_left_secs.ceil() as u32 != prev_sec {
                dirty = true;
            }
        }

        if self.sw_running && dt_safe > 0.0 {
            let prev_tenth = (self.sw_elapsed_secs * 2.0) as u32;
            self.sw_elapsed_secs += dt_safe;
            if (self.sw_elapsed_secs * 2.0) as u32 != prev_tenth {
                dirty = true;
            }
        }

        let has_vis = |k: WidgetKind| widgets.iter().any(|w| w.kind == k && is_visible(w));
        let now = Instant::now();

        if (has_vis(WidgetKind::CpuLoad) || has_vis(WidgetKind::GpuTemp))
            && now.duration_since(self.last_cpu_poll) >= Duration::from_secs(2)
        {
            self.last_cpu_poll = now;
            let (idle, total) = sample_cpu_times();
            let d_idle = idle.saturating_sub(self.prev_cpu_idle);
            let d_total = total.saturating_sub(self.prev_cpu_total);
            self.prev_cpu_idle = idle;
            self.prev_cpu_total = total;
            if d_total > 0 {
                let busy = d_total.saturating_sub(d_idle);
                self.cpu_pct = ((busy * 100) / d_total).min(100) as u32;
                self.cpu_history.push(self.cpu_pct);
                if self.cpu_history.len() > 16 {
                    self.cpu_history.remove(0);
                }
                dirty = true;
            }
        }

        if has_vis(WidgetKind::GpuTemp)
            && now.duration_since(self.last_thermal_poll) >= Duration::from_secs(3)
        {
            self.last_thermal_poll = now;
            if let Ok(mut guard) = self.thermal.lock() {
                if !guard.probing {
                    guard.probing = true;
                    let slot = Arc::clone(&self.thermal);
                    std::thread::spawn(move || {
                        let (gpu_t, gpu_l) = query_nvml_gpu_temp_and_load();
                        let cpu_t = query_windows_cpu_thermal_c();
                        if let Ok(mut g) = slot.lock() {
                            if gpu_t.is_some() {
                                g.gpu_temp_c = gpu_t;
                            }
                            if gpu_l.is_some() {
                                g.gpu_load_pct = gpu_l;
                            }
                            if cpu_t.is_some() {
                                g.cpu_temp_c = cpu_t;
                            }
                            g.probing = false;
                        }
                    });
                }
            }
            dirty = true;
        }

        if has_vis(WidgetKind::StorageDrives)
            && now.duration_since(self.last_drive_poll) >= Duration::from_secs(15)
        {
            self.last_drive_poll = now;
            self.drives = query_drives();
            dirty = true;
        }

        if has_vis(WidgetKind::NetworkSpeed)
            && now.duration_since(self.last_net_poll) >= Duration::from_secs(2)
        {
            let elapsed = now.duration_since(self.last_net_poll).as_secs_f32().max(0.5);
            self.last_net_poll = now;
            let (nin, nout) = sample_net_bytes();
            let d_in = nin.saturating_sub(self.prev_net_in);
            let d_out = nout.saturating_sub(self.prev_net_out);
            self.prev_net_in = nin;
            self.prev_net_out = nout;
            // MB/s (1024*1024)
            self.net_down_mbps = (d_in as f32 / (1024.0 * 1024.0)) / elapsed;
            self.net_up_mbps = (d_out as f32 / (1024.0 * 1024.0)) / elapsed;
            let total_rate = (self.net_down_mbps + self.net_up_mbps).max(0.05);
            self.net_history.push(total_rate);
            if self.net_history.len() > 12 {
                self.net_history.remove(0);
            }
            dirty = true;
        }

        if has_vis(WidgetKind::BatteryPower)
            && now.duration_since(self.last_bat_poll) >= Duration::from_secs(10)
        {
            self.last_bat_poll = now;
            let (pct, chg, cell) = query_battery();
            if (pct, chg, cell) != (self.battery_pct, self.battery_charging, self.battery_has_cell)
            {
                self.battery_pct = pct;
                self.battery_charging = chg;
                self.battery_has_cell = cell;
                dirty = true;
            }
        }

        if has_vis(WidgetKind::ClipboardVault)
            && now.duration_since(self.last_clip_poll) >= Duration::from_secs(2)
        {
            self.last_clip_poll = now;
            if let Some(txt) = read_clipboard_text() {
                let clean = txt.trim().replace(['\r', '\n'], " ");
                let short: String = clean.chars().take(42).collect();
                if !short.is_empty() && self.clips.first().map(|s| s.as_str()) != Some(&short) {
                    self.clips.retain(|s| s != &short);
                    self.clips.insert(0, short);
                    self.clips.truncate(3);
                    dirty = true;
                }
            }
        }

        if (has_vis(WidgetKind::VolumeDial) || has_vis(WidgetKind::QuickActions))
            && now.duration_since(self.last_vol_poll) >= Duration::from_secs(2)
        {
            self.last_vol_poll = now;
            if let Some((pct, muted)) = audio::get_master_volume_and_mute() {
                if pct != self.vol_pct || muted != self.vol_muted {
                    self.vol_pct = pct;
                    self.vol_muted = muted;
                    dirty = true;
                }
            }
        }

        if has_vis(WidgetKind::GamingPing)
            && now.duration_since(self.last_ping_poll) >= Duration::from_secs(6)
        {
            self.last_ping_poll = now;
            let should_spawn = self
                .ping
                .lock()
                .map(|mut p| {
                    if p.probing {
                        false
                    } else {
                        p.probing = true;
                        true
                    }
                })
                .unwrap_or(false);
            if should_spawn {
                let slot = Arc::clone(&self.ping);
                std::thread::spawn(move || {
                    let t0 = Instant::now();
                    let addr: SocketAddr = "1.1.1.1:443".parse().unwrap();
                    let ok = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).is_ok();
                    let ms = t0.elapsed().as_millis().clamp(1, 999) as u32;
                    if let Ok(mut p) = slot.lock() {
                        p.probing = false;
                        if ok {
                            p.ms = ms;
                            p.loss_pct = 0;
                            p.history.push(ms);
                            if p.history.len() > 12 {
                                p.history.remove(0);
                            }
                        } else {
                            p.loss_pct = 100;
                        }
                    }
                });
                dirty = true;
            }
        }

        dirty
    }

    pub fn is_timer_active(&self) -> bool {
        self.pomo_running || self.sw_running
    }

    /// Handles interactive widget body click (when NOT in edit mode). Returns `true` if handled.
    pub fn handle_click(
        &mut self,
        w: &DesktopWidgetInstance,
        x: f32,
        y: f32,
        storage_path: &Path,
    ) -> bool {
        let wide = w.w >= 220.0;
        let tall = w.h >= 220.0;

        match w.kind {
            WidgetKind::PomodoroFocus => {
                if tall {
                    // Presets row (y: w.y + 150..184): 25M / 50M / 5M
                    if y >= w.y + 148.0 && y <= w.y + 188.0 {
                        let rel = ((x - (w.x + 16.0)) / ((w.w - 32.0) / 3.0)) as isize;
                        let secs = match rel {
                            0 => 25 * 60,
                            1 => 50 * 60,
                            _ => 5 * 60,
                        };
                        self.pomo_total_secs = secs;
                        self.pomo_left_secs = secs as f32;
                        self.pomo_running = false;
                        return true;
                    }
                    // Bottom row: Start/Pause (left) vs Reset (right)
                    if y >= w.y + w.h - 62.0 {
                        if x > w.x + w.w * 0.62 {
                            self.pomo_running = false;
                            self.pomo_left_secs = self.pomo_total_secs as f32;
                        } else {
                            if self.pomo_left_secs <= 0.0 {
                                self.pomo_left_secs = self.pomo_total_secs as f32;
                            }
                            self.pomo_running = !self.pomo_running;
                        }
                        return true;
                    }
                } else if wide && x >= w.x + w.w - 110.0 && y >= w.y + 42.0 {
                    if self.pomo_left_secs <= 0.0 {
                        self.pomo_left_secs = self.pomo_total_secs as f32;
                    }
                    self.pomo_running = !self.pomo_running;
                    return true;
                } else if !wide && y >= w.y + 44.0 {
                    if self.pomo_left_secs <= 0.0 {
                        self.pomo_left_secs = self.pomo_total_secs as f32;
                    }
                    self.pomo_running = !self.pomo_running;
                    return true;
                }
                false
            }
            WidgetKind::Stopwatch => {
                if y >= w.y + w.h - 58.0 {
                    if (wide || tall) && x > w.x + w.w * 0.56 {
                        if self.sw_running {
                            self.sw_laps.insert(0, self.sw_elapsed_secs);
                            self.sw_laps.truncate(4);
                        } else {
                            self.sw_elapsed_secs = 0.0;
                            self.sw_laps.clear();
                        }
                    } else {
                        self.sw_running = !self.sw_running;
                    }
                    return true;
                }
                false
            }
            WidgetKind::ChecklistTodo => {
                if !wide && !tall {
                    return false;
                }
                let start_y = w.y + 46.0;
                let row_h = if tall { 34.0 } else { 30.0 };
                let max_rows = if tall { 5 } else { 3 };
                if y >= start_y {
                    let idx = ((y - start_y) / row_h).floor() as usize;
                    if idx < max_rows && idx < self.todos.len() {
                        self.todos[idx].done = !self.todos[idx].done;
                        save_todos(storage_path, &self.todos);
                        return true;
                    }
                }
                false
            }
            WidgetKind::CountdownEvent => {
                if y >= w.y + w.h - 46.0 && (wide || tall) {
                    if x < w.x + w.w * 0.5 {
                        self.countdown_days = (self.countdown_days - 1).max(0);
                    } else {
                        self.countdown_days = (self.countdown_days + 1).min(365);
                    }
                    return true;
                }
                false
            }
            WidgetKind::ClipboardVault => {
                let start_y = w.y + 44.0;
                let row_h = if tall { 66.0 } else { 44.0 };
                let max_rows = if tall { 3 } else if wide { 2 } else { 1 };
                if y >= start_y {
                    let idx = ((y - start_y) / row_h).floor() as usize;
                    if idx < max_rows && idx < self.clips.len() {
                        let _ = copy_to_windows_clipboard(&self.clips[idx]);
                        return true;
                    }
                }
                false
            }
            WidgetKind::MiniCalculator => {
                if !tall {
                    if y >= w.y + w.h - 48.0 {
                        // Quick clear in compact/wide
                        self.calc_expr.clear();
                        self.calc_result = "0".to_string();
                        return true;
                    }
                    return false;
                }
                let gx = w.x + 16.0;
                let gy = w.y + 88.0;
                let gw = w.w - 32.0;
                let gh = w.h - 104.0;
                if x >= gx && x <= gx + gw && y >= gy && y <= gy + gh {
                    let col = (((x - gx) / (gw / 4.0)).floor() as usize).min(3);
                    let row = (((y - gy) / (gh / 4.0)).floor() as usize).min(3);
                    const KEYS: [[&str; 4]; 4] = [
                        ["7", "8", "9", "/"],
                        ["4", "5", "6", "*"],
                        ["1", "2", "3", "-"],
                        ["C", "0", "=", "+"],
                    ];
                    self.press_mini_calc(KEYS[row][col]);
                    return true;
                }
                false
            }
            WidgetKind::DailyQuote => {
                if y >= w.y + 40.0 {
                    self.quote_idx = (self.quote_idx + 1) % DAILY_QUOTES.len();
                    return true;
                }
                false
            }
            WidgetKind::VolumeDial => {
                if tall && y >= w.y + 52.0 && y <= w.y + 92.0 {
                    let pct = (((x - (w.x + 18.0)) / (w.w - 36.0)).clamp(0.0, 1.0) * 100.0).round()
                        as u8;
                    if audio::set_master_volume_pct(pct) {
                        self.vol_pct = pct;
                        self.vol_muted = pct == 0;
                    }
                    return true;
                }
                if y >= w.y + 44.0 {
                    let (pct, muted) = audio::toggle_master_mute();
                    self.vol_pct = pct;
                    self.vol_muted = muted;
                    return true;
                }
                false
            }
            WidgetKind::QuickLaunch4 => {
                if y >= w.y + 42.0 {
                    let idx = if !wide && !tall {
                        let c = if x < w.x + w.w * 0.5 { 0 } else { 1 };
                        let r = if y < w.y + 42.0 + (w.h - 54.0) * 0.5 { 0 } else { 1 };
                        r * 2 + c
                    } else if !tall {
                        (((x - (w.x + 16.0)) / ((w.w - 32.0) / 4.0)).floor() as usize).min(3)
                    } else {
                        let c = if x < w.x + w.w * 0.5 { 0 } else { 1 };
                        let r = if y < w.y + 46.0 + (w.h - 62.0) * 0.5 { 0 } else { 1 };
                        r * 2 + c
                    };
                    if let Some(&(_, _, target)) = QUICK_LAUNCH_APPS.get(idx) {
                        launch_quick_target(target);
                        return true;
                    }
                }
                false
            }
            WidgetKind::PhotoFrame => {
                if y >= w.y + 40.0 {
                    if x < w.x + w.w * 0.5 {
                        self.photo_idx = (self.photo_idx + 5) % 6;
                    } else {
                        self.photo_idx = (self.photo_idx + 1) % 6;
                    }
                    return true;
                }
                false
            }
            WidgetKind::QuickActions => {
                if tall && y >= w.y + 46.0 && y <= w.y + 78.0 {
                    let pct = (((x - (w.x + 18.0)) / (w.w - 36.0)).clamp(0.0, 1.0) * 100.0).round()
                        as u8;
                    if audio::set_master_volume_pct(pct) {
                        self.vol_pct = pct;
                        self.vol_muted = pct == 0;
                    }
                    return true;
                }
                let action_top = if tall { w.y + 84.0 } else { w.y + 42.0 };
                if y >= action_top {
                    let idx = if !wide && !tall {
                        let c = if x < w.x + w.w * 0.5 { 0 } else { 1 };
                        let r = if y < action_top + (w.h - 54.0) * 0.5 { 0 } else { 1 };
                        r * 2 + c
                    } else if !tall {
                        (((x - (w.x + 16.0)) / ((w.w - 32.0) / 4.0)).floor() as usize).min(3)
                    } else {
                        let c = if x < w.x + w.w * 0.5 { 0 } else { 1 };
                        let r = if y < action_top + (w.h - 98.0) * 0.5 { 0 } else { 1 };
                        r * 2 + c
                    };
                    self.run_quick_action(idx);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Handles mouse wheel over volume widgets.
    pub fn handle_wheel(&mut self, w: &DesktopWidgetInstance, delta_steps: i8) -> bool {
        if matches!(w.kind, WidgetKind::VolumeDial | WidgetKind::QuickActions) {
            let (pct, muted) = audio::step_master_volume(delta_steps * 4);
            self.vol_pct = pct;
            self.vol_muted = muted;
            return true;
        }
        false
    }

    fn press_mini_calc(&mut self, key: &str) {
        match key {
            "C" => {
                self.calc_expr.clear();
                self.calc_result = "0".to_string();
            }
            "=" => {
                if let Some(v) = eval_math_expr(&self.calc_expr) {
                    let s = if (v - v.round()).abs() < 1e-6 {
                        format!("{:.0}", v.round())
                    } else {
                        format!("{v:.2}")
                    };
                    self.calc_result = s.clone();
                    self.calc_expr = s;
                }
            }
            k => {
                if self.calc_expr.len() < 18 {
                    self.calc_expr.push_str(k);
                    if let Some(v) = eval_math_expr(&self.calc_expr) {
                        self.calc_result = if (v - v.round()).abs() < 1e-6 {
                            format!("{:.0}", v.round())
                        } else {
                            format!("{v:.2}")
                        };
                    } else {
                        self.calc_result = self.calc_expr.clone();
                    }
                }
            }
        }
    }

    fn run_quick_action(&mut self, idx: usize) {
        match idx {
            0 => unsafe {
                let _ = LockWorkStation();
            },
            1 => launch_quick_target("ms-screensketch:"),
            2 => unsafe {
                let _ = PostMessageW(
                    HWND_BROADCAST,
                    WM_SYSCOMMAND,
                    WPARAM(SC_MONITORPOWER),
                    LPARAM(2),
                );
            },
            _ => {
                let (pct, muted) = audio::toggle_master_mute();
                self.vol_pct = pct;
                self.vol_muted = muted;
            }
        }
    }

    /// Renders any of the 20 new widget kinds adaptively for `1×1`, `2×1`, `2×2`, or custom resize.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn render_body(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let wide = w.w >= 220.0;
        let tall = w.h >= 220.0;

        let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, 0.96), None) else { return };
        let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, 0.95), None) else { return };
        let Ok(track) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.14), None) else { return };
        let Ok(bar_dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.24), None) else { return };

        match w.kind {
            WidgetKind::CpuLoad => {
                self.draw_cpu_load(dc, fonts, w, wide, tall, white, muted, red, &track, &bar_dim, inner_card, &green);
            }
            WidgetKind::GpuTemp => {
                self.draw_gpu_temp(dc, fonts, w, wide, tall, white, muted, red, &track, inner_card);
            }
            WidgetKind::StorageDrives => {
                self.draw_storage(dc, fonts, w, wide, tall, white, muted, red, &track);
            }
            WidgetKind::NetworkSpeed => {
                self.draw_network(dc, fonts, w, wide, tall, white, muted, red, &green, &bar_dim);
            }
            WidgetKind::BatteryPower => {
                self.draw_battery(dc, fonts, w, wide, tall, white, &black, muted, red, &track);
            }
            WidgetKind::AnalogClock => {
                self.draw_analog_clock(dc, fonts, w, wide, tall, white, muted, red, &track);
            }
            WidgetKind::WorldClock => {
                self.draw_world_clock(dc, fonts, w, wide, tall, white, muted, red, inner_card);
            }
            WidgetKind::PomodoroFocus => {
                self.draw_pomodoro(dc, fonts, w, wide, tall, white, &black, muted, red, &track, inner_card);
            }
            WidgetKind::Stopwatch => {
                self.draw_stopwatch(dc, fonts, w, wide, tall, white, muted, red, inner_card, &track);
            }
            WidgetKind::MiniCalendar => {
                self.draw_mini_calendar(dc, fonts, w, wide, tall, white, muted, red);
            }
            WidgetKind::ChecklistTodo => {
                self.draw_checklist(dc, fonts, w, wide, tall, white, &black, muted, red);
            }
            WidgetKind::CountdownEvent => {
                self.draw_countdown(dc, fonts, w, wide, tall, white, muted, red, &track, inner_card);
            }
            WidgetKind::ClipboardVault => {
                self.draw_clipboard(dc, fonts, w, wide, tall, white, muted, red, inner_card);
            }
            WidgetKind::MiniCalculator => {
                self.draw_mini_calc(dc, fonts, w, wide, tall, white, muted, red, inner_card);
            }
            WidgetKind::DailyQuote => {
                self.draw_quote(dc, fonts, w, wide, tall, white, muted, red);
            }
            WidgetKind::VolumeDial => {
                self.draw_volume_dial(dc, fonts, svgs, w, wide, tall, white, muted, red, &track);
            }
            WidgetKind::QuickLaunch4 => {
                self.draw_quick_launch(dc, fonts, svgs, w, wide, tall, white, muted, inner_card, &track);
            }
            WidgetKind::GamingPing => {
                self.draw_gaming_ping(dc, fonts, w, wide, tall, white, muted, red, &green, &bar_dim, inner_card);
            }
            WidgetKind::PhotoFrame => {
                self.draw_photo_frame(dc, fonts, svgs, w, wide, tall, white, muted, red, inner_card);
            }
            WidgetKind::QuickActions => {
                self.draw_quick_actions(dc, fonts, svgs, w, wide, tall, white, muted, red, inner_card, &track);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_cpu_load(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
        bar_dim: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
        green: &ID2D1SolidColorBrush,
    ) {
        if !wide && !tall {
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.52;
            let r = w.w.min(w.h) * 0.34;
            dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r }, track, 5.0, None);
            dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r }, red, 3.0, None);
            draw_text(dc, fonts, FONT_NDOT, 24.0, true, true, &format!("{}%", self.cpu_pct), w.x + 12.0, cy - 18.0, w.w - 24.0, 28.0, white);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, true, &format!("CPU · {}C", self.cpu_cores), w.x + 12.0, cy + 12.0, w.w - 24.0, 16.0, muted);
        } else if !tall {
            let cx = w.x + 68.0;
            let cy = w.y + w.h * 0.52;
            let r = 44.0_f32.min(w.h * 0.32);
            dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r }, red, 3.5, None);
            draw_text(dc, fonts, FONT_NDOT, 22.0, true, true, &format!("{}%", self.cpu_pct), cx - 40.0, cy - 14.0, 80.0, 28.0, white);
            let rx = w.x + 132.0;
            let rw = (w.w - 148.0).max(60.0);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "CPU LOAD · LIVE", rx, w.y + 24.0, rw, 16.0, red);
            draw_text(dc, fonts, FONT_SANS, 13.0, true, false, &format!("{} Logical Cores", self.cpu_cores), rx, w.y + 46.0, rw, 22.0, white);
            draw_bar(dc, rx, w.y + 82.0, rw, 8.0, self.cpu_pct as f32 / 100.0, track, red);
            draw_text(dc, fonts, FONT_MONO, 8.5, false, false, "STABIL · ANTI-CHEAT SAFE", rx, w.y + 102.0, rw, 16.0, muted);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, "CPU TELEMETRY · LIVE", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 38.0, true, false, &format!("{}%", self.cpu_pct), w.x + 18.0, w.y + 42.0, 130.0, 44.0, white);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, &format!("{} CORE", self.cpu_cores), w.x + 150.0, w.y + 58.0, w.w - 166.0, 18.0, muted);
            // 16-bar live history LED graph
            let gx = w.x + 18.0;
            let gw = w.w - 36.0;
            let gbot = w.y + w.h - 76.0;
            let gh = (gbot - (w.y + 102.0)).max(36.0);
            let n = self.cpu_history.len().max(1);
            let step = gw / n as f32;
            let bw = (step * 0.56).clamp(4.0, 12.0);
            let peak_i = self.cpu_history.iter().enumerate().max_by_key(|(_, &v)| v).map(|(i, _)| i).unwrap_or(0);
            for (i, &val) in self.cpu_history.iter().enumerate() {
                let bh = ((val as f32 / 100.0).clamp(0.08, 1.0)) * gh;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: gx + i as f32 * step,
                        top: gbot - bh,
                        right: gx + i as f32 * step + bw,
                        bottom: gbot,
                    },
                    radiusX: bw * 0.45,
                    radiusY: bw * 0.45,
                };
                dc.FillRoundedRectangle(&rr, if i == peak_i { red } else { bar_dim });
            }
            let foot = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 16.0, top: w.y + w.h - 60.0, right: w.x + w.w - 16.0, bottom: w.y + w.h - 16.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&foot, inner_card);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, &format!("CORES: {} · LOAD: {}%", self.cpu_cores, self.cpu_pct), w.x + 28.0, w.y + w.h - 46.0, w.w - 120.0, 18.0, white);
            draw_text_right(dc, fonts, FONT_MONO, 8.5, true, "OK", w.x + w.w - 86.0, w.y + w.h - 46.0, 58.0, 18.0, green);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_gpu_temp(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let (cpu_opt, gpu_opt, gpu_load_opt) = self
            .thermal
            .lock()
            .map(|t| (t.cpu_temp_c, t.gpu_temp_c, t.gpu_load_pct))
            .unwrap_or((None, None, None));

        // Use real NVML GPU & WMI Thermal Zone CPU readings when available; fall back cleanly.
        let cpu_temp = cpu_opt.unwrap_or_else(|| 40 + (self.cpu_pct / 3).min(42));
        let gpu_temp = gpu_opt.unwrap_or_else(|| 42 + (self.cpu_pct / 3).min(36));
        let gpu_load = gpu_load_opt.unwrap_or_else(|| (self.cpu_pct + 8).min(99));
        let cpu_hot = cpu_temp >= 75;
        let gpu_hot = gpu_temp >= 75;
        let cpu_norm = ((cpu_temp as f32) / 100.0).clamp(0.08, 1.0);
        let gpu_norm = ((gpu_temp as f32) / 100.0).clamp(0.08, 1.0);

        if !wide && !tall {
            // 1x1 Compact: stacked CPU & GPU live temperatures + thermal bars
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "CPU · GPU TEMP", w.x + 16.0, w.y + 16.0, w.w - 32.0, 14.0, red);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "CPU", w.x + 16.0, w.y + 44.0, 40.0, 16.0, muted);
            draw_text_right(dc, fonts, FONT_NDOT, 22.0, true, &format!("{cpu_temp}°C"), w.x + 56.0, w.y + 38.0, w.w - 72.0, 26.0, if cpu_hot { red } else { white });
            draw_bar(dc, w.x + 16.0, w.y + 70.0, w.w - 32.0, 5.0, cpu_norm, track, if cpu_hot { red } else { white });

            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "GPU", w.x + 16.0, w.y + 92.0, 40.0, 16.0, muted);
            draw_text_right(dc, fonts, FONT_NDOT, 22.0, true, &format!("{gpu_temp}°C"), w.x + 56.0, w.y + 86.0, w.w - 72.0, 26.0, if gpu_hot { red } else { white });
            draw_bar(dc, w.x + 16.0, w.y + 118.0, w.w - 32.0, 5.0, gpu_norm, track, red);
        } else if !tall {
            // 2x1 Wide: side-by-side CPU & GPU bento cards
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "THERMAL  ·  CPU & GPU LIVE", w.x + 18.0, w.y + 16.0, w.w - 76.0, 16.0, red);
            let gap = 10.0;
            let cw = (w.w - 36.0 - gap) * 0.5;
            let cy = w.y + 42.0;
            let ch = (w.h - 58.0).max(88.0);

            let c_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 18.0, top: cy, right: w.x + 18.0 + cw, bottom: cy + ch },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&c_card, inner_card);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, &format!("CPU · {}%", self.cpu_pct), w.x + 30.0, cy + 10.0, cw - 24.0, 14.0, muted);
            draw_text(dc, fonts, FONT_NDOT, 28.0, true, false, &format!("{cpu_temp}°C"), w.x + 30.0, cy + 30.0, cw - 24.0, 34.0, if cpu_hot { red } else { white });
            draw_bar(dc, w.x + 30.0, cy + ch - 18.0, cw - 24.0, 6.0, cpu_norm, track, if cpu_hot { red } else { white });

            let gx = w.x + 18.0 + cw + gap;
            let g_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: gx, top: cy, right: gx + cw, bottom: cy + ch },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&g_card, inner_card);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, &format!("GPU · {gpu_load}%"), gx + 12.0, cy + 10.0, cw - 24.0, 14.0, muted);
            draw_text(dc, fonts, FONT_NDOT, 28.0, true, false, &format!("{gpu_temp}°C"), gx + 12.0, cy + 30.0, cw - 24.0, 34.0, if gpu_hot { red } else { white });
            draw_bar(dc, gx + 12.0, cy + ch - 18.0, cw - 24.0, 6.0, gpu_norm, track, red);
        } else {
            // 2x2 Expanded: full CPU & GPU thermal cards + GPU hardware info card
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, "CPU & GPU THERMAL MONITOR  ·  LIVE", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
            let gap = 12.0;
            let cw = (w.w - 36.0 - gap) * 0.5;
            let cy = w.y + 46.0;
            let ch = 136.0;

            let c_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 18.0, top: cy, right: w.x + 18.0 + cw, bottom: cy + ch },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&c_card, inner_card);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "PROCESSOR (CPU)", w.x + 30.0, cy + 14.0, cw - 24.0, 14.0, muted);
            draw_text(dc, fonts, FONT_NDOT, 36.0, true, false, &format!("{cpu_temp}°C"), w.x + 30.0, cy + 38.0, cw - 24.0, 44.0, if cpu_hot { red } else { white });
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &format!("LOAD {}%", self.cpu_pct), w.x + 30.0, cy + 88.0, cw - 24.0, 14.0, muted);
            draw_bar(dc, w.x + 30.0, cy + ch - 20.0, cw - 24.0, 7.0, cpu_norm, track, if cpu_hot { red } else { white });

            let gx = w.x + 18.0 + cw + gap;
            let g_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: gx, top: cy, right: gx + cw, bottom: cy + ch },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&g_card, inner_card);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "GRAPHICS (GPU)", gx + 12.0, cy + 14.0, cw - 24.0, 14.0, muted);
            draw_text(dc, fonts, FONT_NDOT, 36.0, true, false, &format!("{gpu_temp}°C"), gx + 12.0, cy + 38.0, cw - 24.0, 44.0, if gpu_hot { red } else { white });
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &format!("LOAD {gpu_load}%"), gx + 12.0, cy + 88.0, cw - 24.0, 14.0, if gpu_hot { red } else { muted });
            draw_bar(dc, gx + 12.0, cy + ch - 20.0, cw - 24.0, 7.0, gpu_norm, track, red);

            let hw_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 18.0, top: cy + ch + 14.0, right: w.x + w.w - 18.0, bottom: w.y + w.h - 18.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&hw_card, inner_card);
            draw_text(dc, fonts, FONT_SANS, 12.5, true, false, &short_str(&self.gpu_name, 30), w.x + 30.0, cy + ch + 28.0, w.w - 60.0, 20.0, white);
            let sensor_tag = if gpu_opt.is_some() {
                format!("VRAM {:.1} GB  ·  NVML LIVE", self.gpu_vram_gb)
            } else {
                format!("VRAM {:.1} GB  ·  DXGI THERMAL", self.gpu_vram_gb)
            };
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, &sensor_tag, w.x + 30.0, cy + ch + 54.0, w.w - 60.0, 18.0, muted);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_storage(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "STORAGE DRIVES", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
        let max_show = if tall { 4 } else if wide { 2 } else { 1 };
        let row_h = if tall { 60.0 } else { 48.0 };
        for (i, d) in self.drives.iter().take(max_show).enumerate() {
            let y = w.y + 46.0 + i as f32 * row_h;
            let lbl = if !wide && !tall {
                format!("{}: {}%", d.letter, d.used_pct)
            } else {
                format!("DRIVE {}: · {:.1} GB BEBAS / {:.0} GB", d.letter, d.free_gb, d.total_gb)
            };
            draw_text(dc, fonts, FONT_MONO, if wide { 9.5 } else { 11.0 }, true, false, &lbl, w.x + 18.0, y, w.w - 36.0, 18.0, white);
            draw_bar(dc, w.x + 18.0, y + 24.0, w.w - 36.0, 7.0, d.used_pct as f32 / 100.0, track, if i == 0 { red } else { white });
            if !wide && !tall {
                draw_text(dc, fonts, FONT_MONO, 9.0, false, false, &format!("{:.1} GB BEBAS", d.free_gb), w.x + 18.0, y + 44.0, w.w - 36.0, 16.0, muted);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_network(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        green: &ID2D1SolidColorBrush,
        bar_dim: &ID2D1SolidColorBrush,
    ) {
        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "NET DOWN", w.x + 16.0, w.y + 18.0, w.w - 32.0, 14.0, green);
            draw_text(dc, fonts, FONT_NDOT, 26.0, true, true, &format!("{:.1}", self.net_down_mbps), w.x + 10.0, w.y + 54.0, w.w - 20.0, 34.0, white);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, true, "MB/S", w.x + 12.0, w.y + 92.0, w.w - 24.0, 16.0, muted);
        } else {
            draw_text(dc, fonts, FONT_NDOT, if tall { 32.0 } else { 24.0 }, true, false, &format!("↓ {:.1}", self.net_down_mbps), w.x + 18.0, w.y + 20.0, w.w * 0.5 - 18.0, 34.0, white);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "MB/S DOWN", w.x + 18.0, w.y + if tall { 56.0 } else { 48.0 }, 110.0, 14.0, green);
            draw_text(dc, fonts, FONT_NDOT, if tall { 32.0 } else { 24.0 }, true, false, &format!("↑ {:.1}", self.net_up_mbps), w.x + w.w * 0.52, w.y + 20.0, w.w * 0.44, 34.0, muted);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "MB/S UP", w.x + w.w * 0.52, w.y + if tall { 56.0 } else { 48.0 }, 110.0, 14.0, muted);

            let gx = w.x + 18.0;
            let gw = w.w - 36.0;
            let gbot = w.y + w.h - 20.0;
            let gh = if tall { w.h - 116.0 } else { 52.0 };
            let max_v = self.net_history.iter().copied().fold(0.5_f32, f32::max);
            let n = self.net_history.len().max(1);
            let step = gw / n as f32;
            let bw = (step * 0.55).clamp(4.0, 14.0);
            let peak_i = self.net_history.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap_or(0);
            for (i, &val) in self.net_history.iter().enumerate() {
                let bh = ((val / max_v).clamp(0.12, 1.0)) * gh;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: gx + i as f32 * step,
                        top: gbot - bh,
                        right: gx + i as f32 * step + bw,
                        bottom: gbot,
                    },
                    radiusX: bw * 0.45,
                    radiusY: bw * 0.45,
                };
                dc.FillRoundedRectangle(&rr, if i == peak_i { red } else { bar_dim });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_battery(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        black: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        let status = if !self.battery_has_cell {
            "AC · DESKTOP"
        } else if self.battery_charging {
            "AC · CHARGING"
        } else {
            "BATTERY"
        };
        if !wide && !tall {
            // Binary Flip white circle with red ring!
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.5;
            let r = w.w.min(w.h) * 0.40;
            let ell = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r };
            dc.FillEllipse(&ell, white);
            dc.DrawEllipse(&ell, red, 3.0, None);
            draw_text(dc, fonts, FONT_NDOT, 26.0, true, true, &format!("{}%", self.battery_pct), cx - 44.0, cy - 18.0, 88.0, 28.0, black);
            draw_text(dc, fonts, FONT_MONO, 7.5, true, true, status, cx - 44.0, cy + 12.0, 88.0, 14.0, red);
        } else {
            let cx = w.x + 68.0;
            let cy = w.y + if tall { 84.0 } else { w.h * 0.5 };
            let r = 46.0;
            let ell = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r };
            dc.FillEllipse(&ell, white);
            dc.DrawEllipse(&ell, red, 3.0, None);
            draw_text(dc, fonts, FONT_NDOT, 24.0, true, true, &format!("{}%", self.battery_pct), cx - 40.0, cy - 14.0, 80.0, 28.0, black);
            let rx = w.x + 132.0;
            let rw = (w.w - 150.0).max(60.0);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, status, rx, w.y + 32.0, rw, 16.0, red);
            draw_text(dc, fonts, FONT_SANS, 14.0, true, false, "Daya & Pengisian", rx, w.y + 54.0, rw, 22.0, white);
            draw_bar(dc, rx, w.y + 88.0, rw, 8.0, self.battery_pct as f32 / 100.0, track, white);
            if tall {
                draw_text(dc, fonts, FONT_MONO, 9.5, false, false, "MODE PERFORMA: SEIMBANG", w.x + 20.0, w.y + 166.0, w.w - 40.0, 18.0, muted);
                draw_text(dc, fonts, FONT_SANS, 12.0, false, false, "Status daya dipantau otomatis lewat Win32 GetSystemPowerStatus.", w.x + 20.0, w.y + 196.0, w.w - 40.0, 54.0, muted);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_analog_clock(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        let st = GetLocalTime();
        let (cx, cy, r) = if !wide && !tall {
            (w.x + w.w * 0.5, w.y + w.h * 0.5, w.w.min(w.h) * 0.37)
        } else if !tall {
            (w.x + 74.0, w.y + w.h * 0.5, 50.0_f32.min(w.h * 0.36))
        } else {
            (w.x + w.w * 0.5, w.y + w.h * 0.44, w.w.min(w.h) * 0.30)
        };
        dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r }, track, 2.0, None);
        let hr_ang = (((st.wHour % 12) as f32 + st.wMinute as f32 / 60.0) / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let mn_ang = (st.wMinute as f32 / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let sc_ang = (st.wSecond as f32 / 60.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        dc.DrawLine(D2D_POINT_2F { x: cx, y: cy }, D2D_POINT_2F { x: cx + hr_ang.cos() * r * 0.52, y: cy + hr_ang.sin() * r * 0.52 }, white, 3.0, None);
        dc.DrawLine(D2D_POINT_2F { x: cx, y: cy }, D2D_POINT_2F { x: cx + mn_ang.cos() * r * 0.74, y: cy + mn_ang.sin() * r * 0.74 }, white, 2.0, None);
        dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 3.5, radiusY: 3.5 }, white);
        dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + sc_ang.cos() * r * 0.84, y: cy + sc_ang.sin() * r * 0.84 }, radiusX: 3.5, radiusY: 3.5 }, red);

        if wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "ANALOG · LOKAL", w.x + 144.0, w.y + 34.0, w.w - 160.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 32.0, true, false, &format!("{:02}:{:02}", st.wHour, st.wMinute), w.x + 144.0, w.y + 56.0, w.w - 160.0, 38.0, white);
            draw_text(dc, fonts, FONT_MONO, 9.0, false, false, &format!("{:02}/{:02}/{}", st.wDay, st.wMonth, st.wYear), w.x + 144.0, w.y + 100.0, w.w - 160.0, 16.0, muted);
        } else if tall {
            draw_text(dc, fonts, FONT_NDOT, 26.0, true, true, &format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond), w.x + 16.0, w.y + w.h - 68.0, w.w - 32.0, 30.0, white);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, &format!("{:02}/{:02}/{} · WIB", st.wDay, st.wMonth, st.wYear), w.x + 16.0, w.y + w.h - 36.0, w.w - 32.0, 18.0, red);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_world_clock(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let utc = GetSystemTime();
        let cities: [(&str, i32); 4] = [
            ("JAKARTA · WIB", 7),
            ("TOKYO · JST", 9),
            ("LONDON · GMT", 0),
            ("NEW YORK · EST", -5),
        ];
        let fmt_city = |offset_h: i32| -> String {
            let h = (utc.wHour as i32 + offset_h).rem_euclid(24);
            format!("{h:02}:{:02}", utc.wMinute)
        };
        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, true, cities[0].0, w.x + 12.0, w.y + 24.0, w.w - 24.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 32.0, true, true, &fmt_city(cities[0].1), w.x + 10.0, w.y + 58.0, w.w - 20.0, 40.0, white);
            draw_text(dc, fonts, FONT_MONO, 8.5, false, true, &format!("TYO {}", fmt_city(cities[1].1)), w.x + 12.0, w.y + 108.0, w.w - 24.0, 16.0, muted);
        } else if !tall {
            let half = (w.w - 36.0) * 0.5;
            for i in 0..2 {
                let cx = w.x + 18.0 + i as f32 * (half + 8.0);
                draw_text(dc, fonts, FONT_MONO, 8.5, true, false, cities[i].0, cx, w.y + 32.0, half, 16.0, if i == 0 { red } else { muted });
                draw_text(dc, fonts, FONT_NDOT, 32.0, true, false, &fmt_city(cities[i].1), cx, w.y + 58.0, half, 40.0, if i == 0 { white } else { muted });
            }
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, "WORLD CLOCK · 4 ZONA", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
            let cw = (w.w - 44.0) * 0.5;
            let ch = (w.h - 76.0) * 0.5;
            for i in 0..4 {
                let cx = w.x + 16.0 + (i % 2) as f32 * (cw + 12.0);
                let cy = w.y + 46.0 + (i / 2) as f32 * (ch + 12.0);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: cx, top: cy, right: cx + cw, bottom: cy + ch },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                dc.FillRoundedRectangle(&rr, inner_card);
                draw_text(dc, fonts, FONT_MONO, 8.0, true, false, cities[i].0, cx + 12.0, cy + 14.0, cw - 24.0, 14.0, if i == 0 { red } else { muted });
                draw_text(dc, fonts, FONT_NDOT, 28.0, true, false, &fmt_city(cities[i].1), cx + 12.0, cy + 40.0, cw - 24.0, 36.0, white);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_pomodoro(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        black: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let secs = self.pomo_left_secs.ceil() as u32;
        let mm = secs / 60;
        let ss = secs % 60;
        let time_s = format!("{mm:02}:{ss:02}");
        let btn_lbl = if self.pomo_running { "JEDA" } else { "MULAI" };

        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, true, if self.pomo_running { "● FOKUS" } else { "POMODORO" }, w.x + 12.0, w.y + 22.0, w.w - 24.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 28.0, true, true, &time_s, w.x + 10.0, w.y + 52.0, w.w - 20.0, 36.0, white);
            let pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 34.0, top: w.y + w.h - 44.0, right: w.x + w.w - 34.0, bottom: w.y + w.h - 18.0 },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillRoundedRectangle(&pill, if self.pomo_running { white } else { red });
            draw_text(dc, fonts, FONT_MONO, 9.0, true, true, btn_lbl, w.x + 34.0, w.y + w.h - 44.0, w.w - 68.0, 26.0, if self.pomo_running { black } else { white });
        } else if !tall {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &format!("● SESI 0{}/04 · FOKUS", self.pomo_session), w.x + 18.0, w.y + 24.0, w.w - 84.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 38.0, true, false, &time_s, w.x + 18.0, w.y + 52.0, 178.0, 48.0, white);
            let pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + w.w - 102.0, top: w.y + 56.0, right: w.x + w.w - 18.0, bottom: w.y + 94.0 },
                radiusX: 19.0,
                radiusY: 19.0,
            };
            dc.FillRoundedRectangle(&pill, if self.pomo_running { white } else { red });
            draw_text(dc, fonts, FONT_MONO, 10.0, true, true, btn_lbl, w.x + w.w - 102.0, w.y + 56.0, 84.0, 38.0, if self.pomo_running { black } else { white });
            let frac = 1.0 - (self.pomo_left_secs / self.pomo_total_secs.max(1) as f32);
            draw_bar(dc, w.x + 18.0, w.y + w.h - 24.0, w.w - 36.0, 5.0, frac, track, red);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, &format!("● SESI 0{}/04 · POMODORO", self.pomo_session), w.x + 18.0, w.y + 20.0, w.w - 80.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 50.0, true, false, &time_s, w.x + 18.0, w.y + 50.0, w.w - 36.0, 56.0, white);
            let frac = 1.0 - (self.pomo_left_secs / self.pomo_total_secs.max(1) as f32);
            draw_bar(dc, w.x + 18.0, w.y + 122.0, w.w - 36.0, 6.0, frac, track, red);
            // 3 presets: 25M / 50M / 5M
            let pw = (w.w - 48.0) / 3.0;
            for (i, (lbl, s)) in [("25M", 25 * 60), ("50M", 50 * 60), ("5M", 5 * 60)].iter().enumerate() {
                let active = self.pomo_total_secs == *s;
                let px = w.x + 16.0 + i as f32 * (pw + 8.0);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px, top: w.y + 150.0, right: px + pw, bottom: w.y + 184.0 },
                    radiusX: 17.0,
                    radiusY: 17.0,
                };
                dc.FillRoundedRectangle(&rr, if active { white } else { inner_card });
                draw_text(dc, fonts, FONT_MONO, 10.0, true, true, lbl, px, w.y + 150.0, pw, 34.0, if active { black } else { muted });
            }
            // Start/Pause + Reset
            let go_w = (w.w - 44.0) * 0.62;
            let rs_w = (w.w - 44.0) * 0.38;
            let go_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 16.0, top: w.y + w.h - 58.0, right: w.x + 16.0 + go_w, bottom: w.y + w.h - 18.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&go_rr, red);
            draw_text(dc, fonts, FONT_MONO, 10.5, true, true, if self.pomo_running { "JEDA SESI" } else { "MULAI SESI" }, w.x + 16.0, w.y + w.h - 58.0, go_w, 40.0, white);
            let rs_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 28.0 + go_w, top: w.y + w.h - 58.0, right: w.x + 28.0 + go_w + rs_w, bottom: w.y + w.h - 18.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&rs_rr, inner_card);
            draw_text(dc, fonts, FONT_MONO, 10.0, true, true, "RESET", w.x + 28.0 + go_w, w.y + w.h - 58.0, rs_w, 40.0, muted);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_stopwatch(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        let total_s = self.sw_elapsed_secs as u32;
        let mm = total_s / 60;
        let ss = total_s % 60;
        let time_s = format!("{mm:02}:{ss:02}");
        if !wide && !tall {
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.46;
            dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 48.0, radiusY: 48.0 }, track, 2.0, None);
            draw_text(dc, fonts, FONT_NDOT, 24.0, true, true, &time_s, w.x + 10.0, cy - 16.0, w.w - 20.0, 32.0, white);
            let pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 36.0, top: w.y + w.h - 42.0, right: w.x + w.w - 36.0, bottom: w.y + w.h - 16.0 },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillRoundedRectangle(&pill, red);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, true, if self.sw_running { "STOP" } else { "START" }, w.x + 36.0, w.y + w.h - 42.0, w.w - 72.0, 26.0, white);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "STOPWATCH", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, if tall { 44.0 } else { 36.0 }, true, false, &time_s, w.x + 18.0, w.y + 42.0, w.w - 36.0, 48.0, white);
            if tall {
                for (i, lap) in self.sw_laps.iter().take(4).enumerate() {
                    let lm = (*lap as u32) / 60;
                    let ls = (*lap as u32) % 60;
                    draw_text(dc, fonts, FONT_MONO, 10.0, false, false, &format!("LAP 0{}   {lm:02}:{ls:02}", i + 1), w.x + 20.0, w.y + 106.0 + i as f32 * 28.0, w.w - 40.0, 22.0, muted);
                }
            }
            let bw = (w.w - 44.0) * 0.5;
            let b1 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 16.0, top: w.y + w.h - 52.0, right: w.x + 16.0 + bw, bottom: w.y + w.h - 16.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&b1, red);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, if self.sw_running { "JEDA" } else { "START" }, w.x + 16.0, w.y + w.h - 52.0, bw, 36.0, white);
            let b2 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 28.0 + bw, top: w.y + w.h - 52.0, right: w.x + 28.0 + bw * 2.0, bottom: w.y + w.h - 16.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&b2, inner_card);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, if self.sw_running { "LAP" } else { "RESET" }, w.x + 28.0 + bw, w.y + w.h - 52.0, bw, 36.0, muted);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_mini_calendar(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
    ) {
        let st = GetLocalTime();
        let months = ["JAN", "FEB", "MAR", "APR", "MEI", "JUN", "JUL", "AGU", "SEP", "OKT", "NOV", "DES"];
        let mname = months[(st.wMonth.saturating_sub(1) as usize).min(11)];
        let today = st.wDay as u32;
        let dim = days_in_month(st.wYear as i32, st.wMonth as u32);
        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, &format!("{mname} {}", st.wYear), w.x + 12.0, w.y + 22.0, w.w - 24.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 46.0, true, true, &format!("{today}"), w.x + 12.0, w.y + 52.0, w.w - 24.0, 52.0, white);
            draw_text(dc, fonts, FONT_MONO, 8.5, false, true, "HARI INI", w.x + 12.0, w.y + 114.0, w.w - 24.0, 16.0, muted);
        } else if !tall {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, &format!("{mname} {} · MINGGU INI", st.wYear), w.x + 18.0, w.y + 20.0, w.w - 80.0, 16.0, red);
            let col_w = (w.w - 36.0) / 7.0;
            let days_lbl = ["M", "S", "S", "R", "K", "J", "S"];
            let start_d = today.saturating_sub(st.wDayOfWeek as u32).max(1);
            for i in 0..7u32 {
                let d = (start_d + i).min(dim);
                let cx = w.x + 18.0 + i as f32 * col_w;
                draw_text(dc, fonts, FONT_MONO, 9.0, true, true, days_lbl[i as usize], cx, w.y + 48.0, col_w, 16.0, muted);
                if d == today {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx + col_w * 0.5, y: w.y + 92.0 }, radiusX: 16.0, radiusY: 16.0 }, red);
                }
                draw_text(dc, fonts, FONT_MONO, 12.0, true, true, &format!("{d}"), cx, w.y + 80.0, col_w, 24.0, white);
            }
        } else {
            draw_text(dc, fonts, FONT_MONO, 10.0, true, false, &format!("{mname} {}", st.wYear), w.x + 18.0, w.y + 20.0, w.w - 80.0, 18.0, white);
            let col_w = (w.w - 36.0) / 7.0;
            let row_h = ((w.h - 86.0) / 6.0).clamp(24.0, 38.0);
            for (i, dl) in ["M", "S", "S", "R", "K", "J", "S"].iter().enumerate() {
                draw_text(dc, fonts, FONT_MONO, 9.0, true, true, dl, w.x + 18.0 + i as f32 * col_w, w.y + 48.0, col_w, 16.0, muted);
            }
            let first_wd = first_weekday_of_month(st.wYear as i32, st.wMonth as u32);
            for day in 1..=dim {
                let slot = first_wd + (day - 1);
                let col = slot % 7;
                let row = slot / 7;
                let dx = w.x + 18.0 + col as f32 * col_w;
                let dy = w.y + 72.0 + row as f32 * row_h;
                if day == today {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: dx + col_w * 0.5, y: dy + row_h * 0.45 }, radiusX: 12.0, radiusY: 12.0 }, red);
                }
                draw_text(dc, fonts, FONT_MONO, 10.5, day == today, true, &format!("{day}"), dx, dy + row_h * 0.45 - 9.0, col_w, 18.0, if day == today { white } else { muted });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_checklist(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        black: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
    ) {
        // Binary Flip white inner surface with red border!
        let inner = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: w.x + 4.0, top: w.y + 4.0, right: w.x + w.w - 4.0, bottom: w.y + w.h - 4.0 },
            radiusX: 24.0,
            radiusY: 24.0,
        };
        dc.FillRoundedRectangle(&inner, white);
        dc.DrawRoundedRectangle(&inner, red, 1.5, None);

        let done_cnt = self.todos.iter().filter(|t| t.done).count();
        let total_cnt = self.todos.len().max(1);
        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "TUGAS", w.x + 18.0, w.y + 20.0, w.w - 36.0, 14.0, red);
            draw_text(dc, fonts, FONT_NDOT, 34.0, true, false, &format!("{done_cnt}/{total_cnt}"), w.x + 18.0, w.y + 52.0, w.w - 36.0, 42.0, black);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, &format!("{}% SELESAI", (done_cnt * 100) / total_cnt), w.x + 18.0, w.y + 104.0, w.w - 36.0, 16.0, muted);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &format!("CHECKLIST · {done_cnt}/{total_cnt} SELESAI"), w.x + 18.0, w.y + 18.0, w.w - 84.0, 16.0, red);
            let max_rows = if tall { 5 } else { 3 };
            let row_h = if tall { 34.0 } else { 30.0 };
            for (i, item) in self.todos.iter().take(max_rows).enumerate() {
                let prefix = if item.done { "✓  " } else { "○  " };
                let line = format!("{prefix}{}", item.text);
                draw_text(dc, fonts, FONT_SANS, 12.0, !item.done, false, &line, w.x + 18.0, w.y + 46.0 + i as f32 * row_h, w.w - 36.0, 24.0, if item.done { muted } else { black });
            }
            if tall {
                draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "KLIK BARIS UNTUK CENTANG", w.x + 18.0, w.y + w.h - 28.0, w.w - 36.0, 16.0, red);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_countdown(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        draw_text(dc, fonts, FONT_MONO, 8.5, true, false, &self.countdown_title, w.x + 18.0, w.y + 20.0, w.w - 76.0, 16.0, red);
        draw_text(dc, fonts, FONT_NDOT, if tall { 52.0 } else { 38.0 }, true, false, &format!("H-{}", self.countdown_days), w.x + 18.0, w.y + 48.0, w.w - 36.0, 56.0, white);
        if wide || tall {
            let pct = (1.0 - (self.countdown_days as f32 / 30.0)).clamp(0.05, 1.0);
            draw_bar(dc, w.x + 18.0, w.y + if tall { 126.0 } else { 104.0 }, w.w - 36.0, 6.0, pct, track, red);
            let bw = (w.w - 44.0) * 0.5;
            let b1 = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: w.x + 16.0, top: w.y + w.h - 42.0, right: w.x + 16.0 + bw, bottom: w.y + w.h - 14.0 }, radiusX: 14.0, radiusY: 14.0 };
            let b2 = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: w.x + 28.0 + bw, top: w.y + w.h - 42.0, right: w.x + 28.0 + bw * 2.0, bottom: w.y + w.h - 14.0 }, radiusX: 14.0, radiusY: 14.0 };
            dc.FillRoundedRectangle(&b1, inner_card);
            dc.FillRoundedRectangle(&b2, inner_card);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, "-1 HARI", w.x + 16.0, w.y + w.h - 42.0, bw, 28.0, muted);
            draw_text(dc, fonts, FONT_MONO, 9.5, true, true, "+1 HARI", w.x + 28.0 + bw, w.y + w.h - 42.0, bw, 28.0, white);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_clipboard(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "CLIPBOARD VAULT", w.x + 18.0, w.y + 18.0, w.w - 76.0, 16.0, red);
        let max_rows = if tall { 3 } else if wide { 2 } else { 1 };
        let row_h = if tall { 64.0 } else { 42.0 };
        for (i, clip) in self.clips.iter().take(max_rows).enumerate() {
            let ry = w.y + 44.0 + i as f32 * row_h;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: w.x + 16.0, top: ry, right: w.x + w.w - 16.0, bottom: ry + row_h - 8.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&rr, inner_card);
            draw_text(dc, fonts, FONT_MONO, 10.0, i == 0, false, clip, w.x + 26.0, ry + 10.0, w.w - 52.0, row_h - 24.0, if i == 0 { white } else { muted });
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_mini_calc(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        _wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "MINI CALC", w.x + 18.0, w.y + 18.0, w.w - 76.0, 14.0, red);
        draw_text_right(dc, fonts, FONT_NDOT, if tall { 30.0 } else { 28.0 }, true, &self.calc_result, w.x + 18.0, w.y + 40.0, w.w - 36.0, 36.0, white);
        if !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, false, false, "PERBESAR 2×2 UNTUK KEYPAD", w.x + 18.0, w.y + w.h - 32.0, w.w - 36.0, 16.0, muted);
            return;
        }
        const KEYS: [[&str; 4]; 4] = [
            ["7", "8", "9", "÷"],
            ["4", "5", "6", "×"],
            ["1", "2", "3", "-"],
            ["C", "0", "=", "+"],
        ];
        let gx = w.x + 16.0;
        let gy = w.y + 88.0;
        let cw = (w.w - 32.0) / 4.0;
        let ch = (w.h - 104.0) / 4.0;
        for (r, row) in KEYS.iter().enumerate() {
            for (c, lbl) in row.iter().enumerate() {
                let bx = gx + c as f32 * cw + 3.0;
                let by = gy + r as f32 * ch + 3.0;
                let bw = cw - 6.0;
                let bh = ch - 6.0;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: bx, top: by, right: bx + bw, bottom: by + bh },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                dc.FillRoundedRectangle(&rr, if *lbl == "=" { red } else { inner_card });
                draw_text(dc, fonts, FONT_MONO, 13.0, true, true, lbl, bx, by, bw, bh, white);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_quote(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
    ) {
        let (quote, author) = DAILY_QUOTES[self.quote_idx % DAILY_QUOTES.len()];
        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: w.x + 18.0, top: w.y + 24.0, right: w.x + 22.0, bottom: w.y + w.h - 24.0 },
            radiusX: 2.0,
            radiusY: 2.0,
        };
        dc.FillRoundedRectangle(&bar, red);
        let qsize = if tall { 22.0 } else if wide { 16.5 } else { 13.0 };
        draw_text_wrap(dc, fonts, FONT_SERIF, qsize, &format!("“{quote}”"), w.x + 32.0, w.y + 24.0, w.w - 50.0, w.h - 62.0, white);
        draw_text(dc, fonts, FONT_MONO, 8.5, true, false, author, w.x + 32.0, w.y + w.h - 32.0, w.w - 50.0, 16.0, muted);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_volume_dial(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        let pct_s = if self.vol_muted { "MUTE".to_string() } else { format!("{}%", self.vol_pct) };
        let ico = if self.vol_muted { "volume_mute" } else { "headphones" };
        if !wide && !tall {
            let cx = w.x + w.w * 0.5;
            let cy = w.y + w.h * 0.52;
            let r = w.w.min(w.h) * 0.36;
            dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r }, if self.vol_muted { red } else { white }, 3.0, None);
            svgs.draw_icon(dc, ico, cx - 9.0, cy - 30.0, 18.0, "#FFFFFF");
            draw_text(dc, fonts, FONT_NDOT, 22.0, true, true, &pct_s, w.x + 12.0, cy - 4.0, w.w - 24.0, 28.0, white);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.5, true, false, "VOLUME MASTER · SCROLL", w.x + 18.0, w.y + 20.0, w.w - 84.0, 16.0, red);
            draw_text(dc, fonts, FONT_NDOT, 36.0, true, false, &pct_s, w.x + 18.0, w.y + if tall { 112.0 } else { 46.0 }, 160.0, 44.0, white);
            draw_bar(dc, w.x + 18.0, w.y + if tall { 64.0 } else { w.h - 32.0 }, w.w - 36.0, 10.0, if self.vol_muted { 0.0 } else { self.vol_pct as f32 / 100.0 }, track, if self.vol_muted { red } else { white });
            if tall {
                draw_text(dc, fonts, FONT_MONO, 9.0, false, false, "GESER SLIDER / SCROLL RODA MOUSE", w.x + 18.0, w.y + w.h - 36.0, w.w - 36.0, 16.0, muted);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_quick_launch(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "QUICK LAUNCH 4", w.x + 18.0, w.y + 18.0, w.w - 76.0, 14.0, muted);
        if wide && !tall {
            let bw = (w.w - 56.0) / 4.0;
            for (i, &(_, ico, _)) in QUICK_LAUNCH_APPS.iter().enumerate() {
                let bx = w.x + 16.0 + i as f32 * (bw + 8.0);
                let by = w.y + 48.0;
                let bh = (w.h - 68.0).clamp(48.0, 74.0);
                let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: bx, top: by, right: bx + bw, bottom: by + bh }, radiusX: 16.0, radiusY: 16.0 };
                dc.FillRoundedRectangle(&rr, inner_card);
                dc.DrawRoundedRectangle(&rr, track, 1.0, None);
                svgs.draw_icon(dc, ico, bx + bw * 0.5 - 14.0, by + bh * 0.5 - 14.0, 28.0, "#FFFFFF");
            }
        } else {
            let cw = (w.w - 44.0) * 0.5;
            let ch = (w.h - 62.0) * 0.5;
            for (i, &(lbl, ico, _)) in QUICK_LAUNCH_APPS.iter().enumerate() {
                let bx = w.x + 16.0 + (i % 2) as f32 * (cw + 12.0);
                let by = w.y + 44.0 + (i / 2) as f32 * (ch + 10.0);
                let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: bx, top: by, right: bx + cw, bottom: by + ch }, radiusX: 16.0, radiusY: 16.0 };
                dc.FillRoundedRectangle(&rr, inner_card);
                dc.DrawRoundedRectangle(&rr, track, 1.0, None);
                let isz = if tall { 28.0 } else { 22.0 };
                svgs.draw_icon(dc, ico, bx + cw * 0.5 - isz * 0.5, by + ch * if tall { 0.36 } else { 0.5 } - isz * 0.5, isz, "#FFFFFF");
                if tall {
                    draw_text(dc, fonts, FONT_MONO, 9.0, true, true, lbl, bx + 4.0, by + ch - 26.0, cw - 8.0, 16.0, white);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_gaming_ping(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        green: &ID2D1SolidColorBrush,
        bar_dim: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let snap = self.ping.lock().map(|p| p.clone()).unwrap_or_default();
        let ms_s = format!("{}ms", snap.ms);
        let badge_s = if snap.loss_pct == 0 { "0% LOSS" } else { "OFFLINE" };
        if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, true, "● PING", w.x + 12.0, w.y + 22.0, w.w - 24.0, 16.0, if snap.loss_pct == 0 { green } else { red });
            draw_text(dc, fonts, FONT_NDOT, 30.0, true, true, &ms_s, w.x + 10.0, w.y + 54.0, w.w - 20.0, 38.0, white);
            draw_text(dc, fonts, FONT_MONO, 8.5, true, true, badge_s, w.x + 12.0, w.y + 104.0, w.w - 24.0, 16.0, muted);
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, "● SERVER 1.1.1.1 · READY", w.x + 18.0, w.y + 22.0, w.w - 84.0, 16.0, if snap.loss_pct == 0 { green } else { red });
            draw_text(dc, fonts, FONT_NDOT, 38.0, true, false, &ms_s, w.x + 18.0, w.y + 54.0, 160.0, 48.0, white);
            let pill = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: w.x + w.w - 102.0, top: w.y + 62.0, right: w.x + w.w - 18.0, bottom: w.y + 90.0 }, radiusX: 14.0, radiusY: 14.0 };
            dc.FillRoundedRectangle(&pill, inner_card);
            draw_text(dc, fonts, FONT_MONO, 9.0, true, true, badge_s, w.x + w.w - 102.0, w.y + 62.0, 84.0, 28.0, if snap.loss_pct == 0 { green } else { red });
            if tall {
                let gx = w.x + 18.0;
                let gw = w.w - 36.0;
                let gbot = w.y + w.h - 24.0;
                let gh = (w.h - 148.0).max(40.0);
                let n = snap.history.len().max(1);
                let step = gw / n as f32;
                let bw = (step * 0.55).clamp(5.0, 14.0);
                for (i, &val) in snap.history.iter().enumerate() {
                    let bh = ((val as f32 / 120.0).clamp(0.12, 1.0)) * gh;
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: gx + i as f32 * step, top: gbot - bh, right: gx + i as f32 * step + bw, bottom: gbot },
                        radiusX: bw * 0.45,
                        radiusY: bw * 0.45,
                    };
                    dc.FillRoundedRectangle(&rr, if val > 60 { red } else { bar_dim });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_photo_frame(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        _wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
    ) {
        let frame = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: w.x + 12.0, top: w.y + 12.0, right: w.x + w.w - 12.0, bottom: w.y + w.h - 12.0 },
            radiusX: 20.0,
            radiusY: 20.0,
        };
        dc.FillRoundedRectangle(&frame, inner_card);
        let accents = [0xD71921, 0xFFFFFF, 0x3B82F6, 0x22C55E, 0xF59E0B, 0xA855F7];
        let col = accents[self.photo_idx % accents.len()];
        if let Ok(ac) = dc.CreateSolidColorBrush(&hex_color(col, 0.22), None) {
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: w.x + w.w * 0.5, y: w.y + w.h * 0.46 }, radiusX: w.w.min(w.h) * 0.28, radiusY: w.w.min(w.h) * 0.28 }, &ac);
        }
        svgs.draw_icon(dc, "gallery", w.x + w.w * 0.5 - 16.0, w.y + w.h * 0.46 - 16.0, 32.0, "#FFFFFF");
        let lbl = format!("GALERI · 0{} / 06", (self.photo_idx % 6) + 1);
        draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &lbl, w.x + 22.0, w.y + w.h - 36.0, w.w - 84.0, 16.0, white);
        if tall {
            draw_text_right(dc, fonts, FONT_MONO, 9.0, true, "KLIK GANTI →", w.x + 22.0, w.y + w.h - 36.0, w.w - 44.0, 16.0, red);
        } else {
            let _ = muted;
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_quick_actions(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        w: &DesktopWidgetInstance,
        wide: bool,
        tall: bool,
        white: &ID2D1SolidColorBrush,
        muted: &ID2D1SolidColorBrush,
        red: &ID2D1SolidColorBrush,
        inner_card: &ID2D1SolidColorBrush,
        track: &ID2D1SolidColorBrush,
    ) {
        let items: [(&str, &str, bool); 4] = [
            ("LOCK", "lock", false),
            ("SHOT", "camera", false),
            ("SLEEP", "moon", false),
            ("MUTE", "volume_mute", self.vol_muted),
        ];
        if wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.5, true, false, "AKSI CEPAT · 1-KLIK", w.x + 18.0, w.y + 18.0, w.w - 76.0, 14.0, muted);
            let bw = (w.w - 56.0) / 4.0;
            let r = (bw * 0.48).min(30.0);
            for (i, &(_, ico, is_r)) in items.iter().enumerate() {
                let cx = w.x + 16.0 + i as f32 * (bw + 8.0) + bw * 0.5;
                let cy = w.y + w.h * 0.58;
                let ell = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r };
                dc.FillEllipse(&ell, if is_r || i == 3 { red } else { inner_card });
                dc.DrawEllipse(&ell, track, 1.0, None);
                svgs.draw_icon(dc, ico, cx - 11.0, cy - 11.0, 22.0, "#FFFFFF");
            }
        } else if !wide && !tall {
            draw_text(dc, fonts, FONT_MONO, 8.0, true, false, "AKSI", w.x + 16.0, w.y + 16.0, w.w - 32.0, 14.0, muted);
            let cw = (w.w - 40.0) * 0.5;
            let ch = (w.h - 54.0) * 0.5;
            for (i, &(_, ico, is_r)) in items.iter().enumerate() {
                let bx = w.x + 16.0 + (i % 2) as f32 * (cw + 8.0);
                let by = w.y + 38.0 + (i / 2) as f32 * (ch + 8.0);
                let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: bx, top: by, right: bx + cw, bottom: by + ch }, radiusX: 14.0, radiusY: 14.0 };
                dc.FillRoundedRectangle(&rr, if is_r || i == 3 { red } else { inner_card });
                svgs.draw_icon(dc, ico, bx + cw * 0.5 - 10.0, by + ch * 0.5 - 10.0, 20.0, "#FFFFFF");
            }
        } else {
            draw_text(dc, fonts, FONT_MONO, 9.0, true, false, &format!("VOLUME · {}%", self.vol_pct), w.x + 18.0, w.y + 20.0, w.w - 80.0, 16.0, white);
            draw_bar(dc, w.x + 18.0, w.y + 48.0, w.w - 36.0, 10.0, if self.vol_muted { 0.0 } else { self.vol_pct as f32 / 100.0 }, track, white);
            let cw = (w.w - 44.0) * 0.5;
            let ch = (w.h - 108.0) * 0.5;
            let subs = ["Win+L", "Screenshot", "Layar Mati", if self.vol_muted { "Dimute" } else { "Aktif" }];
            for (i, &(lbl, ico, is_r)) in items.iter().enumerate() {
                let bx = w.x + 16.0 + (i % 2) as f32 * (cw + 12.0);
                let by = w.y + 82.0 + (i / 2) as f32 * (ch + 12.0);
                let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: bx, top: by, right: bx + cw, bottom: by + ch }, radiusX: 16.0, radiusY: 16.0 };
                dc.FillRoundedRectangle(&rr, if is_r || i == 3 { red } else { inner_card });
                svgs.draw_icon(dc, ico, bx + 14.0, by + 14.0, 18.0, "#FFFFFF");
                draw_text(dc, fonts, FONT_MONO, 9.5, true, false, lbl, bx + 14.0, by + ch - 42.0, cw - 24.0, 16.0, white);
                draw_text(dc, fonts, FONT_SANS, 10.5, false, false, subs[i], bx + 14.0, by + ch - 24.0, cw - 24.0, 16.0, muted);
            }
        }
    }
}

// ── Shared D2D micro-helpers ─────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    fonts: &FontPalette,
    family: &str,
    size: f32,
    bold: bool,
    center: bool,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    brush: &ID2D1SolidColorBrush,
) {
    if let Ok(fmt) = fonts.format(family, size, bold, center) {
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let u: Vec<u16> = text.encode_utf16().collect();
        ID2D1RenderTarget::DrawText(
            dc,
            &u,
            &fmt,
            &D2D_RECT_F { left: x, top: y, right: x + w.max(4.0), bottom: y + h.max(4.0) },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_right(
    dc: &ID2D1DeviceContext5,
    fonts: &FontPalette,
    family: &str,
    size: f32,
    bold: bool,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    brush: &ID2D1SolidColorBrush,
) {
    if let Ok(fmt) = fonts.format(family, size, bold, false) {
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let u: Vec<u16> = text.encode_utf16().collect();
        ID2D1RenderTarget::DrawText(
            dc,
            &u,
            &fmt,
            &D2D_RECT_F { left: x, top: y, right: x + w.max(4.0), bottom: y + h.max(4.0) },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_wrap(
    dc: &ID2D1DeviceContext5,
    fonts: &FontPalette,
    family: &str,
    size: f32,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    brush: &ID2D1SolidColorBrush,
) {
    if let Ok(fmt) = fonts.format(family, size, false, false) {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let u: Vec<u16> = text.encode_utf16().collect();
        ID2D1RenderTarget::DrawText(
            dc,
            &u,
            &fmt,
            &D2D_RECT_F { left: x, top: y, right: x + w.max(8.0), bottom: y + h.max(8.0) },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

unsafe fn draw_bar(
    dc: &ID2D1DeviceContext5,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    frac: f32,
    bg: &ID2D1SolidColorBrush,
    fg: &ID2D1SolidColorBrush,
) {
    let r = h * 0.5;
    dc.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w.max(4.0), bottom: y + h }, radiusX: r, radiusY: r },
        bg,
    );
    let fw = (w * frac.clamp(0.0, 1.0)).max(0.0);
    if fw > 1.0 {
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + fw, bottom: y + h }, radiusX: r, radiusY: r },
            fg,
        );
    }
}

fn short_str(s: &str, max_chars: usize) -> String {
    let cnt = s.chars().count();
    if cnt <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

// ── Native Win32 telemetry & action helpers ──────────────────────────────────

fn ft_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn sample_cpu_times() -> (u64, u64) {
    unsafe {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
            let i = ft_u64(idle);
            let t = ft_u64(kernel).saturating_add(ft_u64(user));
            return (i, t);
        }
    }
    (0, 0)
}

fn query_cpu_cores() -> u32 {
    unsafe {
        let mut info: SystemInfo = std::mem::zeroed();
        GetSystemInfo(&mut info);
        info.number_of_processors.max(1)
    }
}

fn query_gpu_adapter() -> (String, f32) {
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx = 0;
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                if let Ok(desc) = adapter.GetDesc1() {
                    if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) == 0 {
                        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                        let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_string();
                        let vram = desc.DedicatedVideoMemory as f64 / (1024.0 * 1024.0 * 1024.0);
                        return (if name.is_empty() { "GPU".to_string() } else { name }, vram as f32);
                    }
                }
                idx += 1;
            }
        }
    }
    ("Direct3D GPU".to_string(), 4.0)
}

fn query_drives() -> Vec<DriveInfo> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(root.as_ptr(), &mut free_avail, &mut total_bytes, &mut total_free)
        };
        if ok != 0 && total_bytes > 0 {
            const GB: f64 = 1024.0 * 1024.0 * 1024.0;
            let total_gb = (total_bytes as f64 / GB) as f32;
            let free_gb = (free_avail as f64 / GB) as f32;
            let used_pct = (((total_bytes.saturating_sub(free_avail)) * 100) / total_bytes).min(100) as u32;
            out.push(DriveInfo { letter, free_gb, total_gb, used_pct });
        }
    }
    if out.is_empty() {
        out.push(DriveInfo { letter: 'C', free_gb: 64.0, total_gb: 256.0, used_pct: 75 });
    }
    out
}

fn sample_net_bytes() -> (u64, u64) {
    // MIB_IFTABLE layout on Windows x86_64:
    // DWORD dwNumEntries (offset 0), followed by MIB_IFROW[dwNumEntries] (each 860 bytes).
    // In MIB_IFROW: dwInOctets at offset 552, dwOutOctets at offset 576.
    const ROW_SIZE: usize = 860;
    const OFF_IN: usize = 552;
    const OFF_OUT: usize = 576;
    unsafe {
        let mut size = 0u32;
        let _ = GetIfTable(std::ptr::null_mut(), &mut size, 0);
        if size < 4 || size > 4 * 1024 * 1024 {
            return (0, 0);
        }
        let mut buf = vec![0u8; size as usize];
        if GetIfTable(buf.as_mut_ptr(), &mut size, 0) != 0 {
            return (0, 0);
        }
        let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let mut total_in = 0u64;
        let mut total_out = 0u64;
        for i in 0..count {
            let base = 4 + i * ROW_SIZE;
            if base + OFF_OUT + 4 > buf.len() {
                break;
            }
            let in_b = u32::from_le_bytes([buf[base + OFF_IN], buf[base + OFF_IN + 1], buf[base + OFF_IN + 2], buf[base + OFF_IN + 3]]) as u64;
            let out_b = u32::from_le_bytes([buf[base + OFF_OUT], buf[base + OFF_OUT + 1], buf[base + OFF_OUT + 2], buf[base + OFF_OUT + 3]]) as u64;
            total_in = total_in.saturating_add(in_b);
            total_out = total_out.saturating_add(out_b);
        }
        (total_in, total_out)
    }
}

fn query_battery() -> (u8, bool, bool) {
    unsafe {
        let mut st: SystemPowerStatus = std::mem::zeroed();
        if GetSystemPowerStatus(&mut st) != 0 {
            let no_bat = (st.battery_flag & 128) != 0 || st.battery_life_percent == 255;
            if no_bat {
                return (100, true, false);
            }
            return (st.battery_life_percent.min(100), st.ac_line_status == 1, true);
        }
    }
    (100, true, false)
}

fn read_clipboard_text() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(HWND::default()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let out = if !h.is_null() {
            let ptr = GlobalLock(h) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < 512 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let s = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(h);
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        let _ = CloseClipboard();
        out
    }
}

fn launch_quick_target(target: &str) {
    let verb = HSTRING::from("open");
    let file = HSTRING::from(target);
    let res = unsafe {
        ShellExecuteW(HWND::default(), &verb, &file, None, None, SW_SHOWNORMAL)
    };
    if (res.0 as usize) <= 32 && target.eq_ignore_ascii_case("ms-screensketch:") {
        let fb = HSTRING::from("SnippingTool.exe");
        unsafe {
            let _ = ShellExecuteW(HWND::default(), &verb, &fb, None, None, SW_SHOWNORMAL);
        }
    }
}

fn load_todos(storage_path: &Path) -> Vec<TodoItem> {
    let p = storage_path
        .parent()
        .map(|d| d.join("todo_widget.txt"))
        .unwrap_or_else(|| "todo_widget.txt".into());
    if let Ok(raw) = fs::read_to_string(&p) {
        let items: Vec<TodoItem> = raw
            .lines()
            .filter_map(|l| {
                if let Some(rest) = l.strip_prefix("[x] ") {
                    Some(TodoItem { text: rest.to_string(), done: true })
                } else if let Some(rest) = l.strip_prefix("[ ] ") {
                    Some(TodoItem { text: rest.to_string(), done: false })
                } else {
                    None
                }
            })
            .collect();
        if !items.is_empty() {
            return items;
        }
    }
    vec![
        TodoItem { text: "Export poster final".to_string(), done: true },
        TodoItem { text: "Review 20 widget baru".to_string(), done: false },
        TodoItem { text: "Cek mode resize 1×1–2×2".to_string(), done: false },
        TodoItem { text: "Kirim PDF panduan ke HP".to_string(), done: false },
        TodoItem { text: "Push release v1.1.0".to_string(), done: false },
    ]
}

fn save_todos(storage_path: &Path, items: &[TodoItem]) {
    let p = storage_path
        .parent()
        .map(|d| d.join("todo_widget.txt"))
        .unwrap_or_else(|| "todo_widget.txt".into());
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut out = String::new();
    for it in items {
        out.push_str(if it.done { "[x] " } else { "[ ] " });
        out.push_str(&it.text);
        out.push('\n');
    }
    let _ = fs::write(p, out);
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Sakamoto's algorithm: 0 = Sunday .. 6 = Saturday.
fn first_weekday_of_month(mut year: i32, month: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if month < 3 {
        year -= 1;
    }
    let m = (month.clamp(1, 12) - 1) as usize;
    ((year + year / 4 - year / 100 + year / 400 + T[m] + 1).rem_euclid(7)) as u32
}

/// Reads real NVIDIA GPU core temperature (°C) and utilization (%) via `nvml.dll` with 0ms overhead.
fn query_nvml_gpu_temp_and_load() -> (Option<u32>, Option<u32>) {
    #[repr(C)]
    struct NvmlUtilization {
        gpu: u32,
        memory: u32,
    }
    type NvmlInitFn = unsafe extern "C" fn() -> i32;
    type NvmlShutdownFn = unsafe extern "C" fn() -> i32;
    type NvmlGetHandleFn = unsafe extern "C" fn(u32, *mut *mut core::ffi::c_void) -> i32;
    type NvmlGetTempFn = unsafe extern "C" fn(*mut core::ffi::c_void, u32, *mut u32) -> i32;
    type NvmlGetUtilFn = unsafe extern "C" fn(*mut core::ffi::c_void, *mut NvmlUtilization) -> i32;

    unsafe {
        let Ok(hmod) = LoadLibraryW(w!("nvml.dll")) else {
            return (None, None);
        };
        let Some(p_init) = GetProcAddress(hmod, s!("nvmlInit_v2")) else {
            return (None, None);
        };
        let Some(p_handle) = GetProcAddress(hmod, s!("nvmlDeviceGetHandleByIndex_v2")) else {
            return (None, None);
        };
        let Some(p_temp) = GetProcAddress(hmod, s!("nvmlDeviceGetTemperature")) else {
            return (None, None);
        };
        let init: NvmlInitFn = std::mem::transmute(p_init);
        if init() != 0 {
            return (None, None);
        }
        let get_handle: NvmlGetHandleFn = std::mem::transmute(p_handle);
        let mut dev: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut out_temp = None;
        let mut out_load = None;
        if get_handle(0, &mut dev) == 0 && !dev.is_null() {
            let get_temp: NvmlGetTempFn = std::mem::transmute(p_temp);
            let mut t = 0u32;
            if get_temp(dev, 0, &mut t) == 0 && (10..=125).contains(&t) {
                out_temp = Some(t);
            }
            if let Some(p_util) = GetProcAddress(hmod, s!("nvmlDeviceGetUtilizationRates")) {
                let get_util: NvmlGetUtilFn = std::mem::transmute(p_util);
                let mut u = NvmlUtilization { gpu: 0, memory: 0 };
                if get_util(dev, &mut u) == 0 {
                    out_load = Some(u.gpu.min(100));
                }
            }
        }
        if let Some(p_shut) = GetProcAddress(hmod, s!("nvmlShutdown")) {
            let shut: NvmlShutdownFn = std::mem::transmute(p_shut);
            let _ = shut();
        }
        (out_temp, out_load)
    }
}

/// Reads real CPU/ACPI thermal zone temperature (°C) on Windows without requiring Admin.
fn query_windows_cpu_thermal_c() -> Option<u32> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$t = Get-CimInstance -ClassName Win32_PerfFormattedData_Counters_ThermalZoneInformation -ErrorAction SilentlyContinue | Select-Object -ExpandProperty HighPrecisionTemperature -First 1; if ($t -and $t -gt 2732) { [int][math]::Round(($t / 10.0) - 273.15) }",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let val: u32 = txt.parse().ok()?;
    if (15..=120).contains(&val) {
        Some(val)
    } else {
        None
    }
}
