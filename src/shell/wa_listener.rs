//! Real-Time Universal Windows 11 Notification Watcher (anti-cheat safe, zero DLL injection).
//! 1. Monitors `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db-wal` in real time (~300ms)
//!    to capture EVERY incoming Windows notification (WhatsApp Web, Antigravity, Discord, NVIDIA,
//!    Chrome/Brave/Edge, Steam, system alerts, etc.) with exact real-time sender & message text
//!    (zero SQLite dependency, zero MSIX requirement!).
//! 2. Immediately hides native Windows 11 toast `CoreWindow` banners so DOTS.OS is the single UI.
//! 3. Maps each app to its authentic solid-fill SVG icon (falling back to dedicated `bell.svg`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, ShowWindow,
    SW_HIDE,
};

use crate::shell::alt_tab::map_exe_and_title_to_svg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingWaToast {
    pub app_name: String,
    pub sender: String,
    pub body: String,
    pub icon_svg: String,
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
}

fn classify_toast_app_and_icon(raw_xml: &str, texts: &[String]) -> (String, String) {
    let joined = format!(
        "{} {}",
        raw_xml.to_ascii_lowercase(),
        texts.join(" ").to_ascii_lowercase()
    );
    if joined.contains("whatsapp") || joined.contains("wa.me") {
        return ("WhatsApp".to_string(), "whatsapp.svg".to_string());
    }
    if joined.contains("antigravity") {
        return ("Antigravity".to_string(), "antigravity.svg".to_string());
    }
    if joined.contains("nvidia") || joined.contains("geforce") || joined.contains("nvapp") {
        return ("NVIDIA".to_string(), "nvidia.svg".to_string());
    }
    if joined.contains("discord") {
        return ("Discord".to_string(), "discord.svg".to_string());
    }
    if joined.contains("telegram") {
        return ("Telegram".to_string(), "telegram.svg".to_string());
    }
    if joined.contains("slack") {
        return ("Slack".to_string(), "slack.svg".to_string());
    }
    if joined.contains("steam") {
        return ("Steam".to_string(), "steam.svg".to_string());
    }
    if joined.contains("valorant") {
        return ("VALORANT".to_string(), "valorant.svg".to_string());
    }
    if joined.contains("riot") {
        return ("Riot".to_string(), "riot.svg".to_string());
    }
    if joined.contains("spotify") {
        return ("Spotify".to_string(), "spotify.svg".to_string());
    }
    if joined.contains("chrome") {
        return ("Chrome".to_string(), "chrome.svg".to_string());
    }
    if joined.contains("brave") {
        return ("Brave".to_string(), "browser.svg".to_string());
    }
    if joined.contains("msedge") || joined.contains("microsoft edge") {
        return ("Edge".to_string(), "microsoft_edge.svg".to_string());
    }
    if joined.contains("security") || joined.contains("defender") {
        return ("Security".to_string(), "windows_security.svg".to_string());
    }
    if joined.contains("outlook") || joined.contains("mail") {
        return ("Mail".to_string(), "microsoft_outlook.svg".to_string());
    }

    // Try mapping first text if it matches a known app, otherwise use dedicated `bell.svg`!
    if let Some(first) = texts.first() {
        let stem = map_exe_and_title_to_svg(first, first);
        if stem != "monitor" && stem != "terminal" {
            return (first.clone(), format!("{stem}.svg"));
        }
    }
    ("Notification".to_string(), "bell.svg".to_string())
}

/// Extracts `<toast ...>...</toast>` XML payloads from raw bytes (e.g. `wpndatabase.db-wal`).
pub fn extract_toasts_from_wal_bytes(bytes: &[u8]) -> Vec<IncomingWaToast> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut pos = 0usize;

    while let Some(rel_start) = text[pos..].find("<toast") {
        let start = pos + rel_start;
        let Some(rel_end) = text[start..].find("</toast>") else {
            break;
        };
        let end = start + rel_end + "</toast>".len();
        let xml = &text[start..end];
        pos = end;

        if xml.len() > 8192 {
            continue;
        }
        if let Some(parsed) = parse_toast_xml(xml) {
            out.push(parsed);
        }
    }
    out
}

/// Parses a single Windows `<toast>...</toast>` XML payload into `(app_name, sender, body, icon_svg)`.
pub fn parse_toast_xml(xml: &str) -> Option<IncomingWaToast> {
    let mut texts: Vec<String> = Vec::new();
    let mut p = 0usize;
    while let Some(rel) = xml[p..].find("<text") {
        let t_start = p + rel;
        let Some(gt_rel) = xml[t_start..].find('>') else {
            break;
        };
        let content_start = t_start + gt_rel + 1;
        // Skip self-closing `<text .../>`
        if xml[t_start..content_start].ends_with("/>") {
            p = content_start;
            continue;
        }
        let Some(close_rel) = xml[content_start..].find("</text>") else {
            break;
        };
        let raw_val = &xml[content_start..content_start + close_rel];
        let val = decode_xml_entities(raw_val).trim().to_string();
        if !val.is_empty() {
            texts.push(val);
        }
        p = content_start + close_rel + "</text>".len();
    }

    if texts.is_empty() {
        return None;
    }

    let (app_name, icon_svg) = classify_toast_app_and_icon(xml, &texts);
    let (sender, body) = if texts.len() >= 2 {
        (texts[0].clone(), texts[1..].join(" · "))
    } else {
        (app_name.clone(), texts[0].clone())
    };

    Some(IncomingWaToast {
        app_name,
        sender,
        body,
        icon_svg,
    })
}

fn toast_hash(t: &IncomingWaToast) -> u64 {
    let mut h = DefaultHasher::new();
    t.app_name.hash(&mut h);
    t.sender.hash(&mut h);
    t.body.hash(&mut h);
    h.finish()
}

fn wpn_wal_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("Microsoft")
            .join("Windows")
            .join("Notifications")
            .join("wpndatabase.db-wal"),
    )
}

unsafe extern "system" fn hide_win_toast_cb(hwnd: HWND, _lparam: LPARAM) -> BOOL {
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
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    BOOL(1)
}

fn suppress_native_windows_toast_banner() {
    unsafe {
        let _ = EnumWindows(Some(hide_win_toast_cb), LPARAM(0));
    }
}

/// Spawns a lightweight background watcher that reads real-time Windows notifications from
/// `wpndatabase.db-wal` (all apps: WhatsApp Web, Antigravity, NVIDIA, Discord, Chrome, etc.)
/// and suppresses native Windows toast banners so only DOTS.OS displays notifications.
pub fn spawn_wa_notification_watcher() -> Receiver<IncomingWaToast> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("nothing-os-notif-watcher".to_string())
        .spawn(move || {
            let wal_path = wpn_wal_path();
            let mut seen_hashes: HashSet<u64> = HashSet::new();
            let mut last_len: u64 = 0;
            let mut last_mtime: Option<SystemTime> = None;

            // Seed existing WAL toasts so we never replay old notifications on launch.
            if let Some(ref p) = wal_path {
                if let Ok(meta) = fs::metadata(p) {
                    last_len = meta.len();
                    last_mtime = meta.modified().ok();
                }
                if let Ok(bytes) = fs::read(p) {
                    for t in extract_toasts_from_wal_bytes(&bytes) {
                        seen_hashes.insert(toast_hash(&t));
                    }
                }
            }

            loop {
                thread::sleep(Duration::from_millis(300));
                suppress_native_windows_toast_banner();

                let Some(ref p) = wal_path else {
                    continue;
                };
                let Ok(meta) = fs::metadata(p) else {
                    continue;
                };
                let cur_len = meta.len();
                let cur_mtime = meta.modified().ok();
                if cur_len == last_len && cur_mtime == last_mtime {
                    continue;
                }
                last_len = cur_len;
                last_mtime = cur_mtime;

                let Ok(bytes) = fs::read(p) else {
                    continue;
                };
                // Scan tail (last 512 KB) for newly appended real-time toast XML payloads
                let tail_start = bytes.len().saturating_sub(512 * 1024);
                let toasts = extract_toasts_from_wal_bytes(&bytes[tail_start..]);
                for t in toasts {
                    let h = toast_hash(&t);
                    if seen_hashes.insert(h) {
                        if seen_hashes.len() > 2048 {
                            seen_hashes.clear();
                            seen_hashes.insert(h);
                        }
                        if tx.send(t).is_err() {
                            return;
                        }
                    }
                }
            }
        });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_time_windows_toast_xml_for_all_apps_with_distinct_icons() {
        let ag_xml = r#"<toast><visual><binding template="ToastGeneric"><text>Antigravity</text><text>Agent finished: DOTS OS HERO</text></binding></visual></toast>"#;
        let ag = parse_toast_xml(ag_xml).expect("Antigravity XML should parse");
        assert_eq!(ag.app_name, "Antigravity");
        assert_eq!(ag.sender, "Antigravity");
        assert_eq!(ag.body, "Agent finished: DOTS OS HERO");
        assert_eq!(ag.icon_svg, "antigravity.svg");

        let nv_xml = r#"<toast launch="nvidiaapp://route/#nvapp/rewards"><visual><binding template="ToastGeneric"><text>New Reward Available</text><text>War Thunder GeForce Reward</text></binding></visual></toast>"#;
        let nv = parse_toast_xml(nv_xml).expect("NVIDIA XML should parse");
        assert_eq!(nv.app_name, "NVIDIA");
        assert_eq!(nv.icon_svg, "nvidia.svg");

        let wa_xml = r#"<toast launch="https://web.whatsapp.com"><visual><binding template="ToastGeneric"><text>Budi</text><text>Gas mabar sekarang &amp; push rank!</text></binding></visual></toast>"#;
        let wa = parse_toast_xml(wa_xml).expect("WA Web XML should parse");
        assert_eq!(wa.app_name, "WhatsApp");
        assert_eq!(wa.sender, "Budi");
        assert_eq!(wa.body, "Gas mabar sekarang & push rank!");
        assert_eq!(wa.icon_svg, "whatsapp.svg");

        let generic_xml = r#"<toast><visual><binding template="ToastGeneric"><text>Battery Low</text><text>Plug in your PC soon</text></binding></visual></toast>"#;
        let gen = parse_toast_xml(generic_xml).expect("Generic XML should parse");
        assert_eq!(gen.icon_svg, "bell.svg");
        assert_ne!(gen.icon_svg, "whatsapp.svg");

        // Multi-toast extraction from binary WAL buffer with garbage bytes around XML
        let mut wal_buf = vec![0u8, 0xFF, 0x42, 0x10];
        wal_buf.extend_from_slice(ag_xml.as_bytes());
        wal_buf.extend_from_slice(&[0u8, 0x99, 0x00]);
        wal_buf.extend_from_slice(wa_xml.as_bytes());
        let extracted = extract_toasts_from_wal_bytes(&wal_buf);
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0].icon_svg, "antigravity.svg");
        assert_eq!(extracted[1].icon_svg, "whatsapp.svg");
    }
}
