//! Dark Transparent Glass Dock with 144Hz interruptible spring magnification and 3px gaming auto-hide.

use std::path::Path;

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::{
    AppConfig, IconVariant, PinnedApp, COLOR_DOCK_GLASS_RGBA, COLOR_NOTHING_RED,
};
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_SANS};
use crate::motion::{dock_magnification_scale, Spring1D};
use crate::shell::alt_tab::{pretty_app_name, SwitcherWindow};
use crate::shell::thumb::WindowThumbnailCache;

const BASE_ICON_DIAM: f32 = 48.0;
const ICON_GAP: f32 = 10.0;
const BASE_SLOT_PITCH: f32 = BASE_ICON_DIAM + ICON_GAP;
const DOCK_PAD_X: f32 = 18.0;
const DOCK_FULL_H: f32 = 76.0;
const DOCK_CORNER_RADIUS: f32 = 28.0;
const DOCK_BOTTOM_MARGIN: f32 = 12.0;
const HANDLE_HIDE_THRESHOLD: f32 = 6.0;
const HANDLE_W: f32 = 140.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    None,
    LaunchApp(String),
    FocusWindow(isize),
    ToggleContextMenu(usize),
}

#[derive(Debug, Clone)]
pub struct DockItemState {
    pub app: PinnedApp,
    pub scale: Spring1D,
    pub running: bool,
    pub running_hwnd: isize,
    pub running_title: String,
    pub is_dynamic: bool,
}

#[derive(Debug, Clone)]
pub struct DarkGlassDock {
    pub screen_w: u32,
    pub screen_h: u32,
    pub items: Vec<DockItemState>,
    pub visibility: Spring1D,
    pub hovered_idx: Option<usize>,
    pub dock_opacity: f32,
    pub icon_variant: IconVariant,
}

impl DarkGlassDock {
    pub fn new_headless(screen_w: u32, screen_h: u32, cfg: &AppConfig) -> Self {
        Self::from_apps(screen_w, screen_h, cfg, cfg.pinned_apps.clone())
    }

    /// Scans the user's real Windows Taskbar pinned `.lnk` folder first, falling back to
    /// `cfg.pinned_apps` only if empty.
    pub fn new_with_taskbar_pins(screen_w: u32, screen_h: u32, cfg: &AppConfig) -> Self {
        let real_pins = load_taskbar_pinned_apps();
        let apps = if real_pins.is_empty() {
            cfg.pinned_apps.clone()
        } else {
            real_pins
        };
        Self::from_apps(screen_w, screen_h, cfg, apps)
    }

    fn from_apps(
        screen_w: u32,
        screen_h: u32,
        cfg: &AppConfig,
        pinned: Vec<PinnedApp>,
    ) -> Self {
        let items = pinned
            .into_iter()
            .map(|app| DockItemState {
                app,
                scale: Spring1D::new(1.0),
                running: false,
                running_hwnd: 0,
                running_title: String::new(),
                is_dynamic: false,
            })
            .collect();

        Self {
            screen_w,
            screen_h,
            items,
            visibility: Spring1D::new(0.0),
            hovered_idx: None,
            dock_opacity: cfg.dock_opacity.clamp(0.15, 1.0),
            icon_variant: cfg.icon_variant,
        }
    }

    pub fn visible_height(&self) -> f32 {
        3.0 + self.visibility.value.clamp(0.0, 1.0) * 73.0
    }

    pub fn dock_rect(&self) -> (f32, f32, f32, f32) {
        let vis = self.visibility.value.clamp(0.0, 1.0);
        let h = DOCK_FULL_H;

        let content_w: f32 = self
            .items
            .iter()
            .map(|item| BASE_ICON_DIAM * item.scale.value.clamp(0.8, 1.6))
            .sum::<f32>()
            + (self.items.len().saturating_sub(1) as f32) * ICON_GAP;
        let full_w = (DOCK_PAD_X * 2.0 + content_w).max(HANDLE_W);

        let x = ((self.screen_w as f32) - full_w) * 0.5;
        let hidden_y = (self.screen_h as f32) + 8.0;
        let shown_y = (self.screen_h as f32) - h - DOCK_BOTTOM_MARGIN;
        let y = hidden_y + (shown_y - hidden_y) * vis;
        (x, y, full_w, h)
    }

    /// Updates each dock item's `running` dot + `running_hwnd` AND dynamically appends
    /// currently open non-pinned apps to the right side of the Dock (just like macOS).
    pub fn sync_open_windows(&mut self, open_windows: &[SwitcherWindow]) -> bool {
        let mut changed = false;
        let mut matched_exes: std::collections::HashSet<String> = std::collections::HashSet::new();

        // 1) Update pinned items
        for item in &mut self.items {
            if item.is_dynamic {
                continue;
            }
            let found = open_windows.iter().find(|w| {
                matches_running_app(
                    &item.app.id,
                    &item.app.label,
                    &item.app.target,
                    &[w.exe_name.to_lowercase()],
                )
            });
            let new_running = found.is_some();
            let new_hwnd = found.map(|w| w.hwnd_raw).unwrap_or(0);
            let new_title = found.map(|w| w.title.clone()).unwrap_or_default();
            if let Some(w) = found {
                matched_exes.insert(w.exe_name.to_lowercase());
            }
            if item.running != new_running || item.running_hwnd != new_hwnd {
                item.running = new_running;
                item.running_hwnd = new_hwnd;
                item.running_title = new_title;
                changed = true;
            }
        }

        // 2) Collect unique open non-pinned apps (up to 6)
        let mut wanted_dyn: Vec<&SwitcherWindow> = Vec::new();
        for w in open_windows {
            let ex = w.exe_name.to_lowercase();
            if matched_exes.contains(&ex) {
                continue;
            }
            matched_exes.insert(ex);
            wanted_dyn.push(w);
            if wanted_dyn.len() >= 6 {
                break;
            }
        }

        let old_dyn_hwnds: Vec<isize> = self
            .items
            .iter()
            .filter(|i| i.is_dynamic)
            .map(|i| i.running_hwnd)
            .collect();
        let new_dyn_hwnds: Vec<isize> = wanted_dyn.iter().map(|w| w.hwnd_raw).collect();

        if old_dyn_hwnds != new_dyn_hwnds {
            self.items.retain(|i| !i.is_dynamic);
            for w in wanted_dyn {
                let label = pretty_app_name(&w.exe_name);
                self.items.push(DockItemState {
                    app: PinnedApp {
                        id: format!("open-{}", w.exe_name.to_lowercase()),
                        label,
                        icon_svg: format!("{}.svg", w.icon_svg),
                        target: w.exe_name.clone(),
                    },
                    scale: Spring1D::new(1.0),
                    running: true,
                    running_hwnd: w.hwnd_raw,
                    running_title: w.title.clone(),
                    is_dynamic: true,
                });
            }
            if let Some(h) = self.hovered_idx {
                if h >= self.items.len() {
                    self.hovered_idx = None;
                }
            }
            changed = true;
        }
        changed
    }

    /// Updates each dock item's `running` dot state from active window executable names.
    /// Returns `true` if any running indicator changed.
    pub fn update_running_apps(&mut self, running_exes: &[String]) -> bool {
        let lowered: Vec<String> = running_exes.iter().map(|s| s.to_lowercase()).collect();
        let mut changed = false;
        for item in &mut self.items {
            let is_running =
                matches_running_app(&item.app.id, &item.app.label, &item.app.target, &lowered);
            if item.running != is_running {
                item.running = is_running;
                changed = true;
            }
        }
        changed
    }

    pub fn step_animation(&mut self, dt: f32, cursor: Option<(f32, f32)>, fullscreen_game: bool) {
        let was_visible = self.visibility.target > 0.5;
        let center_x = self.screen_w as f32 * 0.5;
        let stay_half_w = (self.dock_rect().2 * 0.5 + 36.0).max(360.0);
        let reveal_zone = cursor
            .map(|(cx, cy)| {
                if was_visible {
                    (cx - center_x).abs() <= stay_half_w && cy >= (self.screen_h as f32 - 98.0)
                } else {
                    (cx - center_x).abs() <= 360.0 && cy >= (self.screen_h as f32 - 6.0)
                }
            })
            .unwrap_or(false);
        let vis_target = if !fullscreen_game && reveal_zone {
            1.0
        } else {
            0.0
        };
        self.visibility.set_target(vis_target);
        self.visibility.step(dt, 260.0, 26.0);

        if self.visible_height() <= HANDLE_HIDE_THRESHOLD || self.items.is_empty() {
            self.hovered_idx = None;
            for item in &mut self.items {
                item.scale.set_target(1.0);
                item.scale.step(dt, 260.0, 24.0);
            }
            return;
        }

        let (dx, dy, dw, dh) = self.dock_rect();
        let hovering = cursor
            .map(|(cx, cy)| cx >= dx && cx <= dx + dw && cy >= dy - 24.0 && cy <= dy + dh + 12.0)
            .unwrap_or(false);

        if hovering {
            let (cx, _) = cursor.unwrap();
            // Compute slot distance against unmagnified centers to prevent horizontal jitter.
            let base_w = DOCK_PAD_X * 2.0 + (self.items.len() as f32) * BASE_SLOT_PITCH;
            let base_slot0_cx =
                ((self.screen_w as f32) - base_w) * 0.5 + DOCK_PAD_X + BASE_SLOT_PITCH * 0.5;
            let cursor_slot = (cx - base_slot0_cx) / BASE_SLOT_PITCH;
            let nearest = (cursor_slot.round() as isize)
                .clamp(0, (self.items.len() as isize) - 1) as usize;
            self.hovered_idx = Some(nearest);

            for (i, item) in self.items.iter_mut().enumerate() {
                let dist_slots = (i as f32) - cursor_slot;
                item.scale.set_target(dock_magnification_scale(dist_slots));
                item.scale.step(dt, 280.0, 24.0);
            }
        } else {
            self.hovered_idx = None;
            for item in &mut self.items {
                item.scale.set_target(1.0);
                item.scale.step(dt, 280.0, 24.0);
            }
        }
    }

    /// Computes `(center_x, center_y, diameter)` for every dock icon using current spring scales.
    fn item_layout(&self) -> Vec<(f32, f32, f32)> {
        let (dx, dy, _dw, dh) = self.dock_rect();
        let mut cursor_x = dx + DOCK_PAD_X;
        let mut out = Vec::with_capacity(self.items.len());

        for (i, item) in self.items.iter().enumerate() {
            let scale = item.scale.value.clamp(0.8, 1.6);
            let diam = BASE_ICON_DIAM * scale;
            let cx = cursor_x + diam * 0.5;
            let lift = (scale - 1.0).max(0.0) * 26.0;
            let cy = dy + dh * 0.5 - 3.0 - lift;
            out.push((cx, cy, diam));
            cursor_x += diam + if i + 1 < self.items.len() { ICON_GAP } else { 0.0 };
        }
        out
    }

    pub fn hit_test(&self, x: f32, y: f32) -> DockAction {
        if self.visible_height() <= HANDLE_HIDE_THRESHOLD || self.items.is_empty() {
            return DockAction::None;
        }

        let layout = self.item_layout();
        for (i, (cx, cy, diam)) in layout.into_iter().enumerate() {
            let half = diam * 0.55;
            if x >= cx - half && x <= cx + half && y >= cy - half && y <= cy + half {
                if self.items[i].is_dynamic && self.items[i].running_hwnd != 0 {
                    return DockAction::FocusWindow(self.items[i].running_hwnd);
                }
                return DockAction::LaunchApp(self.items[i].app.target.clone());
            }
        }

        DockAction::None
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        thumbs: &WindowThumbnailCache,
    ) {
        // Completely hidden until mouse hovers bottom edge (true 100% fullscreen for apps).
        let vis = self.visibility.value.clamp(0.0, 1.0);
        if self.visible_height() <= HANDLE_HIDE_THRESHOLD || vis <= 0.02 {
            return;
        }

        let (r, g, b, _) = COLOR_DOCK_GLASS_RGBA;
        let glass_color = rgba_f(r, g, b, self.dock_opacity * vis);
        let rim_color = hex_color(0xFFFFFF, (0x26 as f32 / 255.0) * vis);
        let red_color = hex_color(COLOR_NOTHING_RED, vis);
        let white_color = hex_color(0xFFFFFF, vis);
        let dark_circle_color = hex_color(0x18181C, (0xD8 as f32 / 255.0) * vis);
        let dark_glass_circle = hex_color(0x18181C, (0xA0 as f32 / 255.0) * vis);
        let light_circle_color = hex_color(0xFFFFFF, 0.90 * vis);
        let tooltip_bg_color = hex_color(0x0D0D10, 0.90 * vis);

        unsafe {
            let Ok(glass_brush) = dc.CreateSolidColorBrush(&glass_color, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&rim_color, None) else {
                return;
            };

            let Ok(red_brush) = dc.CreateSolidColorBrush(&red_color, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_color, None) else {
                return;
            };
            let Ok(dark_circle_brush) = dc.CreateSolidColorBrush(&dark_circle_color, None) else {
                return;
            };
            let Ok(dark_glass_brush) = dc.CreateSolidColorBrush(&dark_glass_circle, None) else {
                return;
            };
            let Ok(light_circle_brush) = dc.CreateSolidColorBrush(&light_circle_color, None) else {
                return;
            };
            let Ok(tooltip_brush) = dc.CreateSolidColorBrush(&tooltip_bg_color, None) else {
                return;
            };

            let (dx, dy, dw, dh) = self.dock_rect();
            let dock_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: dx,
                    top: dy,
                    right: dx + dw,
                    bottom: dy + dh,
                },
                radiusX: DOCK_CORNER_RADIUS,
                radiusY: DOCK_CORNER_RADIUS,
            };
            dc.FillRoundedRectangle(&dock_rr, &glass_brush);
            dc.DrawRoundedRectangle(&dock_rr, &rim_brush, 1.0, None);

            let layout = self.item_layout();
            let tooltip_fmt = fonts.format(FONT_SANS, 11.0, false, true).ok();

            for (i, (cx, cy, diam)) in layout.into_iter().enumerate() {
                let item = &self.items[i];
                let is_hovered = self.hovered_idx == Some(i);
                let radius = diam * 0.5;
                let ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: radius,
                    radiusY: radius,
                };

                let tint_hex = if is_hovered {
                    dc.FillEllipse(&ellipse, &white_brush);
                    dc.DrawEllipse(&ellipse, &red_brush, 1.5, None);
                    "#000000"
                } else {
                    match self.icon_variant {
                        IconVariant::DarkMono => {
                            dc.FillEllipse(&ellipse, &dark_circle_brush);
                            "#FFFFFF"
                        }
                        IconVariant::LightInvert => {
                            dc.FillEllipse(&ellipse, &light_circle_brush);
                            "#000000"
                        }
                        IconVariant::DarkGlass => {
                            dc.FillEllipse(&ellipse, &dark_glass_brush);
                            dc.DrawEllipse(&ellipse, &rim_brush, 1.0, None);
                            "#FFFFFF"
                        }
                        IconVariant::ActiveRed => {
                            dc.FillEllipse(&ellipse, &red_brush);
                            "#FFFFFF"
                        }
                    }
                };

                let icon_size = diam * 0.56;
                let icon_stem = item
                    .app
                    .icon_svg
                    .strip_suffix(".svg")
                    .unwrap_or(&item.app.icon_svg);
                let _ = svgs.draw_icon_alpha(
                    dc,
                    icon_stem,
                    cx - icon_size * 0.5,
                    cy - icon_size * 0.5,
                    icon_size,
                    tint_hex,
                    vis,
                );

                // Nothing Red active dot under hovered or running icons.
                if is_hovered || item.running {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: cx,
                                y: dy + dh - 7.0,
                            },
                            radiusX: 2.0,
                            radiusY: 2.0,
                        },
                        &red_brush,
                    );
                }

                // Live Window Preview card (when running) + floating tooltip pill above hovered icon.
                if is_hovered {
                    if item.running && item.running_hwnd != 0 {
                        let pw = 224.0_f32;
                        let ph = 148.0_f32;
                        let px = (cx - pw * 0.5).clamp(8.0, (self.screen_w as f32) - pw - 8.0);
                        let py = cy - radius - ph - 14.0;
                        let pr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: px,
                                top: py,
                                right: px + pw,
                                bottom: py + ph,
                            },
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        dc.FillRoundedRectangle(&pr, &tooltip_brush);
                        dc.DrawRoundedRectangle(&pr, &rim_brush, 1.2, None);

                        let thumb_rect = D2D_RECT_F {
                            left: px + 8.0,
                            top: py + 8.0,
                            right: px + pw - 8.0,
                            bottom: py + ph - 28.0,
                        };
                        if !thumbs.draw_thumbnail(dc, item.running_hwnd, thumb_rect, vis) {
                            let _ = svgs.draw_icon_alpha(
                                dc,
                                icon_stem,
                                px + pw * 0.5 - 18.0,
                                py + 44.0,
                                36.0,
                                "#FFFFFF",
                                vis,
                            );
                        }
                        if let Some(ref fmt) = tooltip_fmt {
                            let lbl = if item.running_title.is_empty() {
                                item.app.label.clone()
                            } else {
                                format!("{} · {}", item.app.label, item.running_title.chars().take(18).collect::<String>())
                            };
                            let wide: Vec<u16> = lbl.encode_utf16().collect();
                            let trect = D2D_RECT_F {
                                left: px + 10.0,
                                top: py + ph - 24.0,
                                right: px + pw - 10.0,
                                bottom: py + ph - 4.0,
                            };
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &wide,
                                fmt,
                                &trect,
                                &white_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    } else if let Some(ref fmt) = tooltip_fmt {
                        let tw = ((item.app.label.len() as f32) * 7.5 + 24.0).clamp(64.0, 180.0);
                        let th = 24.0;
                        let tx = (cx - tw * 0.5).clamp(8.0, (self.screen_w as f32) - tw - 8.0);
                        let ty = cy - radius - th - 10.0;
                        let tt_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: tx,
                                top: ty,
                                right: tx + tw,
                                bottom: ty + th,
                            },
                            radiusX: 12.0,
                            radiusY: 12.0,
                        };
                        dc.FillRoundedRectangle(&tt_rr, &tooltip_brush);
                        dc.DrawRoundedRectangle(&tt_rr, &rim_brush, 1.0, None);

                        let wide: Vec<u16> = item.app.label.encode_utf16().collect();
                        let text_rect = D2D_RECT_F {
                            left: tx,
                            top: ty,
                            right: tx + tw,
                            bottom: ty + th,
                        };
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &wide,
                            fmt,
                            &text_rect,
                            &white_brush,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }
    }
}

/// Maps a Windows `.lnk` display name (lowercased) to an authentic downloaded SVG in `assets/icons/`.
pub fn map_shortcut_name_to_svg(lower: &str) -> &'static str {
    if lower.contains("photoshop") {
        "photoshop.svg"
    } else if lower.contains("premiere") {
        "premiere.svg"
    } else if lower.contains("after effects") || lower.contains("afterfx") {
        "after_effects.svg"
    } else if lower.contains("illustrator") {
        "illustrator.svg"
    } else if lower.contains("lightroom") {
        "lightroom.svg"
    } else if lower.contains("creative cloud") {
        "creative_cloud.svg"
    } else if lower.contains("cinema 4d") || lower.contains("cinema4d") {
        "cinema4d.svg"
    } else if lower.contains("blender") {
        "blender.svg"
    } else if lower.contains("chrome") {
        "chrome.svg"
    } else if lower.contains("firefox") {
        "firefox.svg"
    } else if lower.contains("brave") || lower.contains("edge") || lower.contains("browser") || lower.contains("opera") {
        "browser.svg"
    } else if lower.contains("valorant") {
        "valorant.svg"
    } else if lower.contains("riot") {
        "riot.svg"
    } else if lower.contains("steam") {
        "steam.svg"
    } else if lower.contains("rockstar") {
        "rockstar.svg"
    } else if lower.contains("xbox") {
        "xbox.svg"
    } else if lower.contains("whatsapp") {
        "whatsapp.svg"
    } else if lower.contains("discord") {
        "discord.svg"
    } else if lower.contains("linkedin") {
        "linkedin.svg"
    } else if lower.contains("chatgpt") {
        "chatgpt.svg"
    } else if lower.contains("figma") {
        "figma.svg"
    } else if lower.contains("vlc") {
        "vlc_media.svg"
    } else if lower.contains("spotify") || lower.contains("music") {
        "music.svg"
    } else if lower.contains("photo") || lower.contains("gallery") {
        "gallery.svg"
    } else if lower.contains("calendar") || lower.contains("outlook") {
        "calendar.svg"
    } else if lower.contains("clock") {
        "clock.svg"
    } else if lower.contains("weather") {
        "weather.svg"
    } else if lower.contains("calc") || lower.contains("kalkulator") {
        "calculator.svg"
    } else if lower.contains("notepad") || lower.contains("notes") || lower.contains("catatan") {
        "notes.svg"
    } else if lower.contains("snipping") {
        "snipping_tool.svg"
    } else if lower.contains("recorder") {
        "recorder.svg"
    } else if lower.contains("store") {
        "microsoft_store.svg"
    } else if lower.contains("setting") || lower.contains("setelan") {
        "settings.svg"
    } else if lower.contains("nvidia") {
        "nvidia.svg"
    } else if lower.contains("cloudflare") || lower.contains("warp") {
        "cloudflare.svg"
    } else if lower.contains("tailscale") {
        "tailscale.svg"
    } else if lower.contains("teamviewer") {
        "teamviewer.svg"
    } else if lower.contains("7-zip") || lower.contains("7zip") {
        "archive_7zip.svg"
    } else if lower.contains("winrar") {
        "winrar.svg"
    } else if lower.contains("powershell") {
        "powershell.svg"
    } else if lower.contains("git") {
        "git.svg"
    } else if lower.contains("python") {
        "python.svg"
    } else if lower.contains("node") {
        "nodejs.svg"
    } else if lower.contains("wsl") || lower.contains("ubuntu") {
        "wsl.svg"
    } else if lower.contains("terminal") || lower.contains("cmd") {
        "terminal.svg"
    } else if lower.contains("explorer") || lower.contains("files") {
        "files.svg"
    } else {
        "monitor.svg"
    }
}

/// Scans `dir` for Windows Taskbar pinned `.lnk` shortcuts and converts them to `PinnedApp` entries.
/// Keeps Explorer / Calculator / Notepad mapped to native Nothing OS apps.
pub fn load_taskbar_pinned_apps_from(dir: &Path) -> Vec<PinnedApp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("lnk"))
                    .unwrap_or(false)
        })
        .collect();

    paths.sort_by_key(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
    });

    let mut out = Vec::new();
    let mut seen_targets: std::collections::HashSet<String> = std::collections::HashSet::new();
    for path in paths.into_iter().take(14) {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let label = stem.trim().to_string();
        if label.is_empty() {
            continue;
        }
        let lower = label.to_lowercase();
        let target = if lower.contains("file explorer") || lower == "explorer" || lower.contains("windows explorer") {
            "explorer.exe".to_string()
        } else if lower == "calculator" || lower == "kalkulator" {
            "calc.exe".to_string()
        } else if lower == "notepad" || lower == "notes" || lower == "catatan" {
            "notepad.exe".to_string()
        } else {
            path.to_string_lossy().into_owned()
        };
        let dedup_key = if target == "explorer.exe" || target == "calc.exe" || target == "notepad.exe" {
            target.clone()
        } else {
            lower.clone()
        };
        if !seen_targets.insert(dedup_key) {
            continue;
        }
        let id: String = lower
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let icon_svg = map_shortcut_name_to_svg(&lower).to_string();
        out.push(PinnedApp {
            id,
            label,
            icon_svg,
            target,
        });
    }
    out
}

/// Scans `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\*.lnk`.
pub fn load_taskbar_pinned_apps() -> Vec<PinnedApp> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let dir = Path::new(&appdata)
        .join("Microsoft")
        .join("Internet Explorer")
        .join("Quick Launch")
        .join("User Pinned")
        .join("TaskBar");
    load_taskbar_pinned_apps_from(&dir)
}

fn matches_running_app(
    id: &str,
    label: &str,
    target: &str,
    running_exes_lower: &[String],
) -> bool {
    let id_l = id.to_lowercase();
    let label_l = label.to_lowercase();
    let target_l = target.to_lowercase();
    running_exes_lower.iter().any(|exe| {
        if !target_l.is_empty() && target_l.ends_with(".exe") && exe == &target_l {
            return true;
        }
        match id_l.as_str() {
            "files" => exe.contains("explorer"),
            "browser" => {
                exe.contains("brave")
                    || exe.contains("msedge")
                    || exe.contains("chrome")
                    || exe.contains("firefox")
            }
            "terminal" => {
                exe.contains("windowsterminal")
                    || exe == "wt.exe"
                    || exe.contains("powershell")
                    || exe.contains("cmd.exe")
            }
            "notes" => exe.contains("notepad"),
            "music" => exe.contains("spotify") || exe.contains("music"),
            "gallery" => exe.contains("photos"),
            "calendar" => exe.contains("outlook") || exe.contains("calendar"),
            "whatsapp" => exe.contains("whatsapp"),
            "discord" => exe.contains("discord"),
            "settings" => exe.contains("systemsettings"),
            _ => {
                let exe_stem = exe.strip_suffix(".exe").unwrap_or(exe);
                if label_l.contains("photoshop") {
                    exe.contains("photoshop")
                } else if label_l.contains("valorant") {
                    exe.contains("valorant")
                } else if label_l.contains("brave") {
                    exe.contains("brave")
                } else if label_l.contains("steam") {
                    exe.contains("steam")
                } else if label_l.contains("file explorer") {
                    exe.contains("explorer")
                } else {
                    !exe_stem.is_empty()
                        && exe_stem.len() >= 3
                        && (label_l.contains(exe_stem) || id_l.contains(exe_stem))
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_auto_hides_until_bottom_hover_and_stays_hidden_in_game() {
        let cfg = AppConfig::default();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        // Starts hidden so apps have true 100% fullscreen.
        assert!(dock.visible_height() <= 3.1);

        // Moving cursor into bottom 6px edge on desktop reveals dock smoothly.
        for _ in 0..180 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 1078.0)), false);
        }
        assert!(
            dock.visible_height() > 75.0,
            "expected dock to reveal on bottom hover, got {}",
            dock.visible_height()
        );

        // Moving cursor away hides dock again cleanly.
        for _ in 0..180 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 540.0)), false);
        }
        assert!(
            dock.visible_height() <= 3.1,
            "expected dock to auto-hide, got {}",
            dock.visible_height()
        );
        assert_eq!(dock.hit_test(960.0, 1040.0), DockAction::None);

        // In fullscreen game, stays hidden even near bottom edge.
        for _ in 0..180 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 1078.0)), true);
        }
        assert!(dock.visible_height() <= 3.1);
    }

    #[test]
    fn dock_hover_magnifies_center_icon_and_hit_tests() {
        let cfg = AppConfig::default();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        // First reveal the dock by hovering bottom edge.
        for _ in 0..120 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 1078.0)), false);
        }
        let center_idx = dock.items.len() / 2;

        // Place cursor directly over the center icon.
        let (cx, cy, _) = dock.item_layout()[center_idx];
        for _ in 0..120 {
            dock.step_animation(1.0 / 60.0, Some((cx, cy)), false);
        }

        assert_eq!(dock.hovered_idx, Some(center_idx));
        let center_scale = dock.items[center_idx].scale.value;
        let neighbor_scale = dock.items[center_idx - 1].scale.value;
        let far_scale = dock.items[0].scale.value;

        assert!(
            center_scale > 1.35,
            "center icon should magnify near 1.45x, got {}",
            center_scale
        );
        assert!(center_scale > neighbor_scale && neighbor_scale > far_scale);

        // Hit-testing the magnified center icon returns LaunchApp for that item's target.
        let (hit_x, hit_y, _) = dock.item_layout()[center_idx];
        assert_eq!(
            dock.hit_test(hit_x, hit_y),
            DockAction::LaunchApp(dock.items[center_idx].app.target.clone())
        );
    }

    #[test]
    fn dock_icons_never_overflow_pill_during_mid_flight_reveal() {
        let cfg = AppConfig::default();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        for vis in [0.15_f32, 0.35, 0.65, 0.9, 1.0] {
            dock.visibility.value = vis;
            let (dx, _dy, dw, dh) = dock.dock_rect();
            assert_eq!(dh, DOCK_FULL_H);
            for (cx, _cy, diam) in dock.item_layout() {
                let r = diam * 0.5;
                assert!(
                    cx - r >= dx && cx + r <= dx + dw,
                    "icon [{}, {}] overflowed dock [{}, {}] at vis={vis}",
                    cx - r,
                    cx + r,
                    dx,
                    dx + dw
                );
            }
        }
    }

    #[test]
    fn dock_updates_running_dots_from_active_exes() {
        let cfg = AppConfig::default();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        assert!(dock.update_running_apps(&[
            "chrome.exe".to_string(),
            "WhatsApp.exe".to_string(),
            "WindowsTerminal.exe".to_string(),
        ]));
        assert!(dock.items.iter().find(|i| i.app.id == "browser").unwrap().running);
        assert!(dock.items.iter().find(|i| i.app.id == "whatsapp").unwrap().running);
        assert!(dock.items.iter().find(|i| i.app.id == "terminal").unwrap().running);
        assert!(!dock.items.iter().find(|i| i.app.id == "discord").unwrap().running);
        // Second identical update reports no change (keeps idle dirty=false).
        assert!(!dock.update_running_apps(&[
            "chrome.exe".to_string(),
            "WhatsApp.exe".to_string(),
            "WindowsTerminal.exe".to_string(),
        ]));
    }

    #[test]
    fn taskbar_pinned_scanner_maps_real_lnk_and_native_apps() {
        let dir = std::env::temp_dir().join(format!("nothing_os_taskbar_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "Adobe Photoshop 2027.lnk",
            "Brave.lnk",
            "File Explorer.lnk",
            "Steam.lnk",
            "VALORANT.lnk",
            "Calculator.lnk",
            "Notepad.lnk",
            "ignore.txt",
        ] {
            std::fs::write(dir.join(f), b"stub").unwrap();
        }
        let pins = load_taskbar_pinned_apps_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(pins.len(), 7);
        let ps = pins.iter().find(|p| p.label.contains("Photoshop")).unwrap();
        assert_eq!(ps.icon_svg, "photoshop.svg");
        assert!(ps.target.ends_with("Adobe Photoshop 2027.lnk"));

        let fe = pins.iter().find(|p| p.label == "File Explorer").unwrap();
        assert_eq!(fe.icon_svg, "files.svg");
        assert_eq!(fe.target, "explorer.exe");

        let calc = pins.iter().find(|p| p.label == "Calculator").unwrap();
        assert_eq!(calc.icon_svg, "calculator.svg");
        assert_eq!(calc.target, "calc.exe");

        let np = pins.iter().find(|p| p.label == "Notepad").unwrap();
        assert_eq!(np.icon_svg, "notes.svg");
        assert_eq!(np.target, "notepad.exe");

        let val = pins.iter().find(|p| p.label == "VALORANT").unwrap();
        assert_eq!(val.icon_svg, "valorant.svg");
    }

    #[test]
    fn dock_14_pinned_apps_stay_open_when_hovering_outer_icons() {
        let mut cfg = AppConfig::default();
        cfg.pinned_apps = (0..14)
            .map(|i| PinnedApp {
                id: format!("app-{i}"),
                label: format!("App {i}"),
                icon_svg: "monitor.svg".to_string(),
                target: format!("app{i}.exe"),
            })
            .collect();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        // Reveal via bottom center hover
        for _ in 0..120 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 1078.0)), false);
        }
        assert!(dock.visible_height() > 75.0);

        // Slide cursor to outer icon #0 and outer icon #13 (both > 360px from center!)
        let layout = dock.item_layout();
        let (left_cx, left_cy, _) = layout[0];
        let (right_cx, right_cy, _) = layout[13];
        assert!((left_cx - 960.0).abs() > 360.0);
        assert!((right_cx - 960.0).abs() > 360.0);

        for _ in 0..60 {
            dock.step_animation(1.0 / 60.0, Some((left_cx, left_cy)), false);
        }
        assert!(dock.visible_height() > 75.0, "dock collapsed while hovering icon #0");
        assert_eq!(dock.hovered_idx, Some(0));

        for _ in 0..60 {
            dock.step_animation(1.0 / 60.0, Some((right_cx, right_cy)), false);
        }
        assert!(dock.visible_height() > 75.0, "dock collapsed while hovering icon #13");
        assert_eq!(dock.hovered_idx, Some(13));
    }
}
