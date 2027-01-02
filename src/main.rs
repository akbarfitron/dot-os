#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use windows::core::{s, w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND,
    LPARAM, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_SHIFT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, DispatchMessageW, EnumWindows, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PeekMessageW,
    PostMessageW, SetForegroundWindow, SetProcessDPIAware, SetWindowPos, ShowWindow,
    TranslateMessage, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, MSG, PM_REMOVE,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use nothing_os::apps::{NothingCalculator, NothingNotes};
use nothing_os::config::{
    default_config_path, load_config_from, save_config_atomic, tr, AppConfig,
};
use nothing_os::gpu::{
    is_fullscreen_game_active, point_hits_desktop_or_hwnd, GpuContext, OverlaySurface,
    SvgIconCache,
};
use nothing_os::input::{GameKeyFallback, HotkeyEvent, KeyboardHookHandle};
use nothing_os::optimizer::{
    apply_tweak, default_backup_path, restore_all_defaults, restore_debloat_defaults, run_debloat,
    ShellGuard, TweakId,
};
use nothing_os::shell::audio::{
    get_master_volume_and_mute, step_master_volume, toggle_master_mute,
};
use nothing_os::shell::tray_apps::is_helper_window;
use nothing_os::updater::{
    check_github_update, download_and_launch_installer, spawn_startup_update_check, UpdateEvent,
    UpdateInfo, CURRENT_VERSION, GITHUB_REPO,
};
use nothing_os::shell::{
    enumerate_switchable_windows, spawn_wa_notification_watcher, AltTabSwitcher,
    BackgroundTrayPopover, ClockPopover, ControlAction, ControlCenter, CustomizeAction,
    CustomizeStudio, DarkGlassDock, DesktopWidgets, DockAction, HiddenAppsAction,
    HiddenAppsOverlay, LockscreenAction, LockscreenOverlay, MenuBarAction, MenuBarState,
    NotchAction, NotchPopover, NotificationEngine, PowerAction, SplitMenuBar, SpotlightAction,
    SpotlightOverlay, StartMenuAction, StartMenuOverlay, Toast, TrayAppsAction, VolumeOsd,
    WindowThumbnailCache,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const std::ffi::c_void,
        b_initial_owner: i32,
        lp_name: PCWSTR,
    ) -> HANDLE;
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd_new_owner: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(u_format: u32, h_mem: HANDLE) -> HANDLE;
    fn GetClipboardData(u_format: u32) -> HANDLE;
    fn CloseClipboard() -> i32;
}

fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    unsafe {
        let handle = CreateMutexW(
            std::ptr::null(),
            1,
            w!("Local\\NothingDesktopOS_SingleInstance_v1"),
        );
        if handle.is_invalid() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

/// Dynamically loads `SetProcessDpiAwarenessContext` from `user32.dll` so older
/// Windows 10 builds fall back safely to `SetProcessDPIAware`.
fn init_dpi_awareness() {
    type SetDpiCtxFn = unsafe extern "system" fn(DPI_AWARENESS_CONTEXT) -> i32;
    unsafe {
        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(proc_addr) = GetProcAddress(user32, s!("SetProcessDpiAwarenessContext")) {
                let func: SetDpiCtxFn = std::mem::transmute(proc_addr);
                if func(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 {
                    return;
                }
            }
        }
        let _ = SetProcessDPIAware();
    }
}

fn error_log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("NothingDesktopOS").join("error.log")
}

fn append_error_log(msg: &str) {
    let path = error_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{msg}");
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        HiddenAppsOverlay::restore_all_emergency();
        ShellGuard::restore_explorer_emergency();
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        append_error_log(&format!("[PANIC] {location}: {info}"));
    }));
}

fn load_svg_icons() -> SvgIconCache {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let adjacent = dir.join("assets").join("icons");
            let cache = SvgIconCache::load_from_dir(&adjacent);
            if cache.count() > 0 {
                return cache;
            }
        }
    }

    for candidate in [
        PathBuf::from(r"F:\NOTHING-OS\assets\icons"),
        PathBuf::from("assets").join("icons"),
    ] {
        let cache = SvgIconCache::load_from_dir(&candidate);
        if cache.count() > 0 {
            return cache;
        }
    }

    SvgIconCache::load_from_dir(&PathBuf::from("assets/icons"))
}

fn screen_dimensions() -> (u32, u32) {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN).max(800) as u32;
        let h = GetSystemMetrics(SM_CYSCREEN).max(600) as u32;
        (w, h)
    }
}

fn logical_dims(phys_w: u32, phys_h: u32, ui_scale: f32) -> (u32, u32) {
    let s = ui_scale.clamp(0.75, 1.50);
    (
        ((phys_w as f32 / s).round() as u32).max(640),
        ((phys_h as f32 / s).round() as u32).max(480),
    )
}

#[allow(clippy::too_many_arguments)]
fn sync_all_logical_sizes(
    screen_w: u32,
    screen_h: u32,
    menubar: &mut SplitMenuBar,
    dock: &mut DarkGlassDock,
    control_center: &mut ControlCenter,
    clock_popover: &mut ClockPopover,
    notch: &mut NotchPopover,
    start_menu: &mut StartMenuOverlay,
    alt_tab: &mut AltTabSwitcher,
    customize: &mut CustomizeStudio,
    hidden_apps: &mut HiddenAppsOverlay,
    tray_apps: &mut BackgroundTrayPopover,
    volume_osd: &mut VolumeOsd,
    widgets: &mut DesktopWidgets,
    calc_app: &mut NothingCalculator,
    notes_app: &mut NothingNotes,
) {
    menubar.set_screen_size(screen_w);
    dock.set_screen_size(screen_w, screen_h);
    control_center.set_screen_size(screen_w);
    clock_popover.set_screen_size(screen_w);
    notch.set_screen_size(screen_w);
    start_menu.set_screen_size(screen_w, screen_h);
    alt_tab.set_screen_size(screen_w, screen_h);
    customize.set_screen_size(screen_w, screen_h);
    hidden_apps.set_screen_size(screen_w);
    tray_apps.set_screen_size(screen_w);
    volume_osd.set_screen_size(screen_w, screen_h);
    widgets.set_screen_size(screen_w, screen_h);
    calc_app.set_screen_size(screen_w, screen_h);
    notes_app.set_screen_size(screen_w, screen_h);
}

fn cursor_pos() -> Option<(f32, f32)> {
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x as f32, pt.y as f32))
        } else {
            None
        }
    }
}

fn local_clock_strings() -> (String, String) {
    let st = unsafe { GetLocalTime() };
    let time_hm = format!("{:02}:{:02}", st.wHour, st.wMinute);
    let dow = match st.wDayOfWeek {
        0 => "SUN",
        1 => "MON",
        2 => "TUE",
        3 => "WED",
        4 => "THU",
        5 => "FRI",
        _ => "SAT",
    };
    let mon = match st.wMonth {
        1 => "JAN",
        2 => "FEB",
        3 => "MAR",
        4 => "APR",
        5 => "MAY",
        6 => "JUN",
        7 => "JUL",
        8 => "AUG",
        9 => "SEP",
        10 => "OCT",
        11 => "NOV",
        _ => "DEC",
    };
    let date_line = format!("{dow} [{:02}] ({mon}) 24\u{00B0}C", st.wDay);
    (time_hm, date_line)
}

fn launch_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return false;
    }
    let op = HSTRING::from("open");
    let file = HSTRING::from(trimmed);
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as usize) > 32 {
        return true;
    }
    // Safe fallback for Snipping Tool (official UWP protocol -> exe alias) & browser targets.
    if trimmed.eq_ignore_ascii_case("ms-screensketch:") {
        let fb = HSTRING::from("SnippingTool.exe");
        let res2 = unsafe {
            ShellExecuteW(
                HWND::default(),
                PCWSTR(op.as_ptr()),
                PCWSTR(fb.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        return (res2.0 as usize) > 32;
    }
    if trimmed.eq_ignore_ascii_case("brave.exe") || trimmed.eq_ignore_ascii_case("chrome.exe") {
        let fb = HSTRING::from("msedge.exe");
        let res2 = unsafe {
            ShellExecuteW(
                HWND::default(),
                PCWSTR(op.as_ptr()),
                PCWSTR(fb.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        return (res2.0 as usize) > 32;
    }
    false
}

fn launch_or_open_native(
    target: &str,
    calc_app: &mut NothingCalculator,
    notes_app: &mut NothingNotes,
    notifications: &mut NotificationEngine,
    fullscreen_game: bool,
) {
    let lower = target.trim().to_lowercase();
    if lower == "explorer.exe" || lower == "files" {
        let _ = launch_target("explorer.exe");
    } else if lower == "calc.exe" || lower == "calculator" {
        notes_app.close();
        calc_app.open_panel();
    } else if lower == "notepad.exe" || lower == "notes" {
        calc_app.close();
        notes_app.open_panel();
    } else if !launch_target(target) {
        notifications.push_toast(
            Toast::system("Aplikasi Tidak Ditemukan", &format!("Tidak terpasang: {target}")),
            fullscreen_game,
        );
    }
}

fn trigger_screen_record_hotkey() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_LWIN, VK_MENU,
    };
    let inputs = [
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, ..Default::default() } } },
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, ..Default::default() } } },
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(b'R' as u16), ..Default::default() } } },
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(b'R' as u16), dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } },
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } },
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn execute_power_action(
    action: PowerAction,
    shell_guard: &mut ShellGuard,
    hidden_apps: &mut HiddenAppsOverlay,
) {
    // Always restore hidden windows & native taskbar cleanly before power state transitions.
    let _ = hidden_apps.restore_all();
    shell_guard.restore_windows_taskbar();
    match action {
        PowerAction::Sleep => unsafe {
            type SetSuspendStateFn = unsafe extern "system" fn(u8, u8, u8) -> u8;
            if let Ok(hmod) = LoadLibraryW(w!("powrprof.dll")) {
                if let Some(proc_addr) = GetProcAddress(hmod, s!("SetSuspendState")) {
                    let func: SetSuspendStateFn = std::mem::transmute(proc_addr);
                    let _ = func(0, 0, 0);
                }
            }
        },
        PowerAction::Restart => {
            let _ = Command::new("shutdown")
                .args(["/r", "/t", "0"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        PowerAction::Shutdown => {
            let _ = Command::new("shutdown")
                .args(["/s", "/t", "0"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

fn resolve_hideable_target_hwnd(fg_now: isize, last_external_fg_hwnd: isize) -> isize {
    if HiddenAppsOverlay::is_hideable_window(fg_now) {
        return fg_now;
    }
    if HiddenAppsOverlay::is_hideable_window(last_external_fg_hwnd) {
        return last_external_fg_hwnd;
    }
    enumerate_switchable_windows()
        .into_iter()
        .find(|w| HiddenAppsOverlay::is_hideable_window(w.hwnd_raw))
        .map(|w| w.hwnd_raw)
        .unwrap_or(0)
}

/// Dock click behavior matching macOS / Windows Taskbar:
/// - If the target window is already the active foreground window (and not minimized), minimize it.
/// - Otherwise restore (if minimized) and reliably raise it to the very top of the Z-order.
fn toggle_dock_window(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        let fg = GetForegroundWindow();
        if fg == hwnd && !IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            return;
        }
    }
    restore_foreground(hwnd_raw);
}

fn close_window_gracefully(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn restore_foreground(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        // Un-minimize first if iconic, otherwise ensure visible.
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        // Standard Win32 shell switcher sequence so a WS_EX_NOACTIVATE overlay can reliably
        // raise & focus minimized or background windows across foreground lock AND Z-order.
        let cur_tid = GetCurrentThreadId();
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(hwnd, None);

        let attached_fg = fg_tid != 0 && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let attached_target = target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, true).as_bool();

        // Brief TOPMOST -> NOTOPMOST promotion forces DWM to place `hwnd` at #1 Z-order
        // above all other normal windows even when called from a non-foreground overlay.
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
        let _ = SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, flags);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}

#[derive(Clone, Copy)]
enum WindowSnapMode {
    LeftHalf,
    RightHalf,
    Maximize,
    Center,
    PrevMonitor,
    NextMonitor,
}

unsafe extern "system" fn collect_monitors_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(HMONITOR, RECT)>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        list.push((hmon, mi.rcWork));
    }
    BOOL(1)
}

fn snap_or_move_window(hwnd_raw: isize, mode: WindowSnapMode) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return;
        }
        let work = mi.rcWork;
        let ww = (work.right - work.left).max(400);
        let wh = (work.bottom - work.top).max(300);

        match mode {
            WindowSnapMode::Maximize => {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                return;
            }
            WindowSnapMode::LeftHalf => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    work.left,
                    work.top,
                    ww / 2,
                    wh,
                    SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            }
            WindowSnapMode::RightHalf => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let half = ww / 2;
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    work.left + half,
                    work.top,
                    ww - half,
                    wh,
                    SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            }
            WindowSnapMode::Center => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let cw = ((ww as f32) * 0.74).round() as i32;
                let ch = ((wh as f32) * 0.80).round() as i32;
                let cx = work.left + (ww - cw) / 2;
                let cy = work.top + (wh - ch) / 2;
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    cx,
                    cy,
                    cw,
                    ch,
                    SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            }
            WindowSnapMode::PrevMonitor | WindowSnapMode::NextMonitor => {
                let mut mons: Vec<(HMONITOR, RECT)> = Vec::new();
                let _ = EnumDisplayMonitors(
                    HDC::default(),
                    None,
                    Some(collect_monitors_proc),
                    LPARAM(&mut mons as *mut Vec<(HMONITOR, RECT)> as isize),
                );
                if mons.len() <= 1 {
                    let fallback = if matches!(mode, WindowSnapMode::PrevMonitor) {
                        WindowSnapMode::LeftHalf
                    } else {
                        WindowSnapMode::RightHalf
                    };
                    snap_or_move_window(hwnd_raw, fallback);
                    return;
                }
                mons.sort_by_key(|(_, r)| (r.left, r.top));
                let cur_idx = mons.iter().position(|(m, _)| *m == hmon).unwrap_or(0);
                let next_idx = if matches!(mode, WindowSnapMode::NextMonitor) {
                    (cur_idx + 1) % mons.len()
                } else {
                    (cur_idx + mons.len() - 1) % mons.len()
                };
                let dst = mons[next_idx].1;
                let dw = (dst.right - dst.left).max(400);
                let dh = (dst.bottom - dst.top).max(300);
                let mut cur = RECT::default();
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let (w, h) = if GetWindowRect(hwnd, &mut cur).is_ok() {
                    (
                        (cur.right - cur.left).clamp(480, dw),
                        (cur.bottom - cur.top).clamp(320, dh),
                    )
                } else {
                    (((dw as f32) * 0.75) as i32, ((dh as f32) * 0.80) as i32)
                };
                let x = dst.left + (dw - w) / 2;
                let y = dst.top + (dh - h) / 2;
                let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, SWP_NOZORDER | SWP_SHOWWINDOW);
            }
        }
    }
}

fn point_in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn window_rect_tuple(hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    if hwnd_raw == 0 {
        return None;
    }
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(HWND(hwnd_raw as *mut std::ffi::c_void), &mut r).is_ok() {
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }
}

struct EnumOccluderCtx {
    self_pid: u32,
    min_desktop_w: i32,
    min_desktop_h: i32,
    out: Vec<(f32, f32, f32, f32)>,
}

unsafe extern "system" fn enum_desktop_occluders_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumOccluderCtx);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 64];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let class_name = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };

    let mut rect = RECT::default();
    let got_dwm = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut rect as *mut RECT).cast(),
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok();
    if !got_dwm && GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;

    // In Windows 10/11, `Win+D` raises `WorkerW` / `Progman` above unminimized app windows.
    // Stopping Z-order enumeration at the desktop surface yields 0 occluders on `Win+D` so
    // all Desktop Widgets reveal immediately while staying strictly behind open app windows!
    if (class_name == "Progman" || class_name == "WorkerW")
        && w >= ctx.min_desktop_w
        && h >= ctx.min_desktop_h
    {
        return BOOL(0);
    }

    if w <= 8 || h <= 8 {
        return BOOL(1);
    }

    if matches!(
        class_name.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "Windows.UI.Core.CoreWindow"
            | "EdgeUiInputTopWndClass"
            | "Xaml_WindowedPopupClass"
            | "XamlExplorerHostIslandWindow"
    ) {
        return BOOL(1);
    }

    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0)) != 0 {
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

    // Real desktop apps always have a non-empty window title; untitled XAML/system host
    // surfaces must never vanish Desktop Widgets on an empty desktop.
    let tlen = GetWindowTextLengthW(hwnd);
    if tlen <= 0 {
        return BOOL(1);
    }
    let title = if tlen < 128 {
        let mut tbuf = [0u16; 128];
        let copied = GetWindowTextW(hwnd, &mut tbuf);
        if copied > 0 {
            String::from_utf16_lossy(&tbuf[..copied as usize])
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    if is_helper_window(&class_name, &title) {
        return BOOL(1);
    }

    ctx.out
        .push((rect.left as f32, rect.top as f32, w as f32, h as f32));
    BOOL(1)
}

/// Collects screen-space rectangles of real visible desktop windows above `WorkerW`/`Progman`
/// in top-to-bottom Z-order so `DesktopWidgets` stay strictly behind open apps (and reveal on `Win+D`).
fn collect_desktop_occluder_rects(screen_w: u32, screen_h: u32) -> Vec<(f32, f32, f32, f32)> {
    let mut ctx = EnumOccluderCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        min_desktop_w: (screen_w as i32 / 2).max(320),
        min_desktop_h: (screen_h as i32 / 2).max(240),
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_desktop_occluders_cb),
            LPARAM(&mut ctx as *mut EnumOccluderCtx as isize),
        );
    }
    ctx.out
}

fn copy_text_to_clipboard(text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;

    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(HWND::default()) == 0 {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);

        let res = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0));
        let _ = CloseClipboard();
        if res.is_invalid() {
            let _ = GlobalFree(hmem);
            return false;
        }
        true
    }
}

fn read_text_from_clipboard() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(HWND::default()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_invalid() || handle.0.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let hmem = HGLOBAL(handle.0);
        let ptr = GlobalLock(hmem) as *const u16;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let mut len = 0usize;
        while len < 16_384 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(hmem);
        let _ = CloseClipboard();
        if text.is_empty() { None } else { Some(text) }
    }
}

#[allow(clippy::too_many_arguments)]
fn close_all_popovers(
    start_menu: &mut StartMenuOverlay,
    control_center: &mut ControlCenter,
    notch: &mut NotchPopover,
    clock_popover: &mut ClockPopover,
    customize: &mut CustomizeStudio,
    spotlight: &mut SpotlightOverlay,
    hidden_apps: &mut HiddenAppsOverlay,
    tray_apps: &mut BackgroundTrayPopover,
    widgets: &mut DesktopWidgets,
    notifications: &mut NotificationEngine,
) {
    start_menu.close();
    control_center.close();
    notch.close();
    clock_popover.close();
    customize.close();
    spotlight.close();
    hidden_apps.close();
    tray_apps.close();
    widgets.close_picker();
    notifications.close_drawer();
}

fn run_smoke_test(cfg: &AppConfig) -> i32 {
    let gpu = match GpuContext::new() {
        Ok(g) => g,
        Err(err) => {
            append_error_log(&format!("[SMOKE] GpuContext init failed: {err}"));
            return 1;
        }
    };
    let svgs = load_svg_icons();
    let (screen_w, screen_h) = screen_dimensions();
    let surface = match OverlaySurface::new(
        &gpu,
        "NothingDesktopOS_SmokeOverlay_v1",
        0,
        0,
        screen_w,
        screen_h,
        true,
    ) {
        Ok(s) => s,
        Err(err) => {
            append_error_log(&format!("[SMOKE] OverlaySurface init failed: {err}"));
            return 2;
        }
    };

    let mut menubar = SplitMenuBar::new(screen_w);
    let mut dock = DarkGlassDock::new_with_taskbar_pins(screen_w, screen_h, cfg);
    let mut control_center = ControlCenter::new(screen_w, cfg);
    let mut notch = NotchPopover::new(screen_w);
    let mut clock_popover = ClockPopover::new(screen_w);
    let mut start_menu = StartMenuOverlay::new(screen_w, screen_h);
    let mut customize = CustomizeStudio::new(screen_w, screen_h, cfg);
    let mut hidden_apps = HiddenAppsOverlay::new(screen_w);
    let mut alt_tab = AltTabSwitcher::new(screen_w, screen_h);
    let mut calc_app = NothingCalculator::new(screen_w, screen_h);
    let mut notes_app = NothingNotes::new(screen_w, screen_h);
    let mut notifications = NotificationEngine::new(cfg.game_mode_whitelist.clone());
    let mut spotlight = SpotlightOverlay::new(cfg);
    let mut lockscreen = LockscreenOverlay::new(cfg.lockscreen_clock);
    let (time_hm, date_line) = local_clock_strings();

    // Open & exercise EVERY panel/popover/app so all render paths are verified in --smoke-test.
    control_center.toggle();
    notch.toggle();
    clock_popover.toggle();
    start_menu.toggle();
    customize.open_panel();
    hidden_apps.toggle();
    calc_app.open_panel();
    notes_app.open_panel();
    notifications.push_toast(Toast::whatsapp("Smoke", "Checking render path"), false);
    notifications.toggle_drawer();
    spotlight.open_search();
    spotlight.type_char('4');
    spotlight.type_char('+');
    spotlight.type_char('2');
    lockscreen.lock();

    let thumbs = WindowThumbnailCache::new();
    let mut volume_osd = VolumeOsd::new(screen_w, screen_h);
    let mut tray_apps = BackgroundTrayPopover::new(screen_w);
    let mut widgets = DesktopWidgets::new(screen_w, screen_h);
    volume_osd.trigger(72, false, "headphones", "Smoke Audio");
    tray_apps.toggle();
    let (audio_icon, audio_label) = notch.active_audio_summary();
    let bar_state = MenuBarState {
        time_text: time_hm.clone(),
        now_playing: Some(audio_label),
        audio_icon,
        unread_notifs: 1,
        hidden_count: 0,
        game_mode: false,
    };

    for frame in 0..8 {
        let dt = 1.0 / 60.0;
        if frame == 4 {
            // Exercise Customize controls view alongside Profil & RAM view + Widget Picker
            customize.active_section = 1;
            widgets.open_picker();
        }
        menubar.step_hover(dt, Some((400.0, 2.0)), true, false);
        dock.step_animation(dt, Some((screen_w as f32 * 0.5, screen_h as f32 - 2.0)), false);
        control_center.step(dt);
        notch.step(dt);
        clock_popover.step(dt);
        start_menu.step(dt);
        customize.step(dt);
        hidden_apps.step(dt);
        tray_apps.step(dt);
        volume_osd.step(dt);
        widgets.step(dt);
        alt_tab.step(dt);
        calc_app.step(dt);
        notes_app.step(dt);
        notifications.step(dt);
        spotlight.step(dt);
        lockscreen.step(dt);

        match surface.begin_draw_scaled(cfg.ui_scale) {
            Ok(dc) => {
                widgets.render(dc, &gpu.fonts, &svgs, &time_hm, &date_line);
                menubar.render(dc, &gpu.fonts, &svgs, &bar_state);
                dock.render(dc, &gpu.fonts, &svgs, &thumbs);
                notch.render(dc, &gpu.fonts, &svgs);
                clock_popover.render(dc, &gpu.fonts, &time_hm, &date_line);
                control_center.render(dc, &gpu.fonts, &svgs);
                hidden_apps.render(dc, &gpu.fonts, &svgs);
                tray_apps.render(dc, &gpu.fonts, &svgs);
                start_menu.render(dc, &gpu.fonts, &svgs);
                customize.render(dc, &gpu.fonts);
                calc_app.render(dc, &gpu.fonts);
                notes_app.render(dc, &gpu.fonts);
                alt_tab.render(dc, &gpu.fonts, &svgs, &thumbs);
                notifications.render_drawer(dc, &gpu.fonts, &svgs, screen_w);
                notifications.render_gaming_top_left(dc, &gpu.fonts, &svgs, screen_w, false);
                volume_osd.render(dc, &gpu.fonts, &svgs, notch.open);
                spotlight.render(dc, &gpu.fonts, &svgs, screen_w, screen_h);
                lockscreen.render(dc, &gpu.fonts, &svgs, screen_w, screen_h, &time_hm, &date_line);
                if let Err(err) = surface.end_draw() {
                    append_error_log(&format!("[SMOKE] end_draw failed: {err}"));
                    return 3;
                }
            }
            Err(err) => {
                append_error_log(&format!("[SMOKE] begin_draw failed: {err}"));
                return 3;
            }
        }
    }

    println!("SMOKE_OK");
    0
}

fn main() {
    init_dpi_awareness();
    install_panic_hook();

    let args: Vec<String> = std::env::args().collect();
    let smoke_test = args.iter().any(|a| a == "--smoke-test");
    let demo_wa = args.iter().any(|a| a == "--demo-wa");

    let cfg_path = default_config_path();
    let mut cfg = load_config_from(&cfg_path);

    if smoke_test {
        let code = run_smoke_test(&cfg);
        std::process::exit(code);
    }

    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };

    let gpu = match GpuContext::new() {
        Ok(g) => g,
        Err(err) => {
            append_error_log(&format!("[INIT] GpuContext failed: {err}"));
            return;
        }
    };
    let (mut phys_w, mut phys_h) = screen_dimensions();
    let mut ui_scale = cfg.ui_scale.clamp(0.75, 1.50);
    let (mut screen_w, mut screen_h) = logical_dims(phys_w, phys_h, ui_scale);

    // Keep overlay height 1px shorter than full monitor height so Windows Shell NEVER classifies
    // DOTS.OS as a fullscreen app (`QUNS_BUSY` / Auto-DND) that suppresses all Windows notifications!
    let overlay_h = phys_h.saturating_sub(1).max(1);
    let mut surface = match OverlaySurface::new(
        &gpu,
        "NothingDesktopOS_Overlay_v1",
        0,
        0,
        phys_w,
        overlay_h,
        true,
    ) {
        Ok(s) => s,
        Err(err) => {
            append_error_log(&format!("[INIT] OverlaySurface failed: {err}"));
            return;
        }
    };

    // Engage ShellGuard IMMEDIATELY (<50ms) BEFORE loading 183 SVG icons & Start Menu shortcuts
    // so the native Windows taskbar disappears instantly on PC boot!
    let mut shell_guard = ShellGuard::new();
    shell_guard.engage_desktop_shell((52.0 * ui_scale).round() as i32, surface.hwnd());

    let svgs = load_svg_icons();

    let mut widget_surface = OverlaySurface::new_desktop_layer(
        &gpu,
        "NothingDesktopOS_WidgetLayer_v1",
        0,
        0,
        phys_w,
        overlay_h,
        true,
    )
    .ok();

    let mut menubar = SplitMenuBar::new(screen_w);
    let mut dock = DarkGlassDock::new_with_taskbar_pins(screen_w, screen_h, &cfg);
    let mut control_center = ControlCenter::new(screen_w, &cfg);
    let mut notch = NotchPopover::new(screen_w);
    notch.set_font_mode(cfg.font_mode);
    notch.lang = cfg.language;
    let mut clock_popover = ClockPopover::new(screen_w);
    let mut start_menu = StartMenuOverlay::new(screen_w, screen_h);
    let mut customize = CustomizeStudio::new(screen_w, screen_h, &cfg);
    let mut hidden_apps = HiddenAppsOverlay::new(screen_w);
    let mut tray_apps = BackgroundTrayPopover::new(screen_w);
    let mut volume_osd = VolumeOsd::new(screen_w, screen_h);
    let mut widgets = DesktopWidgets::new(screen_w, screen_h);
    widgets.lang = cfg.language;
    if widget_surface.is_none() {
        let _ = widgets.set_occluders(&collect_desktop_occluder_rects(screen_w, screen_h));
    }
    customize.widgets_enabled = widgets.enabled;
    let thumbs = WindowThumbnailCache::new();
    let mut alt_tab = AltTabSwitcher::new(screen_w, screen_h);
    let mut calc_app = NothingCalculator::new(screen_w, screen_h);
    let mut notes_app = NothingNotes::new(screen_w, screen_h);
    notes_app.set_font_mode(cfg.font_mode);
    notes_app.lang = cfg.language;
    let mut notifications = NotificationEngine::new(cfg.game_mode_whitelist.clone());
    notifications.lang = cfg.language;
    let mut spotlight = SpotlightOverlay::new(&cfg);
    let mut lockscreen = LockscreenOverlay::new(cfg.lockscreen_clock);

    if demo_wa {
        notifications.push_toast(Toast::whatsapp("Akbar", "Push mid now!"), false);
    }

    let wa_rx = spawn_wa_notification_watcher();
    let (update_tx, update_rx) = std::sync::mpsc::channel::<UpdateEvent>();
    let (debloat_tx, debloat_rx) = std::sync::mpsc::channel::<(String, String)>();
    spawn_startup_update_check(update_tx.clone());
    let mut pending_update: Option<UpdateInfo> = None;
    let (kbd_hook, kbd_rx) = KeyboardHookHandle::spawn();
    let mut game_key_fallback = GameKeyFallback::new();
    let mut last_tick = Instant::now();
    let mut last_topmost_assert = Instant::now();
    let mut last_running_refresh = Instant::now() - Duration::from_secs(5);
    let mut last_fs_check = Instant::now() - Duration::from_secs(1);
    let mut last_clock_refresh = Instant::now() - Duration::from_secs(2);
    let mut last_audio_poll = Instant::now();
    let mut last_audio_state: Option<(u8, bool)> = get_master_volume_and_mute();
    let (mut time_hm, mut date_line) = local_clock_strings();
    let mut last_fg_hwnd: isize = 0;
    let mut last_fg_rect: Option<(i32, i32, i32, i32)> = None;
    let mut fullscreen_game = is_fullscreen_game_active();
    let mut last_external_fg_hwnd: isize = 0;
    let mut last_cursor: Option<(f32, f32)> = None;
    let mut prev_lbutton_down = false;
    let mut running = true;
    let mut dirty = true;
    let mut was_animating = false;
    let mut last_time_hm = time_hm.clone();
    let mut last_fullscreen_game = fullscreen_game;
    let mut last_hover_idx: Option<usize> = None;
    let mut last_toast_count: usize = 0;
    let mut last_held_count: usize = 0;
    let mut last_hidden_count: usize = 0;

    while running {
        let tick_now = Instant::now();
        // Track the user's real active external foreground window, fullscreen detection, and
        // desktop Z-order occluders (only re-enumerates on HWND/rect change -> 0 per-tick churn).
        let fg_now = unsafe { GetForegroundWindow() }.0 as isize;
        if fg_now != last_fg_hwnd {
            last_fg_hwnd = fg_now;
            last_fg_rect = window_rect_tuple(fg_now);
            if HiddenAppsOverlay::is_hideable_window(fg_now) {
                last_external_fg_hwnd = fg_now;
            }
            fullscreen_game = is_fullscreen_game_active();
            last_fs_check = tick_now;
            if let Some(ws) = widget_surface.as_ref() {
                ws.ensure_desktop_zorder();
            } else if !fullscreen_game
                && widgets.set_occluders(&collect_desktop_occluder_rects(screen_w, screen_h))
            {
                dirty = true;
            }
        } else if tick_now.duration_since(last_fs_check) >= Duration::from_millis(250) {
            fullscreen_game = is_fullscreen_game_active();
            last_fs_check = tick_now;
            if let Some(ws) = widget_surface.as_ref() {
                ws.ensure_desktop_zorder();
            } else {
                let cur_rect = window_rect_tuple(fg_now);
                if cur_rect != last_fg_rect {
                    last_fg_rect = cur_rect;
                    if !fullscreen_game
                        && widgets
                            .set_occluders(&collect_desktop_occluder_rects(screen_w, screen_h))
                    {
                        dirty = true;
                    }
                }
            }
        }
        let fullscreen_game_now = fullscreen_game;

        // 1. Drain Win32 window messages & route overlay clicks/hover/wheel/drag
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            if msg.message == WM_QUIT {
                running = false;
                break;
            }
            if msg.message == WM_LBUTTONUP {
                let save_cfg = control_center.active_slider == Some(2)
                    || customize.dragging_opacity
                    || customize.dragging_scale;
                control_center.on_mouse_up();
                notch.on_mouse_up();
                customize.on_mouse_up();
                calc_app.on_mouse_up();
                notes_app.on_mouse_up();
                if widgets.on_mouse_up() {
                    dirty = true;
                }
                if save_cfg {
                    let _ = save_config_atomic(&cfg_path, &cfg);
                }
            }
            if msg.message == WM_MOUSEMOVE {
                let x_phys = (msg.lParam.0 as u32 & 0xFFFF) as i16 as f32;
                let y_phys = ((msg.lParam.0 as u32 >> 16) & 0xFFFF) as i16 as f32;
                let x = x_phys / ui_scale;
                let y = y_phys / ui_scale;
                if control_center.open {
                    let (d, act) = control_center.on_mouse_move(x, y);
                    if d {
                        dirty = true;
                    }
                    match act {
                        ControlAction::SetVolume(pct) => {
                            notch.sync_volume_pct(pct);
                            let muted = pct == 0;
                            if last_audio_state != Some((pct, muted)) {
                                last_audio_state = Some((pct, muted));
                                let (ico, lbl) = notch.active_audio_summary();
                                volume_osd.trigger(pct, muted, ico, &lbl);
                            }
                        }
                        ControlAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            customize.dock_opacity = op;
                        }
                        _ => {}
                    }
                }
                if notch.open {
                    let (d, vol) = notch.on_mouse_move(x, y);
                    if d {
                        dirty = true;
                    }
                    if let Some(pct) = vol {
                        control_center.sync_volume_pct(pct);
                        let muted = pct == 0;
                        if last_audio_state != Some((pct, muted)) {
                            last_audio_state = Some((pct, muted));
                            let (ico, lbl) = notch.active_audio_summary();
                            volume_osd.trigger(pct, muted, ico, &lbl);
                        }
                    }
                }
                if customize.open {
                    let (d, act) = customize.on_mouse_move(x, y);
                    if d {
                        dirty = true;
                    }
                    match act {
                        CustomizeAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            control_center.dock_opacity = op;
                        }
                        CustomizeAction::SetUiScale(sc) => {
                            let clamped = sc.clamp(0.75, 1.50);
                            if (clamped - ui_scale).abs() > 0.001 {
                                ui_scale = clamped;
                                cfg.ui_scale = clamped;
                                let (lw, lh) = logical_dims(phys_w, phys_h, ui_scale);
                                screen_w = lw;
                                screen_h = lh;
                                sync_all_logical_sizes(
                                    screen_w,
                                    screen_h,
                                    &mut menubar,
                                    &mut dock,
                                    &mut control_center,
                                    &mut clock_popover,
                                    &mut notch,
                                    &mut start_menu,
                                    &mut alt_tab,
                                    &mut customize,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut volume_osd,
                                    &mut widgets,
                                    &mut calc_app,
                                    &mut notes_app,
                                );
                                dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
                if calc_app.open && calc_app.on_mouse_move(x, y) {
                    dirty = true;
                }
                if notes_app.open && notes_app.on_mouse_move(x, y) {
                    dirty = true;
                }
                if !fullscreen_game_now && !lockscreen.locked && !alt_tab.open {
                    let covered_by_panel = (calc_app.open && point_in_rect(x, y, calc_app.panel_rect()))
                        || (notes_app.open && point_in_rect(x, y, notes_app.panel_rect()))
                        || (spotlight.open && point_in_rect(x, y, spotlight.modal_rect(screen_w, screen_h)))
                        || (control_center.open && point_in_rect(x, y, control_center.panel_rect()))
                        || (notch.open && point_in_rect(x, y, notch.panel_rect()))
                        || (clock_popover.open && point_in_rect(x, y, clock_popover.panel_rect()))
                        || (start_menu.open && point_in_rect(x, y, start_menu.panel_rect()))
                        || (customize.open && point_in_rect(x, y, customize.panel_rect()))
                        || (hidden_apps.open && point_in_rect(x, y, hidden_apps.panel_rect()))
                        || (tray_apps.open && point_in_rect(x, y, tray_apps.panel_rect()))
                        || (notifications.drawer_open && point_in_rect(x, y, notifications.drawer_rect(screen_w)));
                    let hit_desktop = widget_surface
                        .as_ref()
                        .map(|ws| point_hits_desktop_or_hwnd(x_phys as i32, y_phys as i32, ws.hwnd()))
                        .unwrap_or(true);
                    if widgets.picker_open
                        || widgets.edit_mode
                        || widgets.is_dragging()
                        || (!covered_by_panel && hit_desktop)
                    {
                        if widgets.on_mouse_move(x, y) {
                            dirty = true;
                        }
                    } else if widgets.clear_hover() {
                        dirty = true;
                    }
                }
            }
            if msg.message == WM_MOUSEWHEEL {
                let delta = ((msg.wParam.0 >> 16) as u16) as i16;
                let step = if delta > 0 { -3 } else { 3 };
                let wheel_dir = if delta > 0 { 1i8 } else { -1i8 };
                if spotlight.open {
                    if spotlight.scroll(step, screen_w, screen_h) {
                        dirty = true;
                    }
                } else if notch.open {
                    if let Some((cx_p, cy_p)) = cursor_pos() {
                        if notch.on_mouse_wheel(cx_p / ui_scale, cy_p / ui_scale, wheel_dir) {
                            dirty = true;
                        }
                    }
                } else if widgets.picker_open {
                    if widgets.scroll_picker(if delta > 0 { -1 } else { 1 }) {
                        dirty = true;
                    }
                } else if tray_apps.open {
                    if tray_apps.scroll(step as i32) {
                        dirty = true;
                    }
                } else if notes_app.open {
                    notes_app.scroll(step);
                    dirty = true;
                } else if !fullscreen_game_now && !lockscreen.locked && !alt_tab.open {
                    if let Some((cx_p, cy_p)) = cursor_pos() {
                        if widgets.on_mouse_wheel(cx_p / ui_scale, cy_p / ui_scale, wheel_dir) {
                            dirty = true;
                        }
                    }
                }
            }
            if msg.message == WM_MBUTTONDOWN {
                let x = ((msg.lParam.0 as u32 & 0xFFFF) as i16 as f32) / ui_scale;
                let y = (((msg.lParam.0 as u32 >> 16) & 0xFFFF) as i16 as f32) / ui_scale;
                if let DockAction::LaunchApp(target) = dock.hit_test_middle_click(x, y) {
                    dock.close_context_menu();
                    launch_or_open_native(
                        &target,
                        &mut calc_app,
                        &mut notes_app,
                        &mut notifications,
                        fullscreen_game_now,
                    );
                    dirty = true;
                }
            }
            if msg.message == WM_RBUTTONDOWN {
                let x = ((msg.lParam.0 as u32 & 0xFFFF) as i16 as f32) / ui_scale;
                let y = (((msg.lParam.0 as u32 >> 16) & 0xFFFF) as i16 as f32) / ui_scale;
                if dock.hit_test_right_click(x, y) {
                    dirty = true;
                }
            }
            if msg.message == WM_LBUTTONDOWN {
                dirty = true;
                let x = ((msg.lParam.0 as u32 & 0xFFFF) as i16 as f32) / ui_scale;
                let y = (((msg.lParam.0 as u32 >> 16) & 0xFFFF) as i16 as f32) / ui_scale;

                if lockscreen.locked {
                    match lockscreen.hit_test_click(x, y, screen_w, screen_h) {
                        LockscreenAction::CycleClockStyle => {
                            cfg.lockscreen_clock = lockscreen.clock_style;
                            customize.lock_clock_style = lockscreen.clock_style;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        LockscreenAction::OpenNotes => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            calc_app.close();
                            notes_app.open_panel();
                        }
                        LockscreenAction::OpenGallery => {
                            let _ = launch_target("ms-photos:");
                        }
                        LockscreenAction::Unlock | LockscreenAction::None => {}
                    }
                } else if alt_tab.open {
                    let _ = alt_tab.hit_test_click(x, y);
                    kbd_hook.set_alt_tab_active(alt_tab.open);
                } else if calc_app.open && point_in_rect(x, y, calc_app.panel_rect()) {
                    let _ = calc_app.hit_test_click(x, y);
                } else if notes_app.open && point_in_rect(x, y, notes_app.panel_rect()) {
                    let _ = notes_app.hit_test_click(x, y);
                } else if spotlight.open
                    && point_in_rect(x, y, spotlight.modal_rect(screen_w, screen_h))
                {
                    match spotlight.hit_test_click(x, y, screen_w, screen_h) {
                        SpotlightAction::Launch(target) => {
                            spotlight.close();
                            launch_or_open_native(
                                &target,
                                &mut calc_app,
                                &mut notes_app,
                                &mut notifications,
                                fullscreen_game_now,
                            );
                        }
                        SpotlightAction::CopyMath(val) => {
                            if copy_text_to_clipboard(&val) {
                                notifications.push_toast(
                                    Toast::system("Disalin ke Clipboard", &val),
                                    fullscreen_game_now,
                                );
                            }
                        }
                        SpotlightAction::KeepOpen | SpotlightAction::None => {}
                    }
                } else if customize.open && point_in_rect(x, y, customize.panel_rect()) {
                    match customize.hit_test_click(x, y) {
                        CustomizeAction::SetIconVariant(v) => {
                            dock.icon_variant = v;
                            cfg.icon_variant = v;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        CustomizeAction::SetFontMode(fm) => {
                            cfg.font_mode = fm;
                            notch.set_font_mode(fm);
                            notes_app.set_font_mode(fm);
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        CustomizeAction::SetLockClockStyle(st) => {
                            cfg.lockscreen_clock = st;
                            lockscreen.clock_style = st;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        CustomizeAction::SetLanguage(lang) => {
                            cfg.language = lang;
                            notch.lang = lang;
                            widgets.lang = lang;
                            dock.lang = lang;
                            notifications.lang = lang;
                            notes_app.lang = lang;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                            notifications.push_toast(
                                Toast::system(
                                    tr(lang, "Bahasa Sistem", "System Language"),
                                    tr(
                                        lang,
                                        "Berhasil diubah ke Bahasa Indonesia.",
                                        "Switched to English.",
                                    ),
                                ),
                                fullscreen_game_now,
                            );
                        }
                        CustomizeAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            control_center.dock_opacity = op;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        CustomizeAction::SetUiScale(sc) => {
                            let clamped = sc.clamp(0.75, 1.50);
                            ui_scale = clamped;
                            cfg.ui_scale = clamped;
                            let (lw, lh) = logical_dims(phys_w, phys_h, ui_scale);
                            screen_w = lw;
                            screen_h = lh;
                            sync_all_logical_sizes(
                                screen_w,
                                screen_h,
                                &mut menubar,
                                &mut dock,
                                &mut control_center,
                                &mut clock_popover,
                                &mut notch,
                                &mut start_menu,
                                &mut alt_tab,
                                &mut customize,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut volume_osd,
                                &mut widgets,
                                &mut calc_app,
                                &mut notes_app,
                            );
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        CustomizeAction::ApplyAtlasTweaks => {
                            let bp = default_backup_path();
                            let mut applied_cnt = 0usize;
                            for id in [
                                TweakId::DisableWidgetsWebView2,
                                TweakId::DisableCopilot,
                                TweakId::DisableBackgroundApps,
                            ] {
                                if apply_tweak(id, &bp).applied {
                                    applied_cnt += 1;
                                }
                            }
                            customize.status_line = format!(
                                "Selesai: {applied_cnt}/3 tweak RAM aktif (backup aman)."
                            );
                            notifications.push_toast(
                                Toast::system("Optimizer Atlas", &customize.status_line),
                                fullscreen_game_now,
                            );
                        }
                        CustomizeAction::RestoreWindowsDefaults => {
                            let results = restore_all_defaults(&default_backup_path());
                            let ok_cnt = results.iter().filter(|r| r.applied).count();
                            customize.status_line = format!(
                                "Dipulihkan: {ok_cnt}/{} pengaturan Windows default.",
                                results.len()
                            );
                            notifications.push_toast(
                                Toast::system("Restore Default", &customize.status_line),
                                fullscreen_game_now,
                            );
                        }
                        CustomizeAction::ApplySingleTweak(id) => {
                            let res = apply_tweak(id, &default_backup_path());
                            customize.status_line = res.message.clone();
                            notifications.push_toast(
                                Toast::system("Optimizer", &res.message),
                                fullscreen_game_now,
                            );
                        }
                        CustomizeAction::RunDebloat(sel) => {
                            let tx = debloat_tx.clone();
                            let bkp = default_backup_path();
                            let lang = cfg.language;
                            std::thread::spawn(move || {
                                let sum = run_debloat(sel, &bkp);
                                let msg = if lang == nothing_os::config::Language::Id {
                                    sum.message_id
                                } else {
                                    sum.message_en
                                };
                                let _ = tx.send(("Windows Debloat".to_string(), msg));
                            });
                        }
                        CustomizeAction::RestoreDebloatDefaults => {
                            let tx = debloat_tx.clone();
                            let bkp = default_backup_path();
                            let lang = cfg.language;
                            std::thread::spawn(move || {
                                let (svcs, tweaks) = restore_debloat_defaults(&bkp);
                                let msg = if lang == nothing_os::config::Language::Id {
                                    format!(
                                        "Dipulihkan: {svcs} service & {tweaks} tweak kembali ke default."
                                    )
                                } else {
                                    format!(
                                        "Restored: {svcs} services & {tweaks} tweaks back to defaults."
                                    )
                                };
                                let _ = tx.send(("Restore Debloat".to_string(), msg));
                            });
                        }
                        CustomizeAction::OpenWidgetPicker => {
                            customize.close();
                            widgets.open_picker();
                        }
                        CustomizeAction::ToggleDesktopWidgets => {
                            let en = widgets.toggle_enabled();
                            customize.widgets_enabled = en;
                            notifications.push_toast(
                                Toast::system(
                                    "Widget Desktop",
                                    if en {
                                        "Widget Desktop aktif · Seret untuk atur posisi."
                                    } else {
                                        "Widget Desktop disembunyikan."
                                    },
                                ),
                                fullscreen_game_now,
                            );
                        }
                        CustomizeAction::CheckOrInstallUpdate => {
                            if !customize.update_busy {
                                customize.update_busy = true;
                                let tx = update_tx.clone();
                                if let Some(info) = pending_update.clone() {
                                    customize.status_line =
                                        format!("Mengunduh installer {}...", info.tag);
                                    std::thread::spawn(move || {
                                        if download_and_launch_installer(&info.download_url) {
                                            let _ = tx.send(UpdateEvent::DownloadedAndLaunched(
                                                info.tag,
                                            ));
                                        } else {
                                            let _ = tx.send(UpdateEvent::DownloadFailed(
                                                info.release_url,
                                            ));
                                        }
                                    });
                                } else {
                                    customize.status_line =
                                        "Mengecek pembaruan dari GitHub...".to_string();
                                    std::thread::spawn(move || {
                                        let ev = match check_github_update(
                                            GITHUB_REPO,
                                            CURRENT_VERSION,
                                        ) {
                                            Ok(Some(info)) => UpdateEvent::Available(info),
                                            Ok(None) => UpdateEvent::UpToDate,
                                            Err(()) => UpdateEvent::CheckFailed,
                                        };
                                        let _ = tx.send(ev);
                                    });
                                }
                            }
                        }
                        CustomizeAction::None => {}
                    }
                } else if !fullscreen_game_now && widgets.picker_open {
                    let _ = widgets.on_mouse_down(x, y);
                } else if start_menu.open && point_in_rect(x, y, start_menu.panel_rect()) {
                    match start_menu.hit_test_click(x, y) {
                        StartMenuAction::Launch(target) => {
                            start_menu.close();
                            if target == "lock" {
                                lockscreen.lock();
                            } else {
                                launch_or_open_native(
                                    &target,
                                    &mut calc_app,
                                    &mut notes_app,
                                    &mut notifications,
                                    fullscreen_game_now,
                                );
                            }
                        }
                        StartMenuAction::OpenCustomize => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            customize.open_panel();
                        }
                        StartMenuAction::LockScreen => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            lockscreen.lock();
                        }
                        StartMenuAction::OpenSpotlight => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            spotlight.open_search();
                        }
                        StartMenuAction::None => {}
                    }
                } else if notch.open && point_in_rect(x, y, notch.panel_rect()) {
                    match notch.hit_test_click(x, y) {
                        NotchAction::VolumeChanged(pct) => {
                            control_center.sync_volume_pct(pct);
                            let muted = pct == 0;
                            last_audio_state = Some((pct, muted));
                            let (ico, lbl) = notch.active_audio_summary();
                            volume_osd.trigger(pct, muted, ico, &lbl);
                        }
                        NotchAction::OpenSoundRecorder => {
                            notch.close();
                            if !launch_target("ms-callrecording:") {
                                notifications.push_toast(
                                    Toast::system("Sound Recorder", "Aplikasi Rekam Suara tidak ditemukan."),
                                    fullscreen_game_now,
                                );
                            }
                        }
                        NotchAction::TakeScreenshot => {
                            notch.close();
                            let _ = launch_target("ms-screensketch:");
                        }
                        NotchAction::StartScreenRecord => {
                            notch.close();
                            trigger_screen_record_hotkey();
                        }
                        NotchAction::Power(pa) => {
                            notch.close();
                            execute_power_action(pa, &mut shell_guard, &mut hidden_apps);
                        }
                        NotchAction::Consumed | NotchAction::Outside => {}
                    }
                } else if clock_popover.open && point_in_rect(x, y, clock_popover.panel_rect()) {
                    if clock_popover.hit_test_month_nav(x, y) {
                        dirty = true;
                    } else if clock_popover.hit_test_demo_wa(x, y) {
                        clock_popover.close();
                        notifications.push_toast(
                            Toast::whatsapp(
                                "Akbar (Tes WA)",
                                "Push mid sekarang! Tekan Alt+R untuk balas.",
                            ),
                            false,
                        );
                    }
                } else if tray_apps.open && point_in_rect(x, y, tray_apps.panel_rect()) {
                    match tray_apps.hit_test_click(x, y) {
                        TrayAppsAction::Focused(nm) => {
                            notifications.push_toast(Toast::system("Dibuka", &nm), fullscreen_game_now);
                        }
                        TrayAppsAction::LaunchTarget(nm, target) => {
                            if launch_target(&target) {
                                notifications.push_toast(Toast::system("Dibuka", &nm), fullscreen_game_now);
                            } else {
                                notifications.push_toast(
                                    Toast::system("Background Tray", &format!("{nm} berjalan di latar belakang")),
                                    fullscreen_game_now,
                                );
                            }
                        }
                        TrayAppsAction::Terminated(nm) => {
                            notifications.push_toast(Toast::system("Background Ditutup", &nm), fullscreen_game_now);
                        }
                        TrayAppsAction::None => {}
                    }
                } else if control_center.open && point_in_rect(x, y, control_center.panel_rect()) {
                    match control_center.hit_test_click(x, y) {
                        ControlAction::SetVolume(pct) => {
                            notch.sync_volume_pct(pct);
                            let muted = pct == 0;
                            last_audio_state = Some((pct, muted));
                            let (ico, lbl) = notch.active_audio_summary();
                            volume_osd.trigger(pct, muted, ico, &lbl);
                        }
                        ControlAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            customize.dock_opacity = op;
                            let _ = save_config_atomic(&cfg_path, &cfg);
                        }
                        ControlAction::TriggerOptimizer(id) => {
                            let res = apply_tweak(id, &default_backup_path());
                            notifications.push_toast(
                                Toast::system("Optimizer", &res.message),
                                fullscreen_game_now,
                            );
                        }
                        ControlAction::LockScreen => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            lockscreen.lock();
                        }
                        ControlAction::OpenSettings => {
                            close_all_popovers(
                                &mut start_menu,
                                &mut control_center,
                                &mut notch,
                                &mut clock_popover,
                                &mut customize,
                                &mut spotlight,
                                &mut hidden_apps,
                                &mut tray_apps,
                                &mut widgets,
                                &mut notifications,
                            );
                            customize.open_panel();
                        }
                        _ => {}
                    }
                } else if hidden_apps.open && point_in_rect(x, y, hidden_apps.panel_rect()) {
                    match hidden_apps.hit_test_click(x, y) {
                        HiddenAppsAction::HideActiveRequested => {
                            let target_hwnd =
                                resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                            if let Some(title) = hidden_apps.hide_window(target_hwnd) {
                                if last_external_fg_hwnd == target_hwnd {
                                    last_external_fg_hwnd = 0;
                                }
                                notifications.push_toast(
                                    Toast::system("App Disembunyikan", &title),
                                    fullscreen_game_now,
                                );
                            } else {
                                notifications.push_toast(
                                    Toast::system("Hide App", "Tidak ada jendela aktif untuk disembunyikan."),
                                    fullscreen_game_now,
                                );
                            }
                        }
                        HiddenAppsAction::RestoredOne(title) => {
                            notifications.push_toast(
                                Toast::system("App Ditampilkan", &title),
                                fullscreen_game_now,
                            );
                        }
                        HiddenAppsAction::RestoredAll(n) => {
                            if n > 0 {
                                notifications.push_toast(
                                    Toast::system("Restore Semua", &format!("{n} jendela ditampilkan kembali.")),
                                    fullscreen_game_now,
                                );
                            }
                        }
                        HiddenAppsAction::Consumed | HiddenAppsAction::Outside => {}
                    }
                } else if notifications.drawer_open
                    && point_in_rect(x, y, notifications.drawer_rect(screen_w))
                {
                    let _ = notifications.hit_test_drawer_click(x, y, screen_w);
                } else {
                    // Click is OUTSIDE any open panel/app -> check Menu Bar & Dock first for 1-click response!
                    let bar_action = if !fullscreen_game_now && menubar.is_visible() {
                        menubar.hit_test(x, y)
                    } else {
                        MenuBarAction::None
                    };
                    if bar_action != MenuBarAction::None {
                        match bar_action {
                            MenuBarAction::OpenStartMenu => {
                                let was_open = start_menu.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    start_menu.toggle();
                                }
                            }
                            MenuBarAction::HideActiveApp => {
                                let was_open = tray_apps.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    tray_apps.toggle();
                                }
                            }
                            MenuBarAction::ToggleHiddenApps => {
                                let was_open = hidden_apps.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    hidden_apps.toggle();
                                }
                            }
                            MenuBarAction::ToggleNotch => {
                                let was_open = notch.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    notch.toggle();
                                }
                            }
                            MenuBarAction::ToggleControlCenter => {
                                let was_open = control_center.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    control_center.toggle();
                                }
                            }
                            MenuBarAction::ToggleClockPopover => {
                                let was_open = clock_popover.open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    clock_popover.toggle();
                                }
                            }
                            MenuBarAction::ToggleNotifications => {
                                let was_open = notifications.drawer_open;
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if !was_open {
                                    notifications.toggle_drawer();
                                }
                            }
                            MenuBarAction::OpenSpotlight => {
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                spotlight.open_search();
                            }
                            MenuBarAction::Quit => running = false,
                            MenuBarAction::None => {}
                        }
                    } else {
                        let shift_held = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 };
                        match dock.hit_test_with_mods(x, y, shift_held) {
                            DockAction::LaunchApp(target) => {
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                if target == "nothing:calendar" {
                                    clock_popover.toggle();
                                } else if target == "nothing:customize" {
                                    customize.open_panel();
                                } else {
                                    launch_or_open_native(
                                        &target,
                                        &mut calc_app,
                                        &mut notes_app,
                                        &mut notifications,
                                        fullscreen_game_now,
                                    );
                                }
                            }
                            DockAction::FocusWindow(hwnd_raw) => {
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                toggle_dock_window(hwnd_raw);
                            }
                            DockAction::CloseWindow(hwnd_raw) => {
                                close_window_gracefully(hwnd_raw);
                                last_running_refresh = Instant::now() - Duration::from_secs(5);
                            }
                            DockAction::CloseAllWindows(hwnds) => {
                                for h in hwnds {
                                    close_window_gracefully(h);
                                }
                                last_running_refresh = Instant::now() - Duration::from_secs(5);
                            }
                            _ => {
                                // Clean outside-click dismissal of all open popovers & native apps,
                                // then let desktop widgets handle drag/resize/remove/media clicks cleanly.
                                dock.close_context_menu();
                                close_all_popovers(
                                    &mut start_menu,
                                    &mut control_center,
                                    &mut notch,
                                    &mut clock_popover,
                                    &mut customize,
                                    &mut spotlight,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut widgets,
                                    &mut notifications,
                                );
                                calc_app.close();
                                notes_app.close();
                                if !fullscreen_game_now {
                                    let _ = widgets.on_mouse_down(x, y);
                                }
                            }
                        }
                    }
                }
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !running {
            break;
        }

        // 2. Drain dedicated WH_KEYBOARD_LL hotkey events (+ read-only GetAsyncKeyState fallback
        // when a fullscreen anti-cheat game like VALORANT suppresses WH_KEYBOARD_LL).
        let mut pending_hotkeys: Vec<HotkeyEvent> = Vec::new();
        while let Ok(ev) = kbd_rx.try_recv() {
            pending_hotkeys.push(ev);
        }
        if fullscreen_game_now {
            pending_hotkeys.extend(game_key_fallback.poll(alt_tab.open));
        } else {
            game_key_fallback.reset();
        }
        for ev in pending_hotkeys {
            dirty = true;
            match ev {
                HotkeyEvent::EmergencyRestoreExplorer => {
                    let restored = hidden_apps.restore_all();
                    shell_guard.restore_windows_taskbar();
                    ShellGuard::restore_explorer_emergency();
                    notifications.push_toast(
                        Toast::system(
                            "Explorer Restored",
                            &format!("Taskbar & {restored} hidden app(s) restored safely."),
                        ),
                        false,
                    );
                }
                HotkeyEvent::HideActiveApp => {
                    let target_hwnd = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    if let Some(title) = hidden_apps.hide_window(target_hwnd) {
                        if last_external_fg_hwnd == target_hwnd {
                            last_external_fg_hwnd = 0;
                        }
                        notifications.push_toast(
                            Toast::system("App Disembunyikan (Tetap Jalan)", &title),
                            fullscreen_game_now,
                        );
                    } else {
                        notifications.push_toast(
                            Toast::system("Hide App", "Tidak ada jendela aktif untuk disembunyikan."),
                            fullscreen_game_now,
                        );
                    }
                }
                HotkeyEvent::DemoWhatsApp => {
                    notifications.push_toast(
                        Toast::whatsapp(
                            "Akbar (Tes WA)",
                            "Push mid sekarang! Tekan Alt+R untuk balas.",
                        ),
                        false,
                    );
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabNext => {
                    alt_tab.open_and_step(false);
                    kbd_hook.set_alt_tab_active(alt_tab.open);
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabPrev => {
                    alt_tab.open_and_step(true);
                    kbd_hook.set_alt_tab_active(alt_tab.open);
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabCommit => {
                    alt_tab.commit();
                    kbd_hook.set_alt_tab_active(alt_tab.open);
                }
                HotkeyEvent::AltTabCloseSelected => {
                    alt_tab.close_selected_window();
                    kbd_hook.set_alt_tab_active(alt_tab.open);
                }
                HotkeyEvent::GamingReplyToggle => {
                    if notifications.reply_open {
                        let prev = notifications.cancel_gaming_reply();
                        restore_foreground(prev);
                        surface.set_click_through(true);
                    } else {
                        if notifications.active_toasts.is_empty() && demo_wa {
                            notifications.push_toast(
                                Toast::whatsapp("Akbar", "Push mid now!"),
                                false,
                            );
                        }
                        let fg = unsafe { GetForegroundWindow() };
                        if notifications.open_gaming_reply(fg.0 as isize) {
                            surface.set_click_through(false);
                        }
                    }
                }
                HotkeyEvent::OpenSpotlight => {
                    let was_open = spotlight.open;
                    close_all_popovers(
                        &mut start_menu,
                        &mut control_center,
                        &mut notch,
                        &mut clock_popover,
                        &mut customize,
                        &mut spotlight,
                        &mut hidden_apps,
                        &mut tray_apps,
                        &mut widgets,
                        &mut notifications,
                    );
                    if !was_open {
                        spotlight.open_search();
                        surface.ensure_topmost();
                    }
                }
                HotkeyEvent::OpenAppLibrary => {
                    let was_open = start_menu.open;
                    close_all_popovers(
                        &mut start_menu,
                        &mut control_center,
                        &mut notch,
                        &mut clock_popover,
                        &mut customize,
                        &mut spotlight,
                        &mut hidden_apps,
                        &mut tray_apps,
                        &mut widgets,
                        &mut notifications,
                    );
                    if !was_open {
                        start_menu.toggle();
                        surface.ensure_topmost();
                    }
                }
                HotkeyEvent::OpenCustomize => {
                    let was_open = customize.open;
                    close_all_popovers(
                        &mut start_menu,
                        &mut control_center,
                        &mut notch,
                        &mut clock_popover,
                        &mut customize,
                        &mut spotlight,
                        &mut hidden_apps,
                        &mut tray_apps,
                        &mut widgets,
                        &mut notifications,
                    );
                    if !was_open {
                        customize.open_panel();
                    }
                }
                HotkeyEvent::LockScreen => {
                    if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    } else {
                        close_all_popovers(
                            &mut start_menu,
                            &mut control_center,
                            &mut notch,
                            &mut clock_popover,
                            &mut customize,
                            &mut spotlight,
                            &mut hidden_apps,
                            &mut tray_apps,
                            &mut widgets,
                            &mut notifications,
                        );
                        lockscreen.lock();
                    }
                }
                HotkeyEvent::ToggleControlCenter => {
                    let was_open = control_center.open;
                    close_all_popovers(
                        &mut start_menu,
                        &mut control_center,
                        &mut notch,
                        &mut clock_popover,
                        &mut customize,
                        &mut spotlight,
                        &mut hidden_apps,
                        &mut tray_apps,
                        &mut widgets,
                        &mut notifications,
                    );
                    if !was_open {
                        control_center.toggle();
                    }
                }
                HotkeyEvent::VolumeUp => {
                    let (pct, muted) = step_master_volume(2);
                    last_audio_state = Some((pct, muted));
                    notch.sync_volume_pct(pct);
                    control_center.sync_volume_pct(pct);
                    let (ico, lbl) = notch.active_audio_summary();
                    volume_osd.trigger(pct, muted, ico, &lbl);
                    surface.ensure_topmost();
                }
                HotkeyEvent::VolumeDown => {
                    let (pct, muted) = step_master_volume(-2);
                    last_audio_state = Some((pct, muted));
                    notch.sync_volume_pct(pct);
                    control_center.sync_volume_pct(pct);
                    let (ico, lbl) = notch.active_audio_summary();
                    volume_osd.trigger(pct, muted, ico, &lbl);
                    surface.ensure_topmost();
                }
                HotkeyEvent::VolumeMute => {
                    let (pct, muted) = toggle_master_mute();
                    last_audio_state = Some((pct, muted));
                    let (ico, lbl) = notch.active_audio_summary();
                    volume_osd.trigger(pct, muted, ico, &lbl);
                    surface.ensure_topmost();
                }
                HotkeyEvent::SnapWindowLeft => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::LeftHalf);
                }
                HotkeyEvent::SnapWindowRight => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::RightHalf);
                }
                HotkeyEvent::SnapWindowUp => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::Maximize);
                }
                HotkeyEvent::SnapWindowDown => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::Center);
                }
                HotkeyEvent::MoveWindowPrevMonitor => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::PrevMonitor);
                }
                HotkeyEvent::MoveWindowNextMonitor => {
                    let target = resolve_hideable_target_hwnd(fg_now, last_external_fg_hwnd);
                    snap_or_move_window(target, WindowSnapMode::NextMonitor);
                }
                HotkeyEvent::Quit => {
                    running = false;
                }
                HotkeyEvent::KeyChar(ch) => {
                    if notifications.reply_open {
                        notifications.type_char(ch);
                    } else if start_menu.open {
                        start_menu.close();
                        spotlight.open_search();
                        spotlight.type_char(ch);
                    } else if spotlight.open {
                        spotlight.type_char(ch);
                    } else if notes_app.open {
                        notes_app.type_char(ch);
                    } else if calc_app.open {
                        calc_app.type_char(ch);
                    } else if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    }
                }
                HotkeyEvent::KeyBackspace => {
                    if notifications.reply_open {
                        notifications.backspace();
                    } else if spotlight.open {
                        spotlight.backspace();
                    } else if notes_app.open {
                        notes_app.backspace();
                    } else if calc_app.open {
                        calc_app.press_key("⌫");
                    }
                }
                HotkeyEvent::KeyDelete => {
                    if spotlight.open {
                        spotlight.delete();
                    } else if notes_app.open {
                        notes_app.delete_forward();
                    }
                }
                HotkeyEvent::KeySelectAll => {
                    if spotlight.open {
                        spotlight.select_all();
                    } else if notes_app.open {
                        notes_app.select_all();
                    }
                }
                HotkeyEvent::KeyCopy => {
                    if spotlight.open {
                        if let Some(val) = spotlight.copy_value() {
                            if copy_text_to_clipboard(&val) {
                                notifications.push_toast(
                                    Toast::system("Disalin ke Clipboard", &val),
                                    fullscreen_game_now,
                                );
                            }
                        }
                    } else if calc_app.open {
                        let val = calc_app.copy_value();
                        if !val.is_empty() {
                            let _ = copy_text_to_clipboard(&val);
                        }
                    } else if notes_app.open {
                        let val = notes_app.copy_all();
                        if !val.is_empty() {
                            let _ = copy_text_to_clipboard(&val);
                        }
                    }
                }
                HotkeyEvent::KeyPaste => {
                    if let Some(clip) = read_text_from_clipboard() {
                        if notes_app.open {
                            notes_app.paste_text(&clip);
                        } else if calc_app.open {
                            calc_app.paste_text(&clip);
                        } else if spotlight.open {
                            for ch in clip.chars().take(64) {
                                if !ch.is_control() {
                                    spotlight.type_char(ch);
                                }
                            }
                        } else if notifications.reply_open {
                            for ch in clip.chars().take(120) {
                                if !ch.is_control() {
                                    notifications.type_char(ch);
                                }
                            }
                        }
                    }
                }
                HotkeyEvent::KeyUndo => {
                    if notes_app.open {
                        notes_app.undo();
                    }
                }
                HotkeyEvent::KeySave => {
                    if notes_app.open {
                        notes_app.save_shortcut();
                    }
                }
                HotkeyEvent::KeyUp => {
                    if spotlight.open {
                        spotlight.select_prev();
                    }
                }
                HotkeyEvent::KeyDown => {
                    if spotlight.open {
                        spotlight.select_next();
                    }
                }
                HotkeyEvent::KeyLeft => {
                    if notes_app.open {
                        notes_app.move_left();
                    }
                }
                HotkeyEvent::KeyRight => {
                    if notes_app.open {
                        notes_app.move_right();
                    }
                }
                HotkeyEvent::KeyHome => {
                    if notes_app.open {
                        notes_app.move_home();
                    }
                }
                HotkeyEvent::KeyEnd => {
                    if notes_app.open {
                        notes_app.move_end();
                    }
                }
                HotkeyEvent::KeyEnter => {
                    if notifications.reply_open {
                        if let Some(dispatch) = notifications.submit_gaming_reply() {
                            if !dispatch.reply_text.trim().is_empty() {
                                let _ = copy_text_to_clipboard(&dispatch.reply_text);
                                notifications.push_toast(
                                    Toast::system(
                                        "Balasan disalin · Siap tempel di WA",
                                        &dispatch.reply_text,
                                    ),
                                    false,
                                );
                            }
                            restore_foreground(dispatch.restore_hwnd);
                        }
                        surface.set_click_through(true);
                    } else if spotlight.open {
                        if let Some(app) =
                            spotlight.filtered_apps().get(spotlight.selected_idx).copied()
                        {
                            let target = app.target.clone();
                            spotlight.close();
                            if target == "nothing:calendar" {
                                clock_popover.toggle();
                            } else if target == "nothing:customize" {
                                customize.open_panel();
                            } else {
                                launch_or_open_native(
                                    &target,
                                    &mut calc_app,
                                    &mut notes_app,
                                    &mut notifications,
                                    fullscreen_game_now,
                                );
                            }
                        } else {
                            spotlight.close();
                        }
                    } else if notes_app.open {
                        notes_app.newline();
                    } else if calc_app.open {
                        calc_app.press_key("=");
                    } else if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    }
                }
                HotkeyEvent::KeyEscape => {
                    if notifications.reply_open {
                        let prev = notifications.cancel_gaming_reply();
                        restore_foreground(prev);
                        surface.set_click_through(true);
                    } else if notifications.drawer_open {
                        notifications.close_drawer();
                    } else if spotlight.open {
                        spotlight.close();
                    } else if calc_app.open {
                        calc_app.close();
                    } else if notes_app.open {
                        notes_app.close();
                    } else if alt_tab.open {
                        alt_tab.close();
                        kbd_hook.set_alt_tab_active(false);
                    } else if customize.open {
                        customize.close();
                    } else if start_menu.open {
                        start_menu.close();
                    } else if notch.open {
                        notch.close();
                    } else if clock_popover.open {
                        clock_popover.close();
                    } else if control_center.open {
                        control_center.toggle();
                    } else if hidden_apps.open {
                        hidden_apps.close();
                    } else if tray_apps.open {
                        tray_apps.close();
                    } else if widgets.picker_open {
                        widgets.close_picker();
                    } else if widgets.edit_mode {
                        let _ = widgets.toggle_edit_mode();
                    } else if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    }
                }
            }
        }
        if !running {
            break;
        }

        // 2b. Drain live background Windows 11 & WhatsApp notifications (UIA universal capture)
        while let Ok(wa_msg) = wa_rx.try_recv() {
            notifications.push_toast(
                Toast::incoming(
                    &wa_msg.app_name,
                    &wa_msg.sender,
                    &wa_msg.body,
                    &wa_msg.icon_svg,
                ),
                fullscreen_game_now,
            );
            surface.ensure_topmost();
            dirty = true;
        }

        // 2c. Drain background GitHub Releases update events & Windows Debloat results
        while let Ok((title, msg)) = debloat_rx.try_recv() {
            customize.debloat_busy = false;
            customize.status_line = msg.clone();
            notifications.push_toast(Toast::system(&title, &msg), fullscreen_game_now);
            dirty = true;
        }
        while let Ok(ev) = update_rx.try_recv() {
            match ev {
                UpdateEvent::Available(info) => {
                    customize.update_busy = false;
                    customize.update_available = Some(info.tag.clone());
                    customize.status_line = format!(
                        "Update {} tersedia! Klik tombol merah untuk pasang.",
                        info.tag
                    );
                    notifications.push_toast(
                        Toast::system(
                            &format!("Update {} Tersedia", info.tag),
                            "Buka Setelan → Profil & RAM → klik Update.",
                        ),
                        fullscreen_game_now,
                    );
                    pending_update = Some(info);
                }
                UpdateEvent::UpToDate => {
                    customize.update_busy = false;
                    customize.status_line =
                        format!("dot-os v{CURRENT_VERSION} sudah versi terbaru.");
                    notifications.push_toast(
                        Toast::system("dot-os Terbaru", &customize.status_line),
                        fullscreen_game_now,
                    );
                }
                UpdateEvent::CheckFailed => {
                    customize.update_busy = false;
                    customize.status_line =
                        "Gagal mengecek update (cek koneksi internet).".to_string();
                }
                UpdateEvent::DownloadedAndLaunched(tag) => {
                    customize.update_busy = false;
                    customize.status_line = format!(
                        "Installer {tag} sudah dibuka. Tutup dot-os (Ctrl+Alt+Q) sebelum klik Install."
                    );
                    notifications.push_toast(
                        Toast::system("Installer Siap", &customize.status_line),
                        fullscreen_game_now,
                    );
                }
                UpdateEvent::DownloadFailed(url) => {
                    customize.update_busy = false;
                    customize.status_line =
                        "Membuka halaman GitHub Releases di browser...".to_string();
                    let _ = launch_target(&url);
                }
            }
            surface.ensure_topmost();
            dirty = true;
        }

        // 3. Step animations & update click-through + hover + text-capture state
        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32().clamp(0.001, 0.05);
        last_tick = now;

        let cursor_phys = cursor_pos();
        let cursor = cursor_phys.map(|(x, y)| (x / ui_scale, y / ui_scale));
        if let Some((_, cy_p)) = cursor_phys {
            if cy_p >= (phys_h as f32 - 14.0) {
                shell_guard.keep_taskbar_hidden();
            }
        }

        // Poll external hardware/HID/ACPI/Bluetooth volume changes and live display resolution/DPI
        // changes every 250ms so switching monitors, ratios, or scaling adapts cleanly without restart.
        if now.duration_since(last_audio_poll) >= Duration::from_millis(120) {
            last_audio_poll = now;
            shell_guard.keep_taskbar_hidden();
            let (cur_w, cur_h) = screen_dimensions();
            if cur_w != phys_w || cur_h != phys_h {
                phys_w = cur_w;
                phys_h = cur_h;
                let (lw, lh) = logical_dims(phys_w, phys_h, ui_scale);
                screen_w = lw;
                screen_h = lh;
                let overlay_h = phys_h.saturating_sub(1).max(1);
                surface.set_rect(0, 0, phys_w, overlay_h);
                if let Some(ws) = widget_surface.as_mut() {
                    ws.set_rect(0, 0, phys_w, overlay_h);
                }
                sync_all_logical_sizes(
                    screen_w,
                    screen_h,
                    &mut menubar,
                    &mut dock,
                    &mut control_center,
                    &mut clock_popover,
                    &mut notch,
                    &mut start_menu,
                    &mut alt_tab,
                    &mut customize,
                    &mut hidden_apps,
                    &mut tray_apps,
                    &mut volume_osd,
                    &mut widgets,
                    &mut calc_app,
                    &mut notes_app,
                );
                dirty = true;
            }
            if let Some((pct, muted)) = get_master_volume_and_mute() {
                if last_audio_state != Some((pct, muted)) {
                    last_audio_state = Some((pct, muted));
                    notch.sync_volume_pct(pct);
                    control_center.sync_volume_pct(pct);
                    let (ico, lbl) = notch.active_audio_summary();
                    volume_osd.trigger(pct, muted, ico, &lbl);
                    surface.ensure_topmost();
                    dirty = true;
                }
            }
        }

        // Periodically (~2s) sync open tabs/windows into Dock, prune closed hidden windows,
        // and refresh desktop widget Z-order occluders (skipped in fullscreen games).
        if !fullscreen_game && now.duration_since(last_running_refresh) >= Duration::from_secs(2) {
            last_running_refresh = now;
            let open_wins = enumerate_switchable_windows();
            if dock.sync_open_windows(&open_wins) {
                dirty = true;
            }
            if hidden_apps.prune_closed_windows() {
                dirty = true;
            }
            if widget_surface.is_none()
                && widgets.set_occluders(&collect_desktop_occluder_rects(screen_w, screen_h))
            {
                dirty = true;
            }
        }

        // Refresh live RAM telemetry every 2s ONLY while Customize Studio is open on `Profil & RAM`.
        if customize.refresh_live_ram_if_due() {
            dirty = true;
        }

        // Keep Gaming WA toast, Alt+Tab, Volume OSD, Start Menu, and Spotlight reliably above Borderless / Fullscreen apps.
        if (!notifications.active_toasts.is_empty()
            || alt_tab.open
            || volume_osd.is_active()
            || start_menu.open
            || spotlight.open)
            && now.duration_since(last_topmost_assert) >= Duration::from_millis(200)
        {
            surface.ensure_topmost();
            last_topmost_assert = now;
        }

        let top_popover_open = notch.open
            || clock_popover.open
            || control_center.open
            || hidden_apps.open
            || tray_apps.open
            || notifications.drawer_open;
        menubar.step_hover(dt, cursor, top_popover_open, fullscreen_game);
        dock.step_animation(dt, cursor, fullscreen_game);
        control_center.step(dt);
        notch.step(dt);
        if notch.take_timer_finished() {
            notifications.push_toast(
                Toast::system("Timer Fokus Selesai", "Waktu fokus telah berakhir!"),
                false,
            );
            dirty = true;
        }
        clock_popover.step(dt);
        start_menu.step(dt);
        customize.step(dt);
        hidden_apps.step(dt);
        tray_apps.step(dt);
        volume_osd.step(dt);
        if !fullscreen_game {
            widgets.step(dt);
        }
        alt_tab.step(dt);
        calc_app.step(dt);
        notes_app.step(dt);
        notifications.step(dt);
        spotlight.step(dt);
        lockscreen.step(dt);

        // Hover dirty-wakeup: ONLY invoke `on_mouse_move` when cursor moved while interactive UI is visible.
        let lbutton_down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 };
        if !lbutton_down && prev_lbutton_down {
            let save_cfg = control_center.active_slider == Some(2)
                || customize.dragging_opacity
                || customize.dragging_scale;
            control_center.on_mouse_up();
            notch.on_mouse_up();
            customize.on_mouse_up();
            calc_app.on_mouse_up();
            notes_app.on_mouse_up();
            if widgets.on_mouse_up() {
                dirty = true;
            }
            if save_cfg {
                let _ = save_config_atomic(&cfg_path, &cfg);
            }
        }
        if let Some((cx, cy)) = cursor {
            let moved = last_cursor
                .map(|(lx, ly)| (cx - lx).abs() > 0.5 || (cy - ly).abs() > 0.5)
                .unwrap_or(true);
            if moved || lbutton_down {
                last_cursor = Some((cx, cy));
                if !fullscreen_game && dock.contains_point(cx, cy) {
                    dirty = true;
                }
                if !fullscreen_game && menubar.is_visible() && menubar.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if lockscreen.locked && lockscreen.on_mouse_move(cx, cy, screen_w, screen_h) {
                    dirty = true;
                }
                if alt_tab.open && alt_tab.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if calc_app.open && calc_app.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if notes_app.open && notes_app.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if spotlight.open && spotlight.on_mouse_move(cx, cy, screen_w, screen_h) {
                    dirty = true;
                }
                if start_menu.open && start_menu.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if clock_popover.open && clock_popover.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if hidden_apps.open && hidden_apps.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if tray_apps.open && tray_apps.on_mouse_move(cx, cy) {
                    dirty = true;
                }
                if notifications.drawer_open && notifications.on_mouse_move(cx, cy, screen_w) {
                    dirty = true;
                }
                if control_center.open {
                    let (d, act) = control_center.on_mouse_move(cx, cy);
                    if d {
                        dirty = true;
                    }
                    match act {
                        ControlAction::SetVolume(pct) => {
                            notch.sync_volume_pct(pct);
                            let muted = pct == 0;
                            if last_audio_state != Some((pct, muted)) {
                                last_audio_state = Some((pct, muted));
                                let (ico, lbl) = notch.active_audio_summary();
                                volume_osd.trigger(pct, muted, ico, &lbl);
                            }
                        }
                        ControlAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            customize.dock_opacity = op;
                        }
                        _ => {}
                    }
                }
                if notch.open {
                    let (d, vol) = notch.on_mouse_move(cx, cy);
                    if d {
                        dirty = true;
                    }
                    if let Some(pct) = vol {
                        control_center.sync_volume_pct(pct);
                        let muted = pct == 0;
                        if last_audio_state != Some((pct, muted)) {
                            last_audio_state = Some((pct, muted));
                            let (ico, lbl) = notch.active_audio_summary();
                            volume_osd.trigger(pct, muted, ico, &lbl);
                        }
                    }
                }
                if customize.open {
                    let (d, act) = customize.on_mouse_move(cx, cy);
                    if d {
                        dirty = true;
                    }
                    match act {
                        CustomizeAction::SetDockOpacity(op) => {
                            dock.dock_opacity = op;
                            cfg.dock_opacity = op;
                            control_center.dock_opacity = op;
                        }
                        CustomizeAction::SetUiScale(sc) => {
                            let clamped = sc.clamp(0.75, 1.50);
                            if (clamped - ui_scale).abs() > 0.001 {
                                ui_scale = clamped;
                                cfg.ui_scale = clamped;
                                let (lw, lh) = logical_dims(phys_w, phys_h, ui_scale);
                                screen_w = lw;
                                screen_h = lh;
                                sync_all_logical_sizes(
                                    screen_w,
                                    screen_h,
                                    &mut menubar,
                                    &mut dock,
                                    &mut control_center,
                                    &mut clock_popover,
                                    &mut notch,
                                    &mut start_menu,
                                    &mut alt_tab,
                                    &mut customize,
                                    &mut hidden_apps,
                                    &mut tray_apps,
                                    &mut volume_osd,
                                    &mut widgets,
                                    &mut calc_app,
                                    &mut notes_app,
                                );
                                dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
                if !fullscreen_game && !lockscreen.locked && !alt_tab.open {
                    let covered_by_panel = (calc_app.open && point_in_rect(cx, cy, calc_app.panel_rect()))
                        || (notes_app.open && point_in_rect(cx, cy, notes_app.panel_rect()))
                        || (spotlight.open && point_in_rect(cx, cy, spotlight.modal_rect(screen_w, screen_h)))
                        || (control_center.open && point_in_rect(cx, cy, control_center.panel_rect()))
                        || (notch.open && point_in_rect(cx, cy, notch.panel_rect()))
                        || (clock_popover.open && point_in_rect(cx, cy, clock_popover.panel_rect()))
                        || (start_menu.open && point_in_rect(cx, cy, start_menu.panel_rect()))
                        || (customize.open && point_in_rect(cx, cy, customize.panel_rect()))
                        || (hidden_apps.open && point_in_rect(cx, cy, hidden_apps.panel_rect()))
                        || (tray_apps.open && point_in_rect(cx, cy, tray_apps.panel_rect()))
                        || (notifications.drawer_open && point_in_rect(cx, cy, notifications.drawer_rect(screen_w)));
                    let hit_desktop = widget_surface
                        .as_ref()
                        .map(|ws| {
                            point_hits_desktop_or_hwnd(
                                (cx * ui_scale).round() as i32,
                                (cy * ui_scale).round() as i32,
                                ws.hwnd(),
                            )
                        })
                        .unwrap_or(true);
                    if widgets.picker_open
                        || widgets.edit_mode
                        || widgets.is_dragging()
                        || (!covered_by_panel && hit_desktop)
                    {
                        if widgets.on_mouse_move(cx, cy) {
                            dirty = true;
                        }
                    } else if widgets.clear_hover() {
                        dirty = true;
                    }
                }
            }
        }

        let widgets_on_top = widgets.edit_mode || widgets.picker_open || widgets.is_dragging();
        let (over_menubar, over_drawer, cursor_over_ui, over_desktop_widgets) = cursor
            .map(|(cx, cy)| {
                let over_menubar = !fullscreen_game
                    && menubar.is_visible()
                    && (point_in_rect(cx, cy, menubar.left_pill_rect())
                        || point_in_rect(cx, cy, menubar.center_pill_rect())
                        || point_in_rect(cx, cy, menubar.right_pill_rect()));
                let over_dock = dock.contains_point(cx, cy);
                let over_cc =
                    control_center.open && point_in_rect(cx, cy, control_center.panel_rect());
                let over_notch = notch.open && point_in_rect(cx, cy, notch.panel_rect());
                let over_clock =
                    clock_popover.open && point_in_rect(cx, cy, clock_popover.panel_rect());
                let over_start =
                    start_menu.open && point_in_rect(cx, cy, start_menu.panel_rect());
                let over_customize =
                    customize.open && point_in_rect(cx, cy, customize.panel_rect());
                let over_hidden =
                    hidden_apps.open && point_in_rect(cx, cy, hidden_apps.panel_rect());
                let over_tray =
                    tray_apps.open && point_in_rect(cx, cy, tray_apps.panel_rect());
                let over_drawer = notifications.drawer_open
                    && point_in_rect(cx, cy, notifications.drawer_rect(screen_w));
                let over_native_or_modal = (calc_app.open && point_in_rect(cx, cy, calc_app.panel_rect()))
                    || (notes_app.open && point_in_rect(cx, cy, notes_app.panel_rect()))
                    || (spotlight.open && point_in_rect(cx, cy, spotlight.modal_rect(screen_w, screen_h)));
                let over_any_panel = over_menubar
                    || over_dock
                    || over_cc
                    || over_notch
                    || over_clock
                    || over_start
                    || over_customize
                    || over_hidden
                    || over_tray
                    || over_drawer
                    || over_native_or_modal;
                let hit_desktop = widget_surface
                    .as_ref()
                    .map(|ws| {
                        point_hits_desktop_or_hwnd(
                            (cx * ui_scale).round() as i32,
                            (cy * ui_scale).round() as i32,
                            ws.hwnd(),
                        )
                    })
                    .unwrap_or(true);
                let over_top_widgets = !fullscreen_game
                    && (widgets_on_top || (widget_surface.is_none() && !over_any_panel))
                    && widgets.point_over_widgets(cx, cy);
                let over_desk_widgets = !fullscreen_game
                    && !widgets_on_top
                    && !over_any_panel
                    && hit_desktop
                    && widgets.point_over_widgets(cx, cy);
                (
                    over_menubar,
                    over_drawer,
                    over_any_panel || over_top_widgets,
                    over_desk_widgets,
                )
            })
            .unwrap_or((false, false, false, false));

        let self_dragging = calc_app.is_dragging()
            || notes_app.is_dragging()
            || customize.is_dragging()
            || widgets.is_dragging()
            || control_center.active_slider.is_some()
            || notch.is_dragging();
        let external_drag = lbutton_down && !self_dragging;

        if let Some(ws) = widget_surface.as_mut() {
            ws.set_click_through(external_drag || !over_desktop_widgets);
        }

        // Notification drawer stays click-through outside drawer_rect; auto-dismiss on outside desktop click.
        if lbutton_down && !prev_lbutton_down && notifications.drawer_open && !over_drawer && !over_menubar {
            notifications.close_drawer();
            dirty = true;
        }
        prev_lbutton_down = lbutton_down;

        let interactive = !external_drag
            && (lockscreen.locked
                || alt_tab.open
                || calc_app.open
                || notes_app.open
                || spotlight.open
                || start_menu.open
                || customize.open
                || notch.open
                || clock_popover.open
                || control_center.open
                || hidden_apps.open
                || tray_apps.open
                || (!fullscreen_game && widgets.picker_open)
                || !notifications.is_click_through()
                || cursor_over_ui)
            || self_dragging;
        surface.set_click_through(!interactive);

        let any_text_capture = notifications.reply_open
            || spotlight.open
            || start_menu.open
            || notes_app.open
            || calc_app.open
            || lockscreen.locked;
        let any_popover_open = start_menu.open
            || customize.open
            || notch.open
            || clock_popover.open
            || control_center.open
            || hidden_apps.open
            || tray_apps.open
            || widgets.picker_open
            || widgets.edit_mode
            || notifications.drawer_open;
        kbd_hook.set_text_capture(any_text_capture);
        kbd_hook.set_escape_capture(!any_text_capture && any_popover_open);
        kbd_hook.set_alt_tab_active(alt_tab.open);
        kbd_hook.set_game_passthrough(fullscreen_game);

        let dock_animating = !dock.visibility.is_settled()
            || dock.items.iter().any(|i| !i.scale.is_settled());
        let is_animating = dock_animating
            || !menubar.visibility.is_settled()
            || !control_center.anim.is_settled()
            || !notch.anim.is_settled()
            || !clock_popover.anim.is_settled()
            || !start_menu.anim.is_settled()
            || !customize.anim.is_settled()
            || !hidden_apps.anim.is_settled()
            || !tray_apps.anim.is_settled()
            || volume_osd.is_active()
            || (!fullscreen_game && widgets.is_animating())
            || !alt_tab.anim.is_settled()
            || calc_app.is_animating()
            || notes_app.is_animating()
            || notifications.is_animating()
            || (notch.open && notch.tab == nothing_os::shell::notch::NotchTab::Music && notch.playing)
            || notch.timer_running
            || notch.recording
            || notch.pending_power.is_some()
            || !spotlight.anim.is_settled()
            || !lockscreen.opacity.is_settled()
            || lockscreen.unlock_ripple.active;

        // Throttle GetLocalTime + String formatting to 1Hz (zero per-tick heap allocations).
        if now.duration_since(last_clock_refresh) >= Duration::from_secs(1) {
            last_clock_refresh = now;
            let (next_hm, next_date) = local_clock_strings();
            if next_hm != last_time_hm || next_date != date_line {
                time_hm = next_hm;
                date_line = next_date;
                last_time_hm = time_hm.clone();
                dirty = true;
            }
        }
        if fullscreen_game != last_fullscreen_game {
            dirty = true;
            last_fullscreen_game = fullscreen_game;
        }
        if dock.hovered_idx != last_hover_idx {
            dirty = true;
            last_hover_idx = dock.hovered_idx;
        }
        let toast_count = notifications.active_toasts.len();
        if toast_count != last_toast_count || notifications.held_count != last_held_count {
            dirty = true;
            last_toast_count = toast_count;
            last_held_count = notifications.held_count;
        }
        let hidden_count = hidden_apps.count();
        if hidden_count != last_hidden_count {
            dirty = true;
            last_hidden_count = hidden_count;
        }
        if thumbs.poll_ready() || notch.poll_media() || widgets.take_dirty() {
            dirty = true;
        }
        if is_animating || was_animating {
            dirty = true;
        }
        was_animating = is_animating;

        // 4. Render frame only when dirty (skip redundant idle/fullscreen Presents)
        if dirty {
            let (audio_icon, audio_label) = notch.active_audio_summary();
            let bar_state = MenuBarState {
                time_text: time_hm.clone(),
                now_playing: Some(audio_label),
                audio_icon,
                unread_notifs: notifications.active_toasts.len() + notifications.held_count,
                hidden_count,
                game_mode: control_center.game_mode || fullscreen_game,
            };

            if let Some(ws) = widget_surface.as_ref() {
                if let Ok(wdc) = ws.begin_draw_scaled(ui_scale) {
                    if !fullscreen_game && !widgets_on_top {
                        widgets.render_widgets_only(wdc, &gpu.fonts, &svgs, &time_hm, &date_line);
                    }
                    let _ = ws.end_draw();
                }
            }

            if let Ok(dc) = surface.begin_draw_scaled(ui_scale) {
                if !fullscreen_game {
                    if widget_surface.is_none() || widgets_on_top {
                        widgets.render_widgets_only(dc, &gpu.fonts, &svgs, &time_hm, &date_line);
                    }
                    widgets.render_overlays_only(dc, &gpu.fonts, &svgs);
                    menubar.render(dc, &gpu.fonts, &svgs, &bar_state);
                    notifications.render_drawer(dc, &gpu.fonts, &svgs, screen_w);
                    notch.render(dc, &gpu.fonts, &svgs);
                    clock_popover.render(dc, &gpu.fonts, &time_hm, &date_line);
                    hidden_apps.render(dc, &gpu.fonts, &svgs);
                    tray_apps.render(dc, &gpu.fonts, &svgs);
                }
                dock.render(dc, &gpu.fonts, &svgs, &thumbs);
                control_center.render(dc, &gpu.fonts, &svgs);
                start_menu.render(dc, &gpu.fonts, &svgs);
                customize.render(dc, &gpu.fonts);
                calc_app.render(dc, &gpu.fonts);
                notes_app.render(dc, &gpu.fonts);
                alt_tab.render(dc, &gpu.fonts, &svgs, &thumbs);
                notifications.render_gaming_top_left(
                    dc,
                    &gpu.fonts,
                    &svgs,
                    screen_w,
                    fullscreen_game,
                );
                volume_osd.render(dc, &gpu.fonts, &svgs, notch.open);
                spotlight.render(dc, &gpu.fonts, &svgs, screen_w, screen_h);
                lockscreen.render(
                    dc,
                    &gpu.fonts,
                    &svgs,
                    screen_w,
                    screen_h,
                    &time_hm,
                    &date_line,
                );
                let _ = surface.end_draw();
            }
            dirty = false;
        }

        // 5. Adaptive sleep (~7ms active animation, ~16ms idle desktop, ~33ms fullscreen game)
        let sleep_ms = if is_animating {
            7
        } else if fullscreen_game {
            33
        } else {
            16
        };
        std::thread::sleep(Duration::from_millis(sleep_ms));
    }

    // Safe exit cleanup: always restore hidden apps & native Windows taskbar before terminating.
    let _ = hidden_apps.restore_all();
    shell_guard.restore_windows_taskbar();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_occluder_collector_returns_valid_non_zero_rects() {
        let rects = collect_desktop_occluder_rects(1920, 1080);
        for (_, _, w, h) in rects {
            assert!(w > 8.0 && h > 8.0);
        }
    }
}
