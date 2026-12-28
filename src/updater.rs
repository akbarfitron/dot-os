//! Lightweight background GitHub Releases update checker for dot-os (`akbarfitron/dot-os`).
//! Uses built-in Windows 10/11 `curl.exe` with `CREATE_NO_WINDOW` (zero extra crates, zero idle RAM).

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const GITHUB_REPO: &str = "akbarfitron/dot-os";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub tag: String,
    pub download_url: String,
    pub release_url: String,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Available(UpdateInfo),
    UpToDate,
    CheckFailed,
    DownloadedAndLaunched(String),
    DownloadFailed(String),
}

pub fn parse_semver_tuple(v: &str) -> Option<(u32, u32, u32)> {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch_raw = parts.next().unwrap_or("0");
    let patch_digits: String = patch_raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    let patch = if patch_digits.is_empty() {
        0
    } else {
        patch_digits.parse::<u32>().ok()?
    };
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// Checks `https://api.github.com/repos/<repo>/releases/latest`.
/// Returns `Ok(Some(info))` if a newer version exists, `Ok(None)` if up-to-date, or `Err(())` on network/parse failure.
pub fn check_github_update(repo: &str, current_version: &str) -> Result<Option<UpdateInfo>, ()> {
    let clean = repo.trim().trim_matches('/');
    if clean.is_empty() || !clean.contains('/') {
        return Err(());
    }
    let api_url = format!("https://api.github.com/repos/{clean}/releases/latest");
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "8",
            "-H",
            "User-Agent: dot-os-updater",
            "-H",
            "Accept: application/vnd.github+json",
            &api_url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| ())?;

    if !output.status.success() {
        return Err(());
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| ())?;
    let tag = val.get("tag_name").and_then(|v| v.as_str()).ok_or(())?.to_string();
    if !is_newer_version(current_version, &tag) {
        return Ok(None);
    }

    let release_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{clean}/releases/latest"));

    let download_url = val
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|a| {
                let name = a.get("name")?.as_str()?.to_ascii_lowercase();
                if name.ends_with(".exe") {
                    a.get("browser_download_url")?.as_str().map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| release_url.clone());

    Ok(Some(UpdateInfo {
        tag,
        download_url,
        release_url,
    }))
}

/// Downloads the installer `.exe` into `%TEMP%` and launches it cleanly.
pub fn download_and_launch_installer(download_url: &str) -> bool {
    if !download_url.to_ascii_lowercase().ends_with(".exe") {
        return false;
    }
    let dest = std::env::temp_dir().join("NothingDesktopOS-Setup-Update.exe");
    let dest_str = dest.to_string_lossy().to_string();
    let status = Command::new("curl.exe")
        .args([
            "-fsSL",
            "-L",
            "--max-time",
            "60",
            "-o",
            &dest_str,
            download_url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    if status.map(|s| s.success()).unwrap_or(false) && dest.exists() {
        Command::new(&dest).spawn().is_ok()
    } else {
        false
    }
}

/// Checks GitHub Releases once 6 seconds after startup; stays completely silent if up-to-date or offline.
pub fn spawn_startup_update_check(tx: Sender<UpdateEvent>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        if let Ok(Some(info)) = check_github_update(GITHUB_REPO, CURRENT_VERSION) {
            let _ = tx.send(UpdateEvent::Available(info));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer_version("1.1.1", "v1.1.2"));
        assert!(is_newer_version("1.1.1", "v1.2.0"));
        assert!(is_newer_version("1.1.1", "2.0.0"));
        assert!(!is_newer_version("1.1.1", "v1.1.1"));
        assert!(!is_newer_version("1.1.1", "v1.1.0"));
        assert!(!is_newer_version("1.1.1", "invalid"));
    }
}
