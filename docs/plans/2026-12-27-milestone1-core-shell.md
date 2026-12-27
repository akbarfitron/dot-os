# Nothing Desktop OS — Milestone 1 (Core Shell, Gaming WhatsApp HUD & Atlas-Style Optimizer) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Membangun Milestone 1 **Nothing Desktop OS** (`F:\NOTHING-OS`, binari native Rust `nothing-os.exe`) mencakup GPU renderer 60–144Hz, Split 3-Pill Menu Bar, Dark Transparent Glass Dock dengan 18 SVG *Nothing-LawnIcons* asli, Control Center Bento asimetris, Split Notifikasi + **Overlay WhatsApp Kiri Atas saat main game (`Alt+R` balas tanpa Alt-Tab)**, Spotlight (`Alt+Space`/`Win`), Lockscreen Overlay (`Ctrl+Alt+L`), dan **Atlas-Style Reversible Optimizer**.

**Architecture:** Aplikasi native single-binary Rust menggunakan Win32 + Direct3D 11 + Direct2D (`ID2D1DeviceContext5` untuk render SVG langsung di GPU) + DirectWrite + DirectComposition. Hook keyboard berjalan di thread terpisah `THREAD_PRIORITY_TIME_CRITICAL` agar 0ms input lag saat bermain game; tidak ada Electron/WebView2/DLL injection sehingga aman anti-cheat dan RAM idle `< 25 MB`.

**Tech Stack:** Rust (`stable-x86_64-pc-windows-gnu`, `cargo --offline`), `windows = "0.58"`, `serde = "1.0"`, `serde_json = "1.0"`.

**Spec:** `F:\NOTHING-OS\docs\specs\2026-12-27-nothing-desktop-os-design.md`

## Global Constraints

- Workspace baru & terpisah total di `F:\NOTHING-OS` (jangan menyentuh `F:\DOCK`).
- Toolchain GNU lokal (`$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu`) dengan `cargo test --offline` dan `cargo build --release --offline`; hanya gunakan crate yang sudah ada di cache (`windows 0.58`, `serde 1.0`, `serde_json 1.0`).
- Target performa: `< 25 MB RAM` idle, `< 0.2% CPU` idle, 0 DLL injection / anti-cheat safe, auto-pause animasi latar saat game fullscreen aktif.
- Tipografi 4-lapis: `NDOT 47 (inspired by NOTHING)`, `Newsreader`, `Geist`, `Geist Mono`; warna True Black `#000000`, Binary Flip `#1A1A1E ↔ #FFFFFF`, Nothing Red `#D71921`, WhatsApp Gaming HUD `#25D366`, Dock Dark Glass `#09090DC2`.
- 100% ikon menggunakan 18 SVG asli *Nothing-LawnIcons* dari `C:\Users\akbar\Documents\ArtCraft\Agents\FigCraft\nothing-icons\` (disalin ke `F:\NOTHING-OS\assets\icons\`); dilarang membuat SVG buatan sendiri.
- Semua tweak Optimizer Windows wajib menyimpan backup ke `%APPDATA%\NothingDesktopOS\optimizer-backup.json` sebelum modifikasi dan menyediakan restore 1-klik + hotkey darurat `Ctrl+Alt+Shift+R` untuk mengembalikan `explorer.exe`.

## Review Focus

- **Crash / panic saat `explorer.exe` disembunyikan atau diganti:** Panic hook dan `Ctrl+Alt+Shift+R` wajib tetap mengembalikan taskbar/`explorer.exe` dan *work area* monitor tanpa membuat desktop pengguna terkunci.
- **Konflik fokus saat membalas WhatsApp di game fullscreen (`Alt+R`):** Saat mode diam, overlay kiri atas wajib `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` (100% click-through); saat `Alt+R`, fokus hanya berpindah sementara ke kotak ketik dan langsung dikembalikan ke `HWND` game sebelumnya tepat setelah `Enter` atau `Esc`.
- **Input kalkulator Spotlight aneh / pembagian nol / overflow:** Evaluator ekspresi di Spotlight wajib mengembalikan `None` (bukan panic) untuk ekspresi tidak valid, pembagian `0`, kurung tidak seimbang, atau angka `NaN`/`Infinity`.
- **Config / backup JSON korup atau terpotong saat mati lampu:** Pembacaan config wajib fallback aman ke `AppConfig::default()` tanpa crash; penulisan wajib atomik (tulis ke `.tmp` lalu rename).
- **Optimasi Windows tanpa hak Administrator:** Jika pengguna menjalankan tweak HKLM/service tanpa elevation, optimizer wajib melaporkan error jelas per item tanpa merusak sebagian state atau menimpa backup asli.

---

## File Structure

- `F:\NOTHING-OS\Cargo.toml` — Manifest crate `nothing-os` (`windows 0.58`, `serde`, `serde_json`)
- `F:\NOTHING-OS\assets\icons\*.svg` — 18 vektor SVG asli *Nothing-LawnIcons*
- `F:\NOTHING-OS\src\lib.rs` — Ekspor modul inti untuk unit test
- `F:\NOTHING-OS\src\config.rs` — `AppConfig`, penyimpanan atomik JSON, warna & konstanta desain
- `F:\NOTHING-OS\src\motion.rs` — `Spring1D` (interruptible), `DockWave` magnification, `DotMatrixRipple`
- `F:\NOTHING-OS\src\optimizer.rs` — `OptimizerBackup`, daftar tweak Atlas-Style reversible, `ShellGuard` (`explorer.exe` hide/restore)
- `F:\NOTHING-OS\src\gpu.rs` — Konteks D3D11 + Direct2D (`ID2D1DeviceContext5`) + DirectWrite + DirectComposition + loader SVG GPU + deteksi game fullscreen
- `F:\NOTHING-OS\src\shell\mod.rs` — Koordinator permukaan shell
- `F:\NOTHING-OS\src\shell\menubar.rs` — Split 3-Pill Menu Bar atas
- `F:\NOTHING-OS\src\shell\dock.rs` — Dark Transparent Glass Dock (18 SVG, hover spring, tooltip, context menu, auto-hide)
- `F:\NOTHING-OS\src\shell\control_center.rs` — Control Center Bento asimetris (binary flip, slider putih tebal)
- `F:\NOTHING-OS\src\shell\notifications.rs` — Split Notifikasi tenang + **Gaming WhatsApp Top-Left Overlay (`Alt+R` inline reply)**
- `F:\NOTHING-OS\src\shell\spotlight.rs` — Spotlight `Alt+Space` (kalkulator instan + indeks aplikasi) & App Library `Win`
- `F:\NOTHING-OS\src\shell\lockscreen.rs` — Lockscreen Overlay `Ctrl+Alt+L` (Micrographics / Serif / Dot-Matrix + dot-ripple)
- `F:\NOTHING-OS\src\input.rs` — Thread `WH_KEYBOARD_LL` `THREAD_PRIORITY_TIME_CRITICAL` + dispatcher hotkey
- `F:\NOTHING-OS\src\main.rs` — Single-instance entry point, panic hook restore, event loop 60–144Hz

---

### Task 1: Workspace Scaffold, 18 Nothing SVG Assets & Atomic `AppConfig`

**Files:**
- Create: `F:\NOTHING-OS\Cargo.toml`
- Create: `F:\NOTHING-OS\assets\icons\*.svg` (copy 18 files from `C:\Users\akbar\Documents\ArtCraft\Agents\FigCraft\nothing-icons\`)
- Create: `F:\NOTHING-OS\src\lib.rs`
- Create: `F:\NOTHING-OS\src\config.rs`

**Interfaces:**
- Produces:
  - `pub struct AppConfig` (`dock_opacity: f32`, `dock_blur_px: f32`, `icon_variant: IconVariant`, `font_mode: FontMode`, `lockscreen_clock: LockClockStyle`, `game_mode_whitelist: Vec<String>`, `gaming_reply_hotkey: String`, `shell_replacement_enabled: bool`, `pinned_apps: Vec<PinnedApp>`)
  - `pub fn load_config_from(path: &Path) -> AppConfig`
  - `pub fn save_config_atomic(path: &Path, cfg: &AppConfig) -> std::io::Result<()>`
  - `pub fn default_config_path() -> PathBuf`

- [ ] **Step 1: Initialize `F:\NOTHING-OS` git repo, `Cargo.toml`, and copy 18 Nothing-LawnIcons SVGs**

Create `Cargo.toml` with `windows = { version = "0.58", features = [...] }`, `serde = { version = "1.0", features = ["derive"] }`, `serde_json = "1.0"`, and copy all 18 `.svg` files into `F:\NOTHING-OS\assets\icons\`.

- [ ] **Step 2: Write failing unit tests in `src/config.rs`**

```rust
#[test]
fn config_roundtrip_and_corrupt_fallback() {
    let tmp = std::env::temp_dir().join("nothing_os_cfg_test.json");
    let cfg = AppConfig::default();
    save_config_atomic(&tmp, &cfg).unwrap();
    let loaded = load_config_from(&tmp);
    assert_eq!(loaded.dock_opacity, 0.72);
    assert!(loaded.game_mode_whitelist.contains(&"WhatsApp".to_string()));
    std::fs::write(&tmp, "{corrupt json").unwrap();
    let fallback = load_config_from(&tmp);
    assert_eq!(fallback.dock_opacity, AppConfig::default().dock_opacity);
    let _ = std::fs::remove_file(&tmp);
}
```

- [ ] **Step 3: Run test to verify it fails**

Run: `cargo test --offline config_roundtrip_and_corrupt_fallback`
Expected: FAIL (module/functions not yet implemented)

- [ ] **Step 4: Implement `AppConfig`, `load_config_from`, and `save_config_atomic` in `src/config.rs` and expose via `src/lib.rs`**

Atomic save writes to `<path>.tmp` then renames over `<path>`. Corrupt or missing JSON falls back to `AppConfig::default()`.

- [ ] **Step 5: Run tests and verify pass, then commit**

Run: `cargo test --offline`
Expected: PASS (1+ tests)

---

### Task 2: Interruptible Spring Motion & Dot-Matrix Engine (`src/motion.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\motion.rs`
- Modify: `F:\NOTHING-OS\src\lib.rs`

**Interfaces:**
- Produces:
  - `pub struct Spring1D { pub value: f32, pub velocity: f32, pub target: f32 }`
  - `impl Spring1D { pub fn new(initial: f32) -> Self; pub fn set_target(&mut self, t: f32); pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) -> f32; pub fn is_settled(&self) -> bool; }`
  - `pub fn dock_magnification_scale(dist_slots: f32) -> f32` (returns `1.45` at `0.0`, `~1.22` at `1.0`, `~1.08` at `2.0`, `1.0` at `>= 3.0`)
  - `pub struct DotMatrixRipple { pub progress: f32, pub active: bool }` with `trigger()`, `step(dt: f32)`, `dot_alpha(dx: f32, dy: f32) -> f32`

- [ ] **Step 1: Write failing tests for interruptible reversal, dock magnification curve, and dot-matrix ripple**

```rust
#[test]
fn spring_reverses_mid_flight_smoothly() {
    let mut s = Spring1D::new(0.0);
    s.set_target(1.0);
    for _ in 0..10 { s.step(1.0 / 120.0, 320.0, 28.0); }
    let mid = s.value;
    assert!(mid > 0.1 && mid < 0.95);
    s.set_target(0.0);
    for _ in 0..120 { s.step(1.0 / 120.0, 320.0, 28.0); }
    assert!(s.value.abs() < 0.01 && s.is_settled());
}

#[test]
fn dock_wave_matches_spec_scales() {
    assert!((dock_magnification_scale(0.0) - 1.45).abs() < 0.01);
    assert!((dock_magnification_scale(1.0) - 1.22).abs() < 0.03);
    assert_eq!(dock_magnification_scale(3.5), 1.0);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --offline motion::`
Expected: FAIL

- [ ] **Step 3: Implement `Spring1D`, `dock_magnification_scale`, and `DotMatrixRipple` in `src/motion.rs`**

Clamp `dt` to `<= 0.05` so frame hitches never explode spring integration.

- [ ] **Step 4: Run tests and verify pass, then commit**

Run: `cargo test --offline motion::`
Expected: PASS

---

### Task 3: Atlas-Style Reversible Optimizer & `ShellGuard` (`src/optimizer.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\optimizer.rs`
- Modify: `F:\NOTHING-OS\src\lib.rs`

**Interfaces:**
- Consumes: `crate::config::default_config_path`
- Produces:
  - `pub enum TweakId { DisableWidgetsWebView2, DisableCopilot, DisableTelemetry, DisableBackgroundApps, ShellReplaceExplorer }`
  - `pub struct OptimizerBackup` (serialized atomically to `%APPDATA%\NothingDesktopOS\optimizer-backup.json`)
  - `pub struct TweakResult { pub id: TweakId, pub applied: bool, pub requires_admin: bool, pub message: String }`
  - `pub fn create_backup_if_missing(path: &Path, snapshot: OptimizerBackup) -> std::io::Result<bool>` (never overwrites existing original backup!)
  - `pub fn apply_tweak(id: TweakId, backup_path: &Path) -> TweakResult`
  - `pub fn restore_all_defaults(backup_path: &Path) -> Vec<TweakResult>`
  - `pub struct ShellGuard` (safe taskbar hide/show, `restore_explorer_emergency()`, Drop + panic hook integration)

- [ ] **Step 1: Write failing unit tests for backup immutability & non-admin graceful error handling**

```rust
#[test]
fn backup_snapshot_never_overwrites_original() {
    let tmp = std::env::temp_dir().join("nothing_opt_backup_test.json");
    let _ = std::fs::remove_file(&tmp);
    let orig = OptimizerBackup::sample_defaults();
    assert!(create_backup_if_missing(&tmp, orig.clone()).unwrap());
    let modified = OptimizerBackup { widgets_enabled: Some(0), ..orig.clone() };
    assert!(!create_backup_if_missing(&tmp, modified).unwrap());
    let loaded = load_backup(&tmp).unwrap();
    assert_eq!(loaded.widgets_enabled, orig.widgets_enabled);
    let _ = std::fs::remove_file(&tmp);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --offline optimizer::`
Expected: FAIL

- [ ] **Step 3: Implement `OptimizerBackup`, safe HKCU/HKLM tweak runners, and `ShellGuard` in `src/optimizer.rs`**

HKCU tweaks (Widgets/TaskbarDa, Copilot, BackgroundAccessApplications) apply without admin; HKLM/service tweaks return `requires_admin: true` cleanly when not elevated instead of failing half-way. `ShellGuard::restore_explorer_emergency()` restores `Shell_TrayWnd` visibility and launches `explorer.exe` if absent.

- [ ] **Step 4: Run tests and verify pass, then commit**

Run: `cargo test --offline optimizer::`
Expected: PASS

---

### Task 4: Native GPU Renderer (D3D11 + Direct2D SVG + DirectWrite + DirectComposition) (`src/gpu.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\gpu.rs`
- Modify: `F:\NOTHING-OS\src\lib.rs`

**Interfaces:**
- Produces:
  - `pub struct GpuContext` (D3D11 device with FL 11.1→10.0 + WARP fallback, `ID2D1DeviceContext5`, `IDCompositionDevice`, DirectWrite factory)
  - `pub struct OverlaySurface` (borderless `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` + swapchain bound to DirectComposition visual; `set_click_through(bool)`)
  - `pub struct SvgIconCache` (`load_dir(&Path)` + `draw_icon(dc, name, rect, tint_color)` using `ID2D1DeviceContext5::CreateSvgDocument` for all 18 *Nothing-LawnIcons* SVGs)
  - `pub fn is_fullscreen_game_active() -> bool` (foreground window bounds vs monitor bounds + excludes desktop/shell windows)
  - `pub struct FontPalette` (`ndot`, `serif`, `sans`, `mono` DirectWrite text formats)

- [ ] **Step 1: Write unit test for SVG icon asset discovery (`assets/icons/` has all 18 Nothing SVGs)**

```rust
#[test]
fn all_18_nothing_svg_icons_exist_and_parse_root() {
    let dir = std::path::Path::new("assets/icons");
    let required = ["files.svg","browser.svg","terminal.svg","calculator.svg","calendar.svg","notes.svg","clock.svg","weather.svg","gallery.svg","recorder.svg","music.svg","monitor.svg","settings.svg","whatsapp.svg","discord.svg","steam.svg","figma.svg","lock.svg"];
    for f in required {
        let content = std::fs::read_to_string(dir.join(f)).expect(f);
        assert!(content.contains("<svg"));
    }
}
```

- [ ] **Step 2: Run test to verify SVG assets pass and `gpu.rs` fails to compile before implementation**

Run: `cargo test --offline gpu::`
Expected: FAIL

- [ ] **Step 3: Implement `GpuContext`, `OverlaySurface`, `SvgIconCache`, `FontPalette`, and `is_fullscreen_game_active()` in `src/gpu.rs`**

Ensure `WDA_EXCLUDEFROMCAPTURE` is NOT set so screenshots/OBS/Discord capture work normally.

- [ ] **Step 4: Run `cargo test --offline` to verify compilation & tests pass, then commit**

Run: `cargo test --offline`
Expected: PASS

---

### Task 5: Split 3-Pill Menu Bar & Dark Transparent Glass Dock (`src/shell/menubar.rs`, `src/shell/dock.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\shell\mod.rs`
- Create: `F:\NOTHING-OS\src\shell\menubar.rs`
- Create: `F:\NOTHING-OS\src\shell\dock.rs`
- Modify: `F:\NOTHING-OS\src\lib.rs`

**Interfaces:**
- Consumes: `crate::gpu::*`, `crate::motion::{Spring1D, dock_magnification_scale}`, `crate::config::AppConfig`
- Produces:
  - `pub struct SplitMenuBar` (`update(dt, state)`, `render(dc, fonts, svgs)`, `hit_test(x, y) -> MenuBarAction`)
  - `pub struct DarkGlassDock` (`update(dt, cursor, fullscreen)`, `render(dc, fonts, svgs)`, `hit_test(x, y) -> DockAction`)

- [ ] **Step 1: Write failing unit tests for Dock hit-testing, auto-hide in fullscreen, and Menu Bar 3-pill geometry**

```rust
#[test]
fn dock_auto_hides_to_3px_in_fullscreen_game() {
    let mut dock = DarkGlassDock::new_headless(1920, 1080);
    for _ in 0..120 { dock.step_animation(1.0 / 120.0, None, true); }
    assert!(dock.visible_height() <= 4.0);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --offline shell::dock::`
Expected: FAIL

- [ ] **Step 3: Implement `SplitMenuBar` (3 floating pills: Brand/Menu, Live Media/REC, Calm Notif + Status + Control Center) and `DarkGlassDock` (`#09090DC2` glass pill, 18 Nothing SVGs, 144Hz spring wave, tooltip, `#D71921` active dot, launch & right-click context menu)**

- [ ] **Step 4: Run tests and verify pass, then commit**

Run: `cargo test --offline shell::`
Expected: PASS

---

### Task 6: Asymmetric Nothing Control Center, Split Notifications & Gaming WhatsApp Top-Left Overlay (`src/shell/control_center.rs`, `src/shell/notifications.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\shell\control_center.rs`
- Create: `F:\NOTHING-OS\src\shell\notifications.rs`
- Modify: `F:\NOTHING-OS\src\shell\mod.rs`

**Interfaces:**
- Consumes: `crate::gpu::*`, `crate::motion::Spring1D`, `crate::optimizer::*`, `crate::config::AppConfig`
- Produces:
  - `pub struct ControlCenter` (2 stacked `2×1` pills + `2×2` Bluetooth square + 4 `1×1` circular binary flip toggles + thick white Brightness/Volume/Dock Opacity sliders + Atlas Optimizer quick toggle)
  - `pub struct NotificationEngine` (`push_toast(Toast)`, `is_allowed_in_game(app_name, whitelist) -> bool`, `open_gaming_reply(prev_hwnd)`, `submit_gaming_reply() -> Option<ReplyDispatch>`, `cancel_gaming_reply()`)
  - `pub struct GamingWhatsAppOverlay` (top-left click-through HUD over fullscreen games; switches to interactive input ONLY when `Alt+R` pressed, then restores `SetForegroundWindow(prev_hwnd)` immediately on `Enter`/`Esc`)

- [ ] **Step 1: Write failing unit tests for Gaming Whitelist & Focus-Safe Click-Through State Machine**

```rust
#[test]
fn gaming_overlay_whitelists_whatsapp_and_stays_click_through_until_alt_r() {
    let mut eng = NotificationEngine::new(vec!["WhatsApp".into(), "Discord".into()]);
    assert!(eng.is_allowed_in_game("WhatsApp"));
    assert!(!eng.is_allowed_in_game("Outlook"));
    eng.push_toast(Toast::whatsapp("Raka", "Gas ranked?"), true);
    assert!(eng.is_click_through());
    eng.open_gaming_reply(0x1234);
    assert!(!eng.is_click_through());
    eng.type_char('O'); eng.type_char('k');
    let sent = eng.submit_gaming_reply().unwrap();
    assert_eq!(sent.reply_text, "Ok");
    assert_eq!(sent.restore_hwnd, 0x1234);
    assert!(eng.is_click_through());
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --offline notifications::`
Expected: FAIL

- [ ] **Step 3: Implement `ControlCenter`, `NotificationEngine`, and `GamingWhatsAppOverlay` (including Windows toast listener / UIA WhatsApp inline reply dispatch)**

- [ ] **Step 4: Run tests and verify pass, then commit**

Run: `cargo test --offline shell::`
Expected: PASS

---

### Task 7: Spotlight (`Alt+Space`), App Library (`Win`) & Lockscreen Overlay (`Ctrl+Alt+L`) (`src/shell/spotlight.rs`, `src/shell/lockscreen.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\shell\spotlight.rs`
- Create: `F:\NOTHING-OS\src\shell\lockscreen.rs`
- Modify: `F:\NOTHING-OS\src\shell\mod.rs`

**Interfaces:**
- Consumes: `crate::gpu::*`, `crate::motion::DotMatrixRipple`
- Produces:
  - `pub fn eval_math_expr(input: &str) -> Option<f64>` (supports `+ - * / ( )`, decimals, whitespace; returns `None` on div-by-zero, unbalanced parens, NaN/Inf)
  - `pub struct SpotlightOverlay` (`open_search()`, `open_with_library()`, `query(&str) -> SpotlightResults`, `render(...)`)
  - `pub struct LockscreenOverlay` (`lock()`, `unlock_with_ripple()`, `cycle_clock_style()`, `render(...)`)

- [ ] **Step 1: Write failing unit tests for inline Spotlight math evaluator edge cases**

```rust
#[test]
fn spotlight_math_handles_valid_and_invalid_inputs() {
    assert_eq!(eval_math_expr("1920 * 1.25"), Some(2400.0));
    assert_eq!(eval_math_expr("(10 + 5) * 2"), Some(30.0));
    assert_eq!(eval_math_expr("10 / 0"), None);
    assert_eq!(eval_math_expr("(10 + 5"), None);
    assert_eq!(eval_math_expr("hello"), None);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --offline spotlight::`
Expected: FAIL

- [ ] **Step 3: Implement `eval_math_expr`, Start Menu `.lnk` indexer, `SpotlightOverlay`, and `LockscreenOverlay` (Micrographics + Newsreader Serif + NDOT 47 + Dot-Ripple unlock)**

- [ ] **Step 4: Run tests and verify pass, then commit**

Run: `cargo test --offline shell::`
Expected: PASS

---

### Task 8: Dedicated `WH_KEYBOARD_LL` Input Thread, Main Loop & Release Verification (`src/input.rs`, `src/main.rs`)

**Files:**
- Create: `F:\NOTHING-OS\src\input.rs`
- Create: `F:\NOTHING-OS\src\main.rs`

**Interfaces:**
- Consumes: All modules from Tasks 1–7
- Produces: Executable `F:\NOTHING-OS\target\release\nothing-os.exe`
  - Hotkeys: `Alt+Space` (Spotlight), `Win` (App Library), `Alt+R` (Gaming WhatsApp inline reply), `Ctrl+Alt+L` (Lockscreen), `Ctrl+Alt+C` (Control Center), `Ctrl+Alt+Shift+R` (Emergency `explorer.exe` restore), `Ctrl+Alt+Q` (Quit cleanly)

- [ ] **Step 1: Implement `src/input.rs` (`WH_KEYBOARD_LL` on dedicated `THREAD_PRIORITY_TIME_CRITICAL` thread sending lock-free events via `std::sync::mpsc`)**

- [ ] **Step 2: Implement `src/main.rs` (single-instance Windows Mutex, dynamic Win10/11 DPI loader, panic hook calling `ShellGuard::restore_explorer_emergency()`, adaptive 60–144Hz render loop that sleeps cleanly when idle/fullscreen game)**

- [ ] **Step 3: Run full unit test suite & release build**

Run: `cargo test --offline` and `cargo build --release --offline`
Expected: All unit tests PASS, `target\release\nothing-os.exe` builds cleanly with zero warnings.

- [ ] **Step 4: Verify idle RAM & clean startup/exit, then commit**

Run a quick smoke check launching `nothing-os.exe`, measuring Working Set RAM (`< 25 MB` target), and exiting cleanly via `Ctrl+Alt+Q` or process stop, then commit.
