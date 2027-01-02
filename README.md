<p align="center">
  <img src="docs/screenshots/hero-banner.png" alt="DOTS.OS Banner" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/akbarfitron/dot-os/releases/latest">
    <img src="https://img.shields.io/github/v/release/akbarfitron/dot-os?color=D51820&label=Release&style=flat-square" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/Windows-10%20%26%2011%20(64--bit)-0A0A0C?style=flat-square" alt="Windows 10 & 11" />
  <img src="https://img.shields.io/badge/Built%20with-Rust%20%2B%20Direct2D-18181B?style=flat-square" alt="Rust + Direct2D" />
  <img src="https://img.shields.io/badge/RAM%20Idle-%3C25%20MB-18181B?style=flat-square" alt="RAM Idle" />
  <img src="https://img.shields.io/badge/Language-EN%20%7C%20ID-18181B?style=flat-square" alt="EN | ID" />
</p>

<p align="center">
  A minimalist <strong>Nothing OS-inspired</strong> desktop shell for <strong>Windows 10 & 11 (64-bit)</strong> — built natively with Rust, Direct3D 11, Direct2D, and DirectComposition. Zero Electron, zero hidden browser, anti-cheat safe.
</p>

<p align="center">
  <a href="https://github.com/akbarfitron/dot-os/releases/latest"><strong>⬇ Download Latest Installer (v1.2.10)</strong></a>
  &nbsp;·&nbsp;
  <a href="RELEASE_NOTES.md">Release Notes</a>
  &nbsp;·&nbsp;
  <a href="https://github.com/akbarfitron/dot-os/issues">Report a Bug</a>
</p>

---

## Preview

<p align="center">
  <img src="docs/screenshots/overview.png" alt="DOTS.OS Overview — Desktop & Lockscreen" width="100%" />
</p>

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/desktop.png" alt="Desktop Shell" width="100%" />
      <p align="center"><sub><strong>Desktop Shell</strong> — 3-Pill Menu Bar, Dynamic Notch, Widgets & Dock</sub></p>
    </td>
    <td width="50%">
      <img src="docs/screenshots/lockscreen.png" alt="Lockscreen" width="100%" />
      <p align="center"><sub><strong>Lockscreen</strong> — Editorial Serif, Dot-Matrix & Micrographics</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/spotlight.png" alt="Spotlight" width="100%" />
      <p align="center"><sub><strong>Spotlight (Alt+Space)</strong> — Instant app search & inline calculator</sub></p>
    </td>
    <td width="50%">
      <img src="docs/screenshots/control-center.png" alt="Control Center" width="100%" />
      <p align="center"><sub><strong>Control Center</strong> — Binary flip toggles & quick sliders</sub></p>
    </td>
  </tr>
</table>

---

## Resizable Desktop Widgets (25 Interactive Widgets)

<p align="center">
  <img src="docs/screenshots/widgets.png" alt="DOTS.OS 25 Resizable Desktop Widgets" width="100%" />
</p>

Every single widget in **DOTS.OS** is **adaptively resizable** and sits natively on the Windows DWM desktop layer (above wallpaper, behind application windows, `Win+D` safe at 60–240 Hz):

- **1-click preset cycle:** Click the top-right expand icon on any widget to toggle **`1×1` → `2×1` → `2×2`**.
- **Free corner drag:** Drag the bottom-right corner handle freely between **`136px – 440px`**.
- **Snap & persist:** Snaps cleanly to a **`16px` grid** and saves layout automatically to `widgets.json`.
- **5 categories:** **All (25)** · **System** (CPU, GPU, Storage, Network, Battery) · **Time** (Analog, World Clock, Pomodoro, Stopwatch, Mini Calendar) · **Work** (To-Do Checklist, Countdown, Clipboard Vault, Mini Calculator, Daily Quote) · **Control** (Volume Dial, Quick Launch, Gaming Ping, Photo Frame, Quick Actions).

---

## Memory Footprint (`<25 MB RAM`)

<p align="center">
  <img src="docs/screenshots/ram-usage.png" alt="DOTS.OS Memory Footprint Comparison" width="100%" />
</p>

Unlike Electron or WebView2 desktop shells that spin up a hidden Chromium browser in the background, **DOTS.OS** is compiled natively in Rust on top of **Direct3D 11, Direct2D, and DirectComposition**:

- **`<25 MB` idle RAM target** — live process telemetry available in **Settings → Profile & RAM**.
- **Zero DLL injection** — safe for anti-cheat games, with a dedicated low-latency keyboard hook thread.
- **`1.52 MB` standalone installer** — includes all 183 SVG icons and 4 bundled Nothing OS fonts offline, with instant `ONLOGON` startup (`0ms` delay).

---

## Key Features

| Feature | Description |
| :--- | :--- |
| **Ultra-Lightweight (`<25 MB RAM`)** | Native Rust + Direct3D 11 + Direct2D + DirectComposition. No Electron, no WebView2 overhead. |
| **25 Interactive Desktop Widgets** | Adaptive resizing (`1×1` → `2×1` → `2×2` or free corner drag), `16px` snap grid, rendered on the native DWM desktop layer (`Win+D` & smooth multi-window layering). |
| **Dynamic Notch** | Live media control (GSMTC) with animated equalizer, **Top-Center 20-dot LED volume capsule**, **WASAPI per-app volume mixer**, scrollable multi-output switcher, Timer, Screen Capture (`ms-screensketch:`), and compact power buttons. |
| **Dark Glass Dock & Menu Bar** | Windows 11-style multi-window hover preview strip (per-window close & `+ New` / middle-click / Shift+click), **182 solid-fill SVG icons** with 4 style variants, and 4 bundled Nothing OS fonts (`NDOT 47`, `Geist`, `Geist Mono`, `Newsreader`). |
| **Global UI Scale (`75%–150%`)** | Scale the entire interface cleanly with quick `100%` (1080p), `125%` (2K), and `150%` (4K) presets via Direct2D transform. |
| **Mac-Style App Switcher & Snap** | Smooth 144fps horizontal **`AppSlideHud`** (`Ctrl+Alt+←/→`) to glide between apps like macOS Spaces, plus window snapping (`Ctrl+Alt+Shift+←/→`, `↑`, `↓`). |
| **Windows Debloat (Full / Customize)** | Reversible 1-click **Full Debloat** or custom checklist in Settings to disable optional Windows bloatware/services with automatic backup & **Restore Defaults**. |
| **Gaming-Safe Overlay & Anti-Cheat Fallback** | Atomic topmost Z-order re-insertion, `120ms` volume poll, and read-only `GetAsyncKeyState` fallback so Notch, `Win`, `Alt+Tab` & notifications work over borderless fullscreen games (zero DLL injection). |
| **Built-in `EN \| ID` Language Switcher** | **English by default.** Switch between English and Indonesian right from the Settings header — covers Settings, Notes, Dock, Notch, Notifications, Start Menu, Spotlight, Calendar, Hidden Apps & Background Tray with no restart. |
| **Automatic GitHub Update Checks** | Checks GitHub Releases quietly in the background on startup and displays a one-click **`UPDATE vX.Y.Z`** button inside Settings → Profile & RAM. |
| **Real-Time Universal Notifications** | Streams live Windows notifications (`wpndatabase.db-wal`) for WhatsApp Web, Antigravity, Discord, NVIDIA, Steam, browsers & more with per-app SVG icons + `bell.svg`, Top-Center layout, **`Alt+R`** quick reply, and fullscreen game awareness. |

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Alt + Space` | Open Spotlight instant search & calculator |
| `Win` | Open Start Menu (type immediately to search) |
| `Ctrl + Alt + ← / →` | Mac-style horizontal app slide switcher (`AppSlideHud`) |
| `Ctrl + Alt + Shift + ← / →` | Snap active window to left / right half |
| `Ctrl + Alt + ↑ / ↓` | Maximize / restore active window |
| `Alt + R` | Quick-reply to WhatsApp notifications in gaming mode |
| `Ctrl + Alt + Q` | Quit `dot-os` safely |

---

## Quick Install

### Terminal (PowerShell — Recommended)

```powershell
irm https://raw.githubusercontent.com/akbarfitron/dot-os/main/install.ps1 | iex
```

Automatically downloads the latest release from GitHub, installs per user (no Administrator privileges required), and launches `DOTS.OS`.

### Manual Installer

1. Go to the [**Releases**](https://github.com/akbarfitron/dot-os/releases/latest) page.
2. Download **`NothingDesktopOS-Setup-v1.2.10.exe`**.
3. Run the installer — bundled fonts and icons install automatically per user.
4. Starting from `v1.1.2`, future updates are detected automatically inside the app.

---

## Build from Source

Requires Rust (`stable-x86_64-pc-windows-gnu` or MSVC) on Windows 10/11:

```powershell
cargo test --offline
cargo build --release --offline
powershell -ExecutionPolicy Bypass -File ".\installer\build_installer.ps1"
```

---

## GitHub Social Preview

A ready-to-use `1280 × 640 px` social preview image is included at [`docs/screenshots/social-preview.png`](docs/screenshots/social-preview.png). Upload it under **Settings → General → Social preview** in this repository.
