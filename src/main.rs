#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::core::{s, w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetCursorPos, GetForegroundWindow, GetSystemMetrics, PeekMessageW,
    SetForegroundWindow, SetProcessDPIAware, TranslateMessage, MSG, PM_REMOVE, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNORMAL, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_QUIT,
};

use nothing_os::apps::{
    FileManagerAction, NothingCalculator, NothingFileManager, NothingNotes,
};
use nothing_os::config::{
    default_config_path, load_config_from, save_config_atomic, AppConfig,
};
use nothing_os::gpu::{is_fullscreen_game_active, GpuContext, OverlaySurface, SvgIconCache};
use nothing_os::input::{HotkeyEvent, KeyboardHookHandle};
use nothing_os::optimizer::{
    apply_tweak, default_backup_path, restore_all_defaults, ShellGuard, TweakId,
};
use nothing_os::shell::{
    spawn_wa_notification_watcher, AltTabSwitcher, ClockPopover, ControlAction, ControlCenter,
    CustomizeAction, CustomizeStudio, DarkGlassDock, DockAction, LockscreenOverlay, MenuBarAction,
    MenuBarState, NotchPopover, NotificationEngine, SplitMenuBar, SpotlightOverlay,
    StartMenuAction, StartMenuOverlay, Toast,
};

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

fn launch_or_open_native(
    target: &str,
    files_app: &mut NothingFileManager,
    calc_app: &mut NothingCalculator,
    notes_app: &mut NothingNotes,
) {
    let lower = target.trim().to_lowercase();
    if lower == "explorer.exe" || lower == "files" {
        calc_app.close();
        notes_app.close();
        files_app.open_panel();
    } else if lower == "calc.exe" || lower == "calculator" {
        files_app.close();
        notes_app.close();
        calc_app.open_panel();
    } else if lower == "notepad.exe" || lower == "notes" {
        files_app.close();
        calc_app.close();
        notes_app.open_panel();
    } else {
        launch_target(target);
    }
}

fn launch_target(target: &str) {
    if target.trim().is_empty() {
        return;
    }
    let op = HSTRING::from("open");
    let file = HSTRING::from(target);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn restore_foreground(hwnd_raw: isize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = SetForegroundWindow(HWND(hwnd_raw as *mut std::ffi::c_void));
        }
    }
}

fn point_in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd_new_owner: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(u_format: u32, h_mem: HANDLE) -> HANDLE;
    fn CloseClipboard() -> i32;
}

fn copy_text_to_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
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

    let menubar = SplitMenuBar::new(screen_w);
    let mut dock = DarkGlassDock::new_headless(screen_w, screen_h, cfg);
    let control_center = ControlCenter::new(screen_w, cfg);
    let notch = NotchPopover::new(screen_w);
    let clock_popover = ClockPopover::new(screen_w);
    let start_menu = StartMenuOverlay::new(screen_w, screen_h);
    let customize = CustomizeStudio::new(screen_w, screen_h, cfg);
    let alt_tab = AltTabSwitcher::new(screen_w, screen_h);
    let files_app = NothingFileManager::new(screen_w, screen_h);
    let calc_app = NothingCalculator::new(screen_w, screen_h);
    let notes_app = NothingNotes::new(screen_w, screen_h);
    let notifications = NotificationEngine::new(cfg.game_mode_whitelist.clone());
    let spotlight = SpotlightOverlay::new(cfg);
    let lockscreen = LockscreenOverlay::new(cfg.lockscreen_clock);
    let (time_hm, date_line) = local_clock_strings();

    let (audio_icon, audio_label) = notch.active_audio_summary();
    let bar_state = MenuBarState {
        time_text: time_hm.clone(),
        now_playing: Some(audio_label),
        audio_icon,
        unread_notifs: 0,
        game_mode: false,
    };

    for _ in 0..3 {
        dock.step_animation(1.0 / 60.0, None, false);
        match surface.begin_draw() {
            Ok(dc) => {
                menubar.render(dc, &gpu.fonts, &svgs, &bar_state);
                dock.render(dc, &gpu.fonts, &svgs);
                notch.render(dc, &gpu.fonts, &svgs);
                clock_popover.render(dc, &gpu.fonts, &time_hm, &date_line);
                control_center.render(dc, &gpu.fonts, &svgs);
                start_menu.render(dc, &gpu.fonts, &svgs);
                customize.render(dc, &gpu.fonts);
                files_app.render(dc, &gpu.fonts, &svgs);
                calc_app.render(dc, &gpu.fonts);
                notes_app.render(dc, &gpu.fonts);
                alt_tab.render(dc, &gpu.fonts, &svgs);
                notifications.render_gaming_top_left(dc, &gpu.fonts, &svgs);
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
    let svgs = load_svg_icons();
    let (screen_w, screen_h) = screen_dimensions();

    let mut surface = match OverlaySurface::new(
        &gpu,
        "NothingDesktopOS_Overlay_v1",
        0,
        0,
        screen_w,
        screen_h,
        true,
    ) {
        Ok(s) => s,
        Err(err) => {
            append_error_log(&format!("[INIT] OverlaySurface failed: {err}"));
            return;
        }
    };

    let mut shell_guard = ShellGuard::new();
    shell_guard.engage_desktop_shell(52, surface.hwnd());

    let mut menubar = SplitMenuBar::new(screen_w);
    let mut dock = DarkGlassDock::new_headless(screen_w, screen_h, &cfg);
    let mut control_center = ControlCenter::new(screen_w, &cfg);
    let mut notch = NotchPopover::new(screen_w);
    let mut clock_popover = ClockPopover::new(screen_w);
    let mut start_menu = StartMenuOverlay::new(screen_w, screen_h);
    let mut customize = CustomizeStudio::new(screen_w, screen_h, &cfg);
    let mut alt_tab = AltTabSwitcher::new(screen_w, screen_h);
    let mut files_app = NothingFileManager::new(screen_w, screen_h);
    let mut calc_app = NothingCalculator::new(screen_w, screen_h);
    let mut notes_app = NothingNotes::new(screen_w, screen_h);
    let mut notifications = NotificationEngine::new(cfg.game_mode_whitelist.clone());
    let mut spotlight = SpotlightOverlay::new(&cfg);
    let mut lockscreen = LockscreenOverlay::new(cfg.lockscreen_clock);

    if demo_wa {
        notifications.push_toast(Toast::whatsapp("Akbar", "Push mid now!"), false);
    }

    let wa_rx = spawn_wa_notification_watcher();
    let (kbd_hook, kbd_rx) = KeyboardHookHandle::spawn();
    let mut last_tick = Instant::now();
    let mut last_topmost_assert = Instant::now();
    let mut running = true;
    let mut dirty = true;
    let mut was_animating = false;
    let mut last_time_hm = String::new();
    let mut last_fullscreen_game = false;
    let mut last_hover_idx: Option<usize> = None;
    let mut last_toast_count: usize = 0;
    let mut last_held_count: usize = 0;

    while running {
        // 1. Drain Win32 window messages & route overlay clicks
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            if msg.message == WM_QUIT {
                running = false;
                break;
            }
            if msg.message == WM_MOUSEWHEEL && files_app.open {
                let delta = ((msg.wParam.0 >> 16) as u16) as i16;
                files_app.scroll(if delta > 0 { -3 } else { 3 });
                dirty = true;
            }
            if msg.message == WM_LBUTTONDOWN {
                dirty = true;
                let x = (msg.lParam.0 as u32 & 0xFFFF) as i16 as f32;
                let y = ((msg.lParam.0 as u32 >> 16) & 0xFFFF) as i16 as f32;

                if lockscreen.locked {
                    lockscreen.trigger_unlock();
                } else if alt_tab.open {
                    let _ = alt_tab.hit_test_click(x, y);
                } else if files_app.open {
                    if point_in_rect(x, y, files_app.panel_rect()) {
                        if let FileManagerAction::OpenExternal(path) = files_app.hit_test_click(x, y) {
                            launch_target(&path);
                        }
                    } else {
                        files_app.close();
                    }
                } else if calc_app.open {
                    if !calc_app.hit_test_click(x, y) {
                        calc_app.close();
                    }
                } else if notes_app.open {
                    if !notes_app.hit_test_click(x, y) {
                        notes_app.close();
                    }
                } else if spotlight.open {
                    if point_in_rect(x, y, spotlight.modal_rect(screen_w, screen_h)) {
                        if let Some(app) =
                            spotlight.filtered_apps().get(spotlight.selected_idx).copied()
                        {
                            let target = app.target.clone();
                            spotlight.close();
                            launch_or_open_native(&target, &mut files_app, &mut calc_app, &mut notes_app);
                        }
                    } else {
                        spotlight.close();
                    }
                } else if customize.open {
                    if point_in_rect(x, y, customize.panel_rect()) {
                        match customize.hit_test_click(x, y) {
                            CustomizeAction::SetIconVariant(v) => {
                                dock.icon_variant = v;
                                cfg.icon_variant = v;
                                let _ = save_config_atomic(&cfg_path, &cfg);
                            }
                            CustomizeAction::SetFontMode(fm) => {
                                cfg.font_mode = fm;
                                let _ = save_config_atomic(&cfg_path, &cfg);
                            }
                            CustomizeAction::SetDockOpacity(op) => {
                                dock.dock_opacity = op;
                                cfg.dock_opacity = op;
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
                                    false,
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
                                    false,
                                );
                            }
                            CustomizeAction::ApplySingleTweak(id) => {
                                let res = apply_tweak(id, &default_backup_path());
                                customize.status_line = res.message.clone();
                                notifications.push_toast(
                                    Toast::system("Optimizer", &res.message),
                                    false,
                                );
                            }
                            CustomizeAction::None => {}
                        }
                    } else {
                        customize.close();
                    }
                } else if start_menu.open {
                    if point_in_rect(x, y, start_menu.panel_rect()) {
                        match start_menu.hit_test_click(x, y) {
                            StartMenuAction::Launch(target) => {
                                start_menu.close();
                                if target == "lock" {
                                    lockscreen.lock();
                                } else {
                                    launch_or_open_native(
                                        &target,
                                        &mut files_app,
                                        &mut calc_app,
                                        &mut notes_app,
                                    );
                                }
                            }
                            StartMenuAction::OpenCustomize => {
                                start_menu.close();
                                customize.open_panel();
                            }
                            StartMenuAction::LockScreen => {
                                start_menu.close();
                                lockscreen.lock();
                            }
                            StartMenuAction::OpenSpotlight => {
                                start_menu.close();
                                spotlight.open_search();
                            }
                            StartMenuAction::None => {}
                        }
                    } else {
                        start_menu.close();
                    }
                } else if notch.open {
                    if !notch.hit_test_click(x, y) {
                        notch.close();
                    }
                } else if clock_popover.open {
                    if clock_popover.hit_test_demo_wa(x, y) {
                        clock_popover.close();
                        notifications.push_toast(
                            Toast::whatsapp("Akbar (Tes WA)", "Push mid sekarang! Tekan Alt+R untuk balas."),
                            false,
                        );
                    } else if !point_in_rect(x, y, clock_popover.panel_rect()) {
                        clock_popover.close();
                    }
                } else if control_center.open {
                    if point_in_rect(x, y, control_center.panel_rect()) {
                        match control_center.hit_test_click(x, y) {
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
                                    false,
                                );
                            }
                            ControlAction::LockScreen => {
                                control_center.toggle();
                                lockscreen.lock();
                            }
                            ControlAction::OpenSettings => {
                                control_center.toggle();
                                customize.open_panel();
                            }
                            _ => {}
                        }
                    } else {
                        control_center.toggle();
                    }
                } else if notifications.drawer_open
                    && !point_in_rect(x, y, notifications.drawer_rect(screen_w))
                {
                    notifications.close_drawer();
                } else if !notifications.drawer_open {
                    match menubar.hit_test(x, y) {
                        MenuBarAction::OpenStartMenu => {
                            notch.close();
                            clock_popover.close();
                            customize.close();
                            if control_center.open {
                                control_center.toggle();
                            }
                            start_menu.toggle();
                        }
                        MenuBarAction::ToggleNotch => {
                            start_menu.close();
                            clock_popover.close();
                            customize.close();
                            if control_center.open {
                                control_center.toggle();
                            }
                            notch.toggle();
                        }
                        MenuBarAction::ToggleControlCenter => {
                            notch.close();
                            clock_popover.close();
                            start_menu.close();
                            customize.close();
                            control_center.toggle();
                        }
                        MenuBarAction::ToggleClockPopover => {
                            notch.close();
                            start_menu.close();
                            customize.close();
                            if control_center.open {
                                control_center.toggle();
                            }
                            clock_popover.toggle();
                        }
                        MenuBarAction::ToggleNotifications => {
                            notch.close();
                            clock_popover.close();
                            start_menu.close();
                            customize.close();
                            if control_center.open {
                                control_center.toggle();
                            }
                            notifications.drawer_open = !notifications.drawer_open;
                        }
                        MenuBarAction::OpenSpotlight => spotlight.open_search(),
                        MenuBarAction::Quit => running = false,
                        MenuBarAction::None => {
                            if let DockAction::LaunchApp(target) = dock.hit_test(x, y) {
                                launch_or_open_native(
                                    &target,
                                    &mut files_app,
                                    &mut calc_app,
                                    &mut notes_app,
                                );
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

        // 2. Drain dedicated WH_KEYBOARD_LL hotkey events
        while let Ok(ev) = kbd_rx.try_recv() {
            dirty = true;
            match ev {
                HotkeyEvent::EmergencyRestoreExplorer => {
                    shell_guard.restore_windows_taskbar();
                    ShellGuard::restore_explorer_emergency();
                    notifications.push_toast(
                        Toast::system("Explorer Restored", "Windows taskbar restored safely."),
                        false,
                    );
                }
                HotkeyEvent::DemoWhatsApp => {
                    notifications.push_toast(
                        Toast::whatsapp("Akbar (Tes WA)", "Push mid sekarang! Tekan Alt+R untuk balas."),
                        false,
                    );
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabNext => {
                    alt_tab.open_and_step(false);
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabPrev => {
                    alt_tab.open_and_step(true);
                    surface.ensure_topmost();
                }
                HotkeyEvent::AltTabCommit => {
                    alt_tab.commit();
                }
                HotkeyEvent::AltTabCloseSelected => {
                    alt_tab.close_selected_window();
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
                    if spotlight.open {
                        spotlight.close();
                    } else {
                        spotlight.open_search();
                    }
                }
                HotkeyEvent::OpenAppLibrary => {
                    notch.close();
                    clock_popover.close();
                    customize.close();
                    start_menu.toggle();
                }
                HotkeyEvent::OpenCustomize => {
                    notch.close();
                    clock_popover.close();
                    start_menu.close();
                    customize.toggle();
                }
                HotkeyEvent::LockScreen => {
                    if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    } else {
                        lockscreen.lock();
                    }
                }
                HotkeyEvent::ToggleControlCenter => {
                    control_center.toggle();
                }
                HotkeyEvent::Quit => {
                    running = false;
                }
                HotkeyEvent::KeyChar(ch) => {
                    if notifications.reply_open {
                        notifications.type_char(ch);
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
                    }
                }
                HotkeyEvent::KeySelectAll => {
                    if spotlight.open {
                        spotlight.select_all();
                    }
                }
                HotkeyEvent::KeyCopy => {
                    if spotlight.open {
                        if let Some(val) = spotlight.copy_value() {
                            if copy_text_to_clipboard(&val) {
                                notifications.push_toast(
                                    Toast::system("Disalin ke Clipboard", &val),
                                    false,
                                );
                            }
                        }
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
                HotkeyEvent::KeyEnter => {
                    if notifications.reply_open {
                        if let Some(dispatch) = notifications.submit_gaming_reply() {
                            restore_foreground(dispatch.restore_hwnd);
                        }
                        surface.set_click_through(true);
                    } else if spotlight.open {
                        if let Some(app) =
                            spotlight.filtered_apps().get(spotlight.selected_idx).copied()
                        {
                            let target = app.target.clone();
                            spotlight.close();
                            launch_or_open_native(
                                &target,
                                &mut files_app,
                                &mut calc_app,
                                &mut notes_app,
                            );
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
                    } else if files_app.open {
                        files_app.close();
                    } else if calc_app.open {
                        calc_app.close();
                    } else if notes_app.open {
                        notes_app.close();
                    } else if alt_tab.open {
                        alt_tab.close();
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
                    } else if lockscreen.locked {
                        lockscreen.trigger_unlock();
                    }
                }
            }
        }
        if !running {
            break;
        }

        // 2b. Drain live background WhatsApp notifications
        while let Ok(wa_msg) = wa_rx.try_recv() {
            notifications.push_toast(Toast::whatsapp(&wa_msg.sender, &wa_msg.body), false);
            surface.ensure_topmost();
            dirty = true;
        }

        // 3. Step animations & update click-through + text-capture state
        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32().clamp(0.001, 0.05);
        last_tick = now;

        let cursor = cursor_pos();
        let fullscreen_game = is_fullscreen_game_active();

        // Keep Gaming WA toast & Alt+Tab reliably above Borderless / Windowed Fullscreen games.
        if (!notifications.active_toasts.is_empty() || alt_tab.open)
            && now.duration_since(last_topmost_assert) >= Duration::from_millis(500)
        {
            surface.ensure_topmost();
            last_topmost_assert = now;
        }

        let top_popover_open = notch.open
            || clock_popover.open
            || control_center.open
            || notifications.drawer_open;
        menubar.step_hover(dt, cursor, top_popover_open, fullscreen_game);
        dock.step_animation(dt, cursor, fullscreen_game);
        control_center.step(dt);
        notch.step(dt);
        clock_popover.step(dt);
        start_menu.step(dt);
        customize.step(dt);
        alt_tab.step(dt);
        files_app.step(dt);
        calc_app.step(dt);
        notes_app.step(dt);
        notifications.step(dt);
        spotlight.step(dt);
        lockscreen.step(dt);

        let cursor_over_ui = cursor
            .map(|(cx, cy)| {
                let over_menubar = !fullscreen_game
                    && menubar.is_visible()
                    && (point_in_rect(cx, cy, menubar.left_pill_rect())
                        || point_in_rect(cx, cy, menubar.center_pill_rect())
                        || point_in_rect(cx, cy, menubar.right_pill_rect()));
                let over_dock = dock.visible_height() > 6.0 && {
                    let (dx, dy, dw, dh) = dock.dock_rect();
                    point_in_rect(cx, cy, (dx, dy - 14.0, dw, dh + 14.0))
                };
                let over_cc =
                    control_center.open && point_in_rect(cx, cy, control_center.panel_rect());
                let over_notch = notch.open && point_in_rect(cx, cy, notch.panel_rect());
                let over_clock =
                    clock_popover.open && point_in_rect(cx, cy, clock_popover.panel_rect());
                let over_start =
                    start_menu.open && point_in_rect(cx, cy, start_menu.panel_rect());
                let over_customize =
                    customize.open && point_in_rect(cx, cy, customize.panel_rect());
                let over_drawer = notifications.drawer_open
                    && point_in_rect(cx, cy, notifications.drawer_rect(screen_w));
                over_menubar
                    || over_dock
                    || over_cc
                    || over_notch
                    || over_clock
                    || over_start
                    || over_customize
                    || over_drawer
            })
            .unwrap_or(false);

        let interactive = lockscreen.locked
            || alt_tab.open
            || files_app.open
            || calc_app.open
            || notes_app.open
            || spotlight.open
            || start_menu.open
            || customize.open
            || notch.open
            || clock_popover.open
            || control_center.open
            || notifications.drawer_open
            || !notifications.is_click_through()
            || cursor_over_ui;
        surface.set_click_through(!interactive);
        kbd_hook.set_text_capture(
            notifications.reply_open
                || spotlight.open
                || notes_app.open
                || calc_app.open
                || lockscreen.locked,
        );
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
            || !alt_tab.anim.is_settled()
            || !files_app.anim.is_settled()
            || !calc_app.anim.is_settled()
            || !notes_app.anim.is_settled()
            || notch.timer_running
            || !spotlight.anim.is_settled()
            || !lockscreen.opacity.is_settled()
            || lockscreen.unlock_ripple.active;

        let (time_hm, date_line) = local_clock_strings();
        if time_hm != last_time_hm {
            dirty = true;
            last_time_hm = time_hm.clone();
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
        if is_animating || was_animating || !notifications.active_toasts.is_empty() {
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
                game_mode: control_center.game_mode || fullscreen_game,
            };

            if let Ok(dc) = surface.begin_draw() {
                if !fullscreen_game {
                    menubar.render(dc, &gpu.fonts, &svgs, &bar_state);
                    notifications.render_drawer(dc, &gpu.fonts, &svgs, screen_w);
                    notch.render(dc, &gpu.fonts, &svgs);
                    clock_popover.render(dc, &gpu.fonts, &time_hm, &date_line);
                }
                dock.render(dc, &gpu.fonts, &svgs);
                control_center.render(dc, &gpu.fonts, &svgs);
                start_menu.render(dc, &gpu.fonts, &svgs);
                customize.render(dc, &gpu.fonts);
                files_app.render(dc, &gpu.fonts, &svgs);
                calc_app.render(dc, &gpu.fonts);
                notes_app.render(dc, &gpu.fonts);
                alt_tab.render(dc, &gpu.fonts, &svgs);
                notifications.render_gaming_top_left(dc, &gpu.fonts, &svgs);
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
}
