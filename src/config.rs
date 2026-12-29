use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Pure true black background color (`#000000`).
pub const COLOR_TRUE_BLACK: u32 = 0x000000;
/// Elevated dark surface color (`#141418`).
pub const COLOR_SURFACE: u32 = 0x141418;
/// Signature Nothing red accent (`#D71921`).
pub const COLOR_NOTHING_RED: u32 = 0xD71921;
/// WhatsApp brand green (`#25D366`).
pub const COLOR_WHATSAPP_GREEN: u32 = 0x25D366;
/// Translucent dock glass tint in RGBA (`rgba(9, 9, 13, 194)`).
pub const COLOR_DOCK_GLASS_RGBA: (u8, u8, u8, u8) = (9, 9, 13, 194);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum IconVariant {
    #[default]
    DarkMono,
    LightInvert,
    DarkGlass,
    ActiveRed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FontMode {
    #[default]
    EditorialSerif,
    GeometricSans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LockClockStyle {
    #[default]
    EditorialSerif,
    DotMatrix,
    Micrographics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    Id,
    En,
}

impl Language {
    pub const fn code(self) -> &'static str {
        match self {
            Language::Id => "ID",
            Language::En => "EN",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Language::Id => "Bahasa Indonesia",
            Language::En => "English",
        }
    }
}

/// Picks the localized UI string for the active language.
pub const fn tr<'a>(lang: Language, id: &'a str, en: &'a str) -> &'a str {
    match lang {
        Language::Id => id,
        Language::En => en,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedApp {
    pub id: String,
    pub label: String,
    pub icon_svg: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub dock_opacity: f32,
    pub dock_blur_px: f32,
    pub ui_scale: f32,
    pub icon_variant: IconVariant,
    pub font_mode: FontMode,
    pub lockscreen_clock: LockClockStyle,
    pub language: Language,
    pub game_mode_whitelist: Vec<String>,
    pub gaming_reply_hotkey: String,
    pub shell_replacement_enabled: bool,
    pub pinned_apps: Vec<PinnedApp>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            dock_opacity: 0.72,
            dock_blur_px: 28.0,
            ui_scale: 1.0,
            icon_variant: IconVariant::DarkMono,
            font_mode: FontMode::EditorialSerif,
            lockscreen_clock: LockClockStyle::EditorialSerif,
            language: Language::Id,
            game_mode_whitelist: vec!["WhatsApp".to_string(), "Discord".to_string()],
            gaming_reply_hotkey: "Alt+R".to_string(),
            shell_replacement_enabled: false,
            pinned_apps: default_pinned_apps(),
        }
    }
}

fn default_pinned_apps() -> Vec<PinnedApp> {
    [
        ("files", "Files", "files.svg", "explorer.exe"),
        ("browser", "Browser", "browser.svg", "msedge.exe"),
        ("terminal", "Terminal", "terminal.svg", "wt.exe"),
        ("notes", "Notes", "notes.svg", "notepad.exe"),
        ("music", "Music", "music.svg", "mswindowsmusic:"),
        ("gallery", "Gallery", "gallery.svg", "ms-photos:"),
        ("calendar", "Calendar", "calendar.svg", "outlookcal:"),
        ("whatsapp", "WhatsApp", "whatsapp.svg", "whatsapp:"),
        ("discord", "Discord", "discord.svg", "discord:"),
        ("settings", "Settings", "settings.svg", "ms-settings:"),
    ]
    .into_iter()
    .map(|(id, label, icon_svg, target)| PinnedApp {
        id: id.to_string(),
        label: label.to_string(),
        icon_svg: icon_svg.to_string(),
        target: target.to_string(),
    })
    .collect()
}

/// Returns `%APPDATA%\NothingDesktopOS\config.json`.
pub fn default_config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("NothingDesktopOS").join("config.json")
}

/// Loads `AppConfig` from `path`, falling back to `AppConfig::default()` if missing or corrupt.
pub fn load_config_from(path: &Path) -> AppConfig {
    let Ok(raw) = fs::read_to_string(path) else {
        return AppConfig::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Atomically writes `cfg` as pretty JSON to `path` via a sibling `.tmp` file.
pub fn save_config_atomic(path: &Path, cfg: &AppConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "config.json".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    let json = serde_json::to_vec_pretty(cfg)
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
            "nothing_os_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn config_roundtrip_and_corrupt_fallback() {
        let dir = temp_test_dir("cfg_roundtrip");
        let cfg_path = dir.join("nested").join("config.json");

        // Missing file falls back to default without panicking.
        let missing = load_config_from(&cfg_path);
        assert_eq!(missing, AppConfig::default());
        assert_eq!(missing.pinned_apps.len(), 10);

        // Save customized config atomically and verify roundtrip.
        let custom = AppConfig {
            dock_opacity: 0.85,
            dock_blur_px: 32.0,
            icon_variant: IconVariant::ActiveRed,
            font_mode: FontMode::GeometricSans,
            lockscreen_clock: LockClockStyle::DotMatrix,
            language: Language::En,
            game_mode_whitelist: vec!["WhatsApp".into(), "Discord".into(), "Telegram".into()],
            gaming_reply_hotkey: "Ctrl+Shift+R".into(),
            shell_replacement_enabled: true,
            ..AppConfig::default()
        };

        save_config_atomic(&cfg_path, &custom).expect("save_config_atomic should succeed");
        let loaded = load_config_from(&cfg_path);
        assert_eq!(loaded, custom);
        assert!(
            !cfg_path.with_file_name("config.json.tmp").exists(),
            "temporary file should be renamed away"
        );

        // Overwrite with corrupt JSON and confirm graceful default fallback.
        fs::write(&cfg_path, "{ not valid json !!!").expect("write corrupt json");
        let fallback = load_config_from(&cfg_path);
        assert_eq!(fallback, AppConfig::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_18_nothing_svg_icons_copied() {
        let expected = [
            "browser.svg",
            "calculator.svg",
            "calendar.svg",
            "clock.svg",
            "discord.svg",
            "figma.svg",
            "files.svg",
            "gallery.svg",
            "lock.svg",
            "monitor.svg",
            "music.svg",
            "notes.svg",
            "recorder.svg",
            "settings.svg",
            "steam.svg",
            "terminal.svg",
            "weather.svg",
            "whatsapp.svg",
        ];

        let icons_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("icons");

        let svg_count = fs::read_dir(&icons_dir)
            .expect("assets/icons directory must exist")
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("svg"))
            .count();
        assert!(svg_count >= 48, "expected at least 48 downloaded svg icons, found {svg_count}");

        for name in expected {
            let p = icons_dir.join(name);
            assert!(p.is_file(), "missing svg icon: {}", p.display());
            let body = fs::read_to_string(&p).expect("svg should be valid UTF-8");
            assert!(body.contains("<svg"), "invalid svg content in {}", name);
        }

        for app in &AppConfig::default().pinned_apps {
            assert!(
                icons_dir.join(&app.icon_svg).is_file(),
                "default pinned app '{}' references missing svg '{}'",
                app.id,
                app.icon_svg
            );
        }
    }
}
