//! Universal Windows 11 Notification & WhatsApp Watcher (anti-cheat safe, zero DLL injection).
//! Captures ALL incoming Windows 11 toast banners (WhatsApp Web, Antigravity, Chrome/Brave/Edge,
//! Discord, system alerts, etc.) via UI Automation (`IUIAutomation`) on `Windows.UI.Core.CoreWindow`,
//! immediately hides the native Windows banner so DOTS.OS is the single clean notification UI,
//! and keeps a WhatsApp window-title unread fallback.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Subtree};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, ShowWindow,
    SW_HIDE,
};

use crate::shell::alt_tab::map_exe_and_title_to_svg;

#[derive(Debug, Clone)]
pub struct IncomingWaToast {
    pub app_name: String,
    pub sender: String,
    pub body: String,
    pub icon_svg: String,
}

fn is_toast_chrome_noise(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    if l.is_empty() || l.len() > 240 {
        return true;
    }
    matches!(
        l.as_str(),
        "new notification"
            | "pemberitahuan baru"
            | "notification"
            | "pemberitahuan"
            | "close"
            | "tutup"
            | "dismiss"
            | "tutup pemberitahuan"
            | "close notification"
            | "settings"
            | "pengaturan"
            | "more options"
            | "opsi lainnya"
            | "expand"
            | "perluas"
            | "collapse"
            | "ciutkan"
            | "scroll"
            | "vertical"
            | "horizontal"
    )
}

pub fn parse_uia_toast_lines(raw_lines: &[String]) -> Option<IncomingWaToast> {
    let mut lines: Vec<String> = Vec::new();
    for raw in raw_lines {
        let trimmed = raw.trim();
        if is_toast_chrome_noise(trimmed) {
            continue;
        }
        if lines
            .last()
            .is_some_and(|prev| prev.eq_ignore_ascii_case(trimmed))
        {
            continue;
        }
        lines.push(trimmed.to_string());
    }
    if lines.is_empty() {
        return None;
    }

    let (app_name, sender, body) = if lines.len() >= 3 {
        (lines[0].clone(), lines[1].clone(), lines[2].clone())
    } else if lines.len() == 2 {
        (lines[0].clone(), lines[0].clone(), lines[1].clone())
    } else {
        ("System".to_string(), lines[0].clone(), "Notifikasi baru masuk".to_string())
    };

    let combined = format!("{app_name} {sender} {body}").to_ascii_lowercase();
    let (norm_app, icon_svg) = if combined.contains("whatsapp") || combined.contains("web.whatsapp") {
        ("WhatsApp".to_string(), "whatsapp.svg".to_string())
    } else if combined.contains("antigravity") {
        ("Antigravity".to_string(), "antigravity.svg".to_string())
    } else {
        let stem = map_exe_and_title_to_svg(&app_name, &sender);
        (app_name, format!("{stem}.svg"))
    };

    Some(IncomingWaToast {
        app_name: norm_app,
        sender,
        body,
        icon_svg,
    })
}

unsafe extern "system" fn find_win_toast_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut cls_buf = [0u16; 64];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    if cls_len <= 0 {
        return BOOL(1);
    }
    let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if cls != "Windows.UI.Core.CoreWindow" {
        return BOOL(1);
    }
    let tlen = GetWindowTextLengthW(hwnd);
    if tlen <= 0 || tlen >= 128 {
        return BOOL(1);
    }
    let mut tbuf = [0u16; 128];
    let copied = GetWindowTextW(hwnd, &mut tbuf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&tbuf[..copied as usize]).to_ascii_lowercase();
    if title.contains("notification") || title.contains("pemberitahuan") {
        let out = &mut *(lparam.0 as *mut Option<HWND>);
        *out = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

fn find_visible_windows_toast_hwnd() -> Option<HWND> {
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(
            Some(find_win_toast_cb),
            LPARAM(&mut found as *mut Option<HWND> as isize),
        );
    }
    found
}

fn read_toast_uia_lines(uia: &IUIAutomation, hwnd: HWND) -> Vec<String> {
    let mut lines = Vec::new();
    unsafe {
        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return lines;
        };
        let Ok(cond) = uia.CreateTrueCondition() else {
            return lines;
        };
        let Ok(arr) = root.FindAll(TreeScope_Subtree, &cond) else {
            return lines;
        };
        let count = arr.Length().unwrap_or(0).min(40);
        for i in 0..count {
            if let Ok(el) = arr.GetElement(i) {
                if let Ok(name) = el.CurrentName() {
                    let s = name.to_string();
                    if !s.trim().is_empty() {
                        lines.push(s);
                    }
                }
            }
        }
    }
    lines
}

/// Spawns a low-overhead background thread that captures ALL Windows 11 toast notifications
/// (WhatsApp Web, Antigravity, Discord, system alerts, etc.) via UIA and hides the native
/// Windows banner so only DOTS.OS displays notifications.
pub fn spawn_wa_notification_watcher() -> Receiver<IncomingWaToast> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("nothing-os-notif-watcher".to_string())
        .spawn(move || {
            let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let uia: Option<IUIAutomation> =
                unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok() };

            let mut last_sig = String::new();
            let mut last_sig_time = Instant::now() - Duration::from_secs(30);
            let mut last_title_poll = Instant::now();
            let mut last_wa_unread: u32 = detect_whatsapp_title_unread_count();

            loop {
                thread::sleep(Duration::from_millis(180));

                // 1) Primary universal path: Windows 11 native toast CoreWindow via UIA
                if let Some(toast_hwnd) = find_visible_windows_toast_hwnd() {
                    if let Some(ref auto) = uia {
                        let lines = read_toast_uia_lines(auto, toast_hwnd);
                        if let Some(toast) = parse_uia_toast_lines(&lines) {
                            // Suppress native Windows banner immediately so user only sees DOTS.OS!
                            unsafe {
                                let _ = ShowWindow(toast_hwnd, SW_HIDE);
                            }
                            let sig = format!("{}|{}|{}", toast.app_name, toast.sender, toast.body);
                            let now = Instant::now();
                            if sig != last_sig || now.duration_since(last_sig_time) > Duration::from_secs(6) {
                                last_sig = sig;
                                last_sig_time = now;
                                if tx.send(toast).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }

                // 2) Fallback path (~2.2s): WhatsApp unread count in window title `(1) WhatsApp`
                if last_title_poll.elapsed() >= Duration::from_millis(2200) {
                    last_title_poll = Instant::now();
                    let cur_unread = detect_whatsapp_title_unread_count();
                    if cur_unread > last_wa_unread {
                        let diff = cur_unread - last_wa_unread;
                        let body = if diff == 1 {
                            "1 pesan baru masuk · Tekan Alt+R untuk balas".to_string()
                        } else {
                            format!("{diff} pesan baru masuk · Tekan Alt+R untuk balas")
                        };
                        // Avoid duplicating if UIA just caught a WhatsApp toast < 4s ago
                        if last_sig_time.elapsed() > Duration::from_secs(4) {
                            if tx
                                .send(IncomingWaToast {
                                    app_name: "WhatsApp".to_string(),
                                    sender: "WhatsApp".to_string(),
                                    body,
                                    icon_svg: "whatsapp.svg".to_string(),
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    last_wa_unread = cur_unread;
                }
            }

            if com_ok {
                unsafe { CoUninitialize() };
            }
        });
    rx
}

fn parse_wa_unread_from_title(title: &str) -> Option<u32> {
    if !title.to_lowercase().contains("whatsapp") {
        return None;
    }
    let start = title.find('(')?;
    let end = title[start + 1..].find(')')?;
    title[start + 1..start + 1 + end].trim().parse::<u32>().ok()
}

unsafe extern "system" fn find_wa_title_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let out = &mut *(lparam.0 as *mut u32);
    let len = GetWindowTextLengthW(hwnd);
    if len > 0 && len < 256 {
        let mut buf = [0u16; 256];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied > 0 {
            let title = String::from_utf16_lossy(&buf[..copied as usize]);
            if let Some(cnt) = parse_wa_unread_from_title(&title) {
                *out = (*out).max(cnt);
            }
        }
    }
    BOOL(1)
}

fn detect_whatsapp_title_unread_count() -> u32 {
    let mut best = 0u32;
    unsafe {
        let _ = EnumWindows(Some(find_wa_title_cb), LPARAM(&mut best as *mut u32 as isize));
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_whatsapp_unread_badge_from_window_title() {
        assert_eq!(parse_wa_unread_from_title("(3) WhatsApp"), Some(3));
        assert_eq!(parse_wa_unread_from_title("(12) WhatsApp — Brave"), Some(12));
        assert_eq!(parse_wa_unread_from_title("WhatsApp"), None);
        assert_eq!(parse_wa_unread_from_title("(2) Discord"), None);
    }

    #[test]
    fn parses_uia_toast_lines_for_wa_web_and_antigravity() {
        let wa = parse_uia_toast_lines(&[
            "New notification".into(),
            "Google Chrome".into(),
            "web.whatsapp.com · Budi".into(),
            "Gas mabar sekarang!".into(),
            "Close".into(),
        ])
        .expect("should parse WA Web toast");
        assert_eq!(wa.app_name, "WhatsApp");
        assert_eq!(wa.icon_svg, "whatsapp.svg");
        assert_eq!(wa.body, "Gas mabar sekarang!");

        let ag = parse_uia_toast_lines(&[
            "Antigravity".into(),
            "Approval needed".into(),
            "Run cargo test in F:\\NOTHING-OS?".into(),
        ])
        .expect("should parse Antigravity toast");
        assert_eq!(ag.app_name, "Antigravity");
        assert_eq!(ag.icon_svg, "antigravity.svg");
        assert_eq!(ag.sender, "Approval needed");
    }
}
