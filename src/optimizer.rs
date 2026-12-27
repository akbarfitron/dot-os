use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    BOOL, COLORREF, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, RECT,
    WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_REMOVE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetSystemMetrics, GetWindowLongPtrW, IsWindowVisible, IsZoomed,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWL_EXSTYLE, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, SPIF_SENDCHANGE, SPI_GETWORKAREA,
    SPI_SETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW,
};

const PATH_EXPLORER_ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const VAL_TASKBAR_DA: &str = "TaskbarDa";

const PATH_COPILOT_POLICY: &str = r"Software\Policies\Microsoft\Windows\WindowsCopilot";
const VAL_TURN_OFF_COPILOT: &str = "TurnOffWindowsCopilot";

const PATH_BACKGROUND_APPS: &str =
    r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications";
const VAL_GLOBAL_USER_DISABLED: &str = "GlobalUserDisabled";

const PATH_DATA_COLLECTION: &str = r"SOFTWARE\Policies\Microsoft\Windows\DataCollection";
const VAL_ALLOW_TELEMETRY: &str = "AllowTelemetry";

const PATH_WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const VAL_SHELL: &str = "Shell";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TweakId {
    DisableWidgetsWebView2,
    DisableCopilot,
    DisableTelemetry,
    DisableBackgroundApps,
    ShellReplaceExplorer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptimizerBackup {
    pub widgets_taskbar_da: Option<u32>,
    pub copilot_disabled: Option<u32>,
    pub background_apps_disabled: Option<u32>,
    pub telemetry_level: Option<u32>,
    pub winlogon_shell: Option<String>,
}

impl OptimizerBackup {
    /// Sample snapshot for unit tests.
    pub fn sample_defaults() -> Self {
        Self {
            widgets_taskbar_da: Some(1),
            copilot_disabled: None,
            background_apps_disabled: Some(0),
            telemetry_level: Some(3),
            winlogon_shell: Some("explorer.exe".to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TweakResult {
    pub id: TweakId,
    pub applied: bool,
    pub requires_admin: bool,
    pub message: String,
}

/// Returns `%APPDATA%\NothingDesktopOS\optimizer-backup.json`.
pub fn default_backup_path() -> PathBuf {
    crate::config::default_config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("optimizer-backup.json")
}

/// Writes the original system snapshot atomically if no backup exists yet.
/// Never overwrites an existing backup file.
pub fn create_backup_if_missing(path: &Path, snapshot: OptimizerBackup) -> std::io::Result<bool> {
    if path.exists() {
        return Ok(false);
    }

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "optimizer-backup.json".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    let json = serde_json::to_vec_pretty(&snapshot)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&json)?;
        file.sync_all()?;
    }

    if path.exists() {
        let _ = fs::remove_file(&tmp_path);
        return Ok(false);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(true)
}

/// Loads `OptimizerBackup` from `path`, returning `None` if missing or corrupt.
pub fn load_backup(path: &Path) -> Option<OptimizerBackup> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn reg_read_dword(root: HKEY, subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let mut hkey = HKEY::default();

    let status = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let _guard = RegKeyGuard(hkey);

    let mut value_type = REG_VALUE_TYPE::default();
    let mut data: u32 = 0;
    let mut data_len: u32 = std::mem::size_of::<u32>() as u32;

    let qstatus = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut value_type),
            Some((&mut data as *mut u32).cast::<u8>()),
            Some(&mut data_len),
        )
    };
    if qstatus == ERROR_SUCCESS && value_type == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

fn reg_read_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let mut hkey = HKEY::default();

    let status = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let _guard = RegKeyGuard(hkey);

    let mut value_type = REG_VALUE_TYPE::default();
    let mut data_len: u32 = 0;

    let size_status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut data_len),
        )
    };
    if size_status != ERROR_SUCCESS || value_type != REG_SZ || data_len == 0 {
        return None;
    }

    let mut buf = vec![0u8; data_len as usize];
    let qstatus = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr()),
            Some(&mut data_len),
        )
    };
    if qstatus != ERROR_SUCCESS {
        return None;
    }

    let u16_slice: Vec<u16> = buf[..data_len as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let trimmed = u16_slice
        .split(|&c| c == 0)
        .next()
        .unwrap_or(&[]);
    Some(String::from_utf16_lossy(trimmed))
}

fn reg_open_or_create_for_write(root: HKEY, subkey_w: &[u16]) -> Result<RegKeyGuard, WIN32_ERROR> {
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status == ERROR_SUCCESS {
        return Ok(RegKeyGuard(hkey));
    }
    if status != ERROR_FILE_NOT_FOUND {
        return Err(status);
    }

    let create_status = unsafe { RegCreateKeyW(root, PCWSTR(subkey_w.as_ptr()), &mut hkey) };
    if create_status == ERROR_SUCCESS {
        Ok(RegKeyGuard(hkey))
    } else {
        Err(create_status)
    }
}

fn reg_write_dword(root: HKEY, subkey: &str, value_name: &str, value: u32) -> WIN32_ERROR {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let guard = match reg_open_or_create_for_write(root, &subkey_w) {
        Ok(g) => g,
        Err(err) => return err,
    };

    let bytes = value.to_le_bytes();
    unsafe {
        RegSetValueExW(
            guard.0,
            PCWSTR(value_w.as_ptr()),
            0,
            REG_DWORD,
            Some(&bytes),
        )
    }
}

fn reg_write_sz(root: HKEY, subkey: &str, value_name: &str, value: &str) -> WIN32_ERROR {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let guard = match reg_open_or_create_for_write(root, &subkey_w) {
        Ok(g) => g,
        Err(err) => return err,
    };

    let wide = to_wide(value);
    let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe {
        RegSetValueExW(
            guard.0,
            PCWSTR(value_w.as_ptr()),
            0,
            REG_SZ,
            Some(&bytes),
        )
    }
}

fn reg_delete_value(root: HKEY, subkey: &str, value_name: &str) -> WIN32_ERROR {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let mut hkey = HKEY::default();

    let status = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return ERROR_SUCCESS;
    }
    if status != ERROR_SUCCESS {
        return status;
    }
    let _guard = RegKeyGuard(hkey);

    let del_status = unsafe { RegDeleteValueW(hkey, PCWSTR(value_w.as_ptr())) };
    if del_status == ERROR_FILE_NOT_FOUND {
        ERROR_SUCCESS
    } else {
        del_status
    }
}

fn tweak_result_from_win32(id: TweakId, status: WIN32_ERROR, success_msg: &str) -> TweakResult {
    if status == ERROR_SUCCESS {
        TweakResult {
            id,
            applied: true,
            requires_admin: false,
            message: success_msg.to_string(),
        }
    } else if status == ERROR_ACCESS_DENIED {
        TweakResult {
            id,
            applied: false,
            requires_admin: true,
            message: "Requires Administrator privileges to modify this registry policy.".to_string(),
        }
    } else {
        TweakResult {
            id,
            applied: false,
            requires_admin: false,
            message: format!("Registry operation failed with Win32 error {}", status.0),
        }
    }
}

/// Reads current HKCU/HKLM values safely; returns `None` for missing keys or values.
pub fn capture_current_system_state() -> OptimizerBackup {
    OptimizerBackup {
        widgets_taskbar_da: reg_read_dword(HKEY_CURRENT_USER, PATH_EXPLORER_ADVANCED, VAL_TASKBAR_DA),
        copilot_disabled: reg_read_dword(HKEY_CURRENT_USER, PATH_COPILOT_POLICY, VAL_TURN_OFF_COPILOT),
        background_apps_disabled: reg_read_dword(
            HKEY_CURRENT_USER,
            PATH_BACKGROUND_APPS,
            VAL_GLOBAL_USER_DISABLED,
        ),
        telemetry_level: reg_read_dword(
            HKEY_LOCAL_MACHINE,
            PATH_DATA_COLLECTION,
            VAL_ALLOW_TELEMETRY,
        ),
        winlogon_shell: reg_read_sz(HKEY_CURRENT_USER, PATH_WINLOGON, VAL_SHELL),
    }
}

/// Ensures the immutable original backup exists, then applies a single tweak.
pub fn apply_tweak(id: TweakId, backup_path: &Path) -> TweakResult {
    if let Err(err) = create_backup_if_missing(backup_path, capture_current_system_state()) {
        return TweakResult {
            id,
            applied: false,
            requires_admin: false,
            message: format!("Aborted: failed to save original backup ({err})."),
        };
    }

    match id {
        TweakId::DisableWidgetsWebView2 => {
            let st = reg_write_dword(HKEY_CURRENT_USER, PATH_EXPLORER_ADVANCED, VAL_TASKBAR_DA, 0);
            tweak_result_from_win32(id, st, "Disabled Windows Widgets (TaskbarDa = 0).")
        }
        TweakId::DisableCopilot => {
            let st = reg_write_dword(
                HKEY_CURRENT_USER,
                PATH_COPILOT_POLICY,
                VAL_TURN_OFF_COPILOT,
                1,
            );
            tweak_result_from_win32(id, st, "Disabled Windows Copilot policy.")
        }
        TweakId::DisableBackgroundApps => {
            let st = reg_write_dword(
                HKEY_CURRENT_USER,
                PATH_BACKGROUND_APPS,
                VAL_GLOBAL_USER_DISABLED,
                1,
            );
            tweak_result_from_win32(id, st, "Disabled global background apps.")
        }
        TweakId::DisableTelemetry => {
            let st = reg_write_dword(
                HKEY_LOCAL_MACHINE,
                PATH_DATA_COLLECTION,
                VAL_ALLOW_TELEMETRY,
                0,
            );
            tweak_result_from_win32(id, st, "Set HKLM AllowTelemetry policy to 0.")
        }
        TweakId::ShellReplaceExplorer => {
            let shell_exe = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "nothing-os.exe".to_string());
            let st = reg_write_sz(HKEY_CURRENT_USER, PATH_WINLOGON, VAL_SHELL, &shell_exe);
            tweak_result_from_win32(id, st, "Updated HKCU Winlogon Shell to Nothing Desktop OS.")
        }
    }
}

fn restore_dword(
    id: TweakId,
    root: HKEY,
    subkey: &str,
    value_name: &str,
    original: Option<u32>,
) -> TweakResult {
    let status = match original {
        Some(v) => reg_write_dword(root, subkey, value_name, v),
        None => reg_delete_value(root, subkey, value_name),
    };
    tweak_result_from_win32(id, status, "Restored original registry value.")
}

fn restore_sz(
    id: TweakId,
    root: HKEY,
    subkey: &str,
    value_name: &str,
    original: Option<&str>,
) -> TweakResult {
    let status = match original {
        Some(v) => reg_write_sz(root, subkey, value_name, v),
        None => reg_delete_value(root, subkey, value_name),
    };
    tweak_result_from_win32(id, status, "Restored original registry string value.")
}

/// Restores all registry values from the immutable backup file.
/// Removes added values if the original snapshot recorded `None`.
pub fn restore_all_defaults(backup_path: &Path) -> Vec<TweakResult> {
    let Some(backup) = load_backup(backup_path) else {
        return [
            TweakId::DisableWidgetsWebView2,
            TweakId::DisableCopilot,
            TweakId::DisableBackgroundApps,
            TweakId::DisableTelemetry,
            TweakId::ShellReplaceExplorer,
        ]
        .into_iter()
        .map(|id| TweakResult {
            id,
            applied: false,
            requires_admin: false,
            message: "Original backup file missing or unreadable; nothing restored.".to_string(),
        })
        .collect();
    };

    vec![
        restore_dword(
            TweakId::DisableWidgetsWebView2,
            HKEY_CURRENT_USER,
            PATH_EXPLORER_ADVANCED,
            VAL_TASKBAR_DA,
            backup.widgets_taskbar_da,
        ),
        restore_dword(
            TweakId::DisableCopilot,
            HKEY_CURRENT_USER,
            PATH_COPILOT_POLICY,
            VAL_TURN_OFF_COPILOT,
            backup.copilot_disabled,
        ),
        restore_dword(
            TweakId::DisableBackgroundApps,
            HKEY_CURRENT_USER,
            PATH_BACKGROUND_APPS,
            VAL_GLOBAL_USER_DISABLED,
            backup.background_apps_disabled,
        ),
        restore_dword(
            TweakId::DisableTelemetry,
            HKEY_LOCAL_MACHINE,
            PATH_DATA_COLLECTION,
            VAL_ALLOW_TELEMETRY,
            backup.telemetry_level,
        ),
        restore_sz(
            TweakId::ShellReplaceExplorer,
            HKEY_CURRENT_USER,
            PATH_WINLOGON,
            VAL_SHELL,
            backup.winlogon_shell.as_deref(),
        ),
    ]
}

struct RefitParams {
    work_area: RECT,
    skip_hwnd: isize,
}

unsafe extern "system" fn refit_maximized_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let params = &*(lparam.0 as *const RefitParams);
    if hwnd.0 as isize == params.skip_hwnd || !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }
    if IsZoomed(hwnd).as_bool() {
        let r = params.work_area;
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            r.left,
            r.top,
            (r.right - r.left).max(400),
            (r.bottom - r.top).max(300),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    BOOL(1)
}

/// Win32 Taskbar, `ABE_TOP` AppBar & `explorer.exe` safety guard. Automatically restores the
/// taskbar, unregisters AppBar, and restores original desktop work area on drop.
pub struct ShellGuard {
    taskbar_hidden: bool,
    orig_work_area: Option<RECT>,
    orig_taskbar_state: Option<isize>,
    appbar_hwnd: isize,
}

impl Default for ShellGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellGuard {
    pub fn new() -> Self {
        Self {
            taskbar_hidden: false,
            orig_work_area: None,
            orig_taskbar_state: None,
            appbar_hwnd: 0,
        }
    }

    /// Switches native Windows taskbar to `ABS_AUTOHIDE` (so Windows 11 actually releases
    /// the 48px bottom AppBar reservation!), hides `Shell_TrayWnd`, sets desktop work area
    /// to TRUE 100% fullscreen `(0, 0, sw, sh)`, and refits currently maximized windows.
    pub fn engage_desktop_shell(&mut self, _top_margin_px: i32, overlay_hwnd: HWND) {
        unsafe {
            let class_w = to_wide("Shell_TrayWnd");
            if let Ok(tray_hwnd) = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
                if !tray_hwnd.is_invalid() {
                    let mut abd = APPBARDATA {
                        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                        hWnd: tray_hwnd,
                        ..Default::default()
                    };
                    if self.orig_taskbar_state.is_none() {
                        let cur = SHAppBarMessage(ABM_GETSTATE, &mut abd) as isize;
                        self.orig_taskbar_state = Some(cur);
                    }
                    abd.lParam = LPARAM(ABS_AUTOHIDE as isize);
                    let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);
                }
            }
        }
        self.hide_windows_taskbar();
        unsafe {
            let mut orig = RECT::default();
            if SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut orig as *mut RECT as *mut std::ffi::c_void),
                Default::default(),
            )
            .is_ok()
            {
                if self.orig_work_area.is_none() {
                    self.orig_work_area = Some(orig);
                }
            }

            let sw = GetSystemMetrics(SM_CXSCREEN).max(800);
            let sh = GetSystemMetrics(SM_CYSCREEN).max(600);

            let mut new_wa = RECT {
                left: 0,
                top: 0,
                right: sw,
                bottom: sh,
            };
            let _ = SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some(&mut new_wa as *mut RECT as *mut std::ffi::c_void),
                SPIF_SENDCHANGE,
            );

            let params = RefitParams {
                work_area: new_wa,
                skip_hwnd: overlay_hwnd.0 as isize,
            };
            let _ = EnumWindows(
                Some(refit_maximized_window_cb),
                LPARAM(&params as *const RefitParams as isize),
            );
        }
    }

    pub fn hide_windows_taskbar(&mut self) {
        for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let class_w = to_wide(cls);
            if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                if !hwnd.is_invalid() {
                    unsafe {
                        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                        if (ex & WS_EX_LAYERED.0 as isize) == 0 {
                            let _ = SetWindowLongPtrW(
                                hwnd,
                                GWL_EXSTYLE,
                                ex | WS_EX_LAYERED.0 as isize,
                            );
                        }
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    self.taskbar_hidden = true;
                }
            }
        }
    }

    /// Re-hides `Shell_TrayWnd` if Windows Explorer attempts to auto-unhide it when the user
    /// hovers the bottom screen edge for Nothing Dock (O(1) fast path when already hidden).
    pub fn keep_taskbar_hidden(&self) {
        if !self.taskbar_hidden {
            return;
        }
        for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let class_w = to_wide(cls);
            if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                if !hwnd.is_invalid() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                    unsafe {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
        }
    }

    pub fn restore_windows_taskbar(&mut self) {
        if self.appbar_hwnd != 0 {
            unsafe {
                let mut abd = APPBARDATA {
                    cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                    hWnd: HWND(self.appbar_hwnd as *mut std::ffi::c_void),
                    ..Default::default()
                };
                let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            self.appbar_hwnd = 0;
        }
        if let Some(orig_state) = self.orig_taskbar_state.take() {
            let class_w = to_wide("Shell_TrayWnd");
            if let Ok(tray_hwnd) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                if !tray_hwnd.is_invalid() {
                    let mut abd = APPBARDATA {
                        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                        hWnd: tray_hwnd,
                        lParam: LPARAM(orig_state),
                        ..Default::default()
                    };
                    unsafe {
                        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);
                    }
                }
            }
        }
        for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let class_w = to_wide(cls);
            if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                if !hwnd.is_invalid() {
                    unsafe {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                        let _ = ShowWindow(hwnd, SW_SHOW);
                    }
                }
            }
        }
        if let Some(mut orig) = self.orig_work_area.take() {
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_SETWORKAREA,
                    0,
                    Some(&mut orig as *mut RECT as *mut std::ffi::c_void),
                    SPIF_SENDCHANGE,
                );
                let params = RefitParams {
                    work_area: orig,
                    skip_hwnd: 0,
                };
                let _ = EnumWindows(
                    Some(refit_maximized_window_cb),
                    LPARAM(&params as *const RefitParams as isize),
                );
            }
        }
        self.taskbar_hidden = false;
    }

    /// Emergency recovery: unhides `Shell_TrayWnd`, or launches `explorer.exe` if missing.
    pub fn restore_explorer_emergency() {
        for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let class_w = to_wide(cls);
            match unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
                Ok(hwnd) if !hwnd.is_invalid() => unsafe {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                    let _ = ShowWindow(hwnd, SW_SHOW);
                },
                _ if cls == "Shell_TrayWnd" => {
                    let _ = std::process::Command::new("explorer.exe").spawn();
                }
                _ => {}
            }
        }
    }
}

impl Drop for ShellGuard {
    fn drop(&mut self) {
        if self.taskbar_hidden || self.orig_work_area.is_some() || self.appbar_hwnd != 0 {
            self.restore_windows_taskbar();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "nothing_os_opt_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn backup_snapshot_never_overwrites_original() {
        let dir = temp_test_dir("no_overwrite");
        let backup_path = dir.join("nested").join("optimizer-backup.json");

        let original = OptimizerBackup::sample_defaults();
        let created = create_backup_if_missing(&backup_path, original.clone())
            .expect("initial backup creation should succeed");
        assert!(created, "first call should create the backup file");
        assert!(
            !backup_path.with_file_name("optimizer-backup.json.tmp").exists(),
            "temporary file should be renamed away"
        );

        let altered = OptimizerBackup {
            widgets_taskbar_da: Some(0),
            copilot_disabled: Some(1),
            background_apps_disabled: Some(1),
            telemetry_level: Some(0),
            winlogon_shell: Some("nothing-os.exe".to_string()),
        };
        let overwritten = create_backup_if_missing(&backup_path, altered)
            .expect("second call should succeed without error");
        assert!(!overwritten, "second call must NOT overwrite existing backup");

        let loaded = load_backup(&backup_path).expect("backup should load cleanly");
        assert_eq!(loaded, original);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_load_returns_none_on_missing_or_corrupt() {
        let dir = temp_test_dir("missing_corrupt");
        let backup_path = dir.join("optimizer-backup.json");

        assert_eq!(load_backup(&backup_path), None);

        fs::create_dir_all(&dir).expect("create temp dir");
        fs::write(&backup_path, "{ invalid json !!!").expect("write corrupt backup");
        assert_eq!(load_backup(&backup_path), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tweak_result_flags_admin_cleanly() {
        let denied = tweak_result_from_win32(
            TweakId::DisableTelemetry,
            ERROR_ACCESS_DENIED,
            "ok",
        );
        assert_eq!(denied.id, TweakId::DisableTelemetry);
        assert!(!denied.applied);
        assert!(denied.requires_admin);
        assert!(denied.message.contains("Administrator"));

        let ok = tweak_result_from_win32(
            TweakId::DisableCopilot,
            ERROR_SUCCESS,
            "Disabled Windows Copilot policy.",
        );
        assert_eq!(ok.id, TweakId::DisableCopilot);
        assert!(ok.applied);
        assert!(!ok.requires_admin);

        // ShellGuard starts clean and dropping without hiding does not touch taskbar.
        let guard = ShellGuard::new();
        assert!(!guard.taskbar_hidden);
        drop(guard);
    }
}
