//! Lightweight background WhatsApp & Windows 11 notification watcher (anti-cheat safe, zero DLL injection).
//! Polls Windows `UserNotificationListener` when permitted and falls back to WhatsApp window unread-title detection.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
};

#[derive(Debug, Clone)]
pub struct IncomingWaToast {
    pub sender: String,
    pub body: String,
}

/// Spawns a low-overhead background thread (1.5s interval) that forwards live WhatsApp
/// notifications into the Nothing OS Gaming Overlay.
pub fn spawn_wa_notification_watcher() -> Receiver<IncomingWaToast> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("nothing-os-wa-watcher".to_string())
        .spawn(move || {
            let mut seen_ids: HashSet<u32> = HashSet::new();
            let mut last_wa_unread: u32 = 0;

            let listener = UserNotificationListener::Current().ok();
            let listener_allowed = listener
                .as_ref()
                .and_then(|l| l.RequestAccessAsync().ok())
                .and_then(|op| op.get().ok())
                .map(|st| st == UserNotificationListenerAccessStatus::Allowed)
                .unwrap_or(false);

            // Seed existing notification IDs so we don't replay old messages on launch.
            if listener_allowed {
                if let Some(ref l) = listener {
                    if let Ok(op) = l.GetNotificationsAsync(NotificationKinds::Toast) {
                        if let Ok(list) = op.get() {
                            if let Ok(n) = list.Size() {
                                for i in 0..n {
                                    if let Ok(item) = list.GetAt(i) {
                                        if let Ok(id) = item.Id() {
                                            seen_ids.insert(id);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            loop {
                thread::sleep(Duration::from_millis(2500));

                // 1) Primary path: Windows UserNotificationListener (full sender + message text)
                if listener_allowed {
                    if let Some(ref l) = listener {
                        if let Ok(op) = l.GetNotificationsAsync(NotificationKinds::Toast) {
                            if let Ok(list) = op.get() {
                                if let Ok(n) = list.Size() {
                                    for i in 0..n {
                                        let Ok(item) = list.GetAt(i) else { continue };
                                        let Ok(id) = item.Id() else { continue };
                                        if !seen_ids.insert(id) {
                                            continue;
                                        }
                                        let app_name = item
                                            .AppInfo()
                                            .ok()
                                            .and_then(|a| a.DisplayInfo().ok())
                                            .and_then(|d| d.DisplayName().ok())
                                            .map(|s| s.to_string())
                                            .unwrap_or_default();
                                        if !app_name.to_lowercase().contains("whatsapp") {
                                            continue;
                                        }
                                        let mut lines = Vec::new();
                                        if let Ok(notif) = item.Notification() {
                                            if let Ok(vis) = notif.Visual() {
                                                if let Ok(binding_name) =
                                                    KnownNotificationBindings::ToastGeneric()
                                                {
                                                    if let Ok(b) = vis.GetBinding(&binding_name) {
                                                        if let Ok(texts) = b.GetTextElements() {
                                                            if let Ok(tn) = texts.Size() {
                                                                for ti in 0..tn {
                                                                    if let Ok(el) = texts.GetAt(ti) {
                                                                        if let Ok(txt) = el.Text() {
                                                                            let s = txt.to_string();
                                                                            if !s.trim().is_empty() {
                                                                                lines.push(s);
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        let sender = lines
                                            .first()
                                            .cloned()
                                            .unwrap_or_else(|| "WhatsApp".to_string());
                                        let body = lines
                                            .get(1)
                                            .cloned()
                                            .unwrap_or_else(|| "Pesan baru masuk".to_string());
                                        if tx.send(IncomingWaToast { sender, body }).is_err() {
                                            return;
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    // 2) Fallback path for unpackaged exe without notification access:
                    // detect unread count increase in WhatsApp desktop/web window title e.g. `(1) WhatsApp`.
                    let cur_unread = detect_whatsapp_title_unread_count();
                    if cur_unread > last_wa_unread {
                        let diff = cur_unread - last_wa_unread;
                        let body = if diff == 1 {
                            "1 pesan baru masuk · Tekan Alt+R untuk balas".to_string()
                        } else {
                            format!("{diff} pesan baru masuk · Tekan Alt+R untuk balas")
                        };
                        if tx
                            .send(IncomingWaToast {
                                sender: "WhatsApp".to_string(),
                                body,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    last_wa_unread = cur_unread;
                }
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
}
