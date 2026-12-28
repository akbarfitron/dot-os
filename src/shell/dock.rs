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
use crate::shell::alt_tab::{
    classify_window_dedup_key, pretty_app_name_with_title, SwitcherWindow,
};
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
        let mut matched_keys: std::collections::HashSet<String> = std::collections::HashSet::new();

        // 1) Update pinned items
        for item in &mut self.items {
            if item.is_dynamic {
                continue;
            }
            let found = open_windows.iter().find(|w| {
                matches_running_window(
                    &item.app.id,
                    &item.app.label,
                    &item.app.target,
                    &w.exe_name,
                    &w.title,
                )
            });
            let new_running = found.is_some();
            let new_hwnd = found.map(|w| w.hwnd_raw).unwrap_or(0);
            let new_title = found.map(|w| w.title.clone()).unwrap_or_default();
            if let Some(w) = found {
                matched_keys.insert(classify_window_dedup_key(&w.exe_name, &w.title));
            }
            if item.running != new_running
                || item.running_hwnd != new_hwnd
                || item.running_title != new_title
            {
                item.running = new_running;
                item.running_hwnd = new_hwnd;
                item.running_title = new_title;
                changed = true;
            }
        }

        // 2) Collect unique open non-pinned apps (up to 6), separating UWP apps cleanly
        let mut wanted_dyn: Vec<(String, &SwitcherWindow)> = Vec::new();
        for w in open_windows {
            let exe_l = w.exe_name.to_lowercase();
            if exe_l.contains("rust-explorer") || exe_l.contains("rust explorer") {
                continue;
            }
            let key = classify_window_dedup_key(&w.exe_name, &w.title);
            if key.is_empty() || matched_keys.contains(&key) {
                continue;
            }
            matched_keys.insert(key.clone());
            wanted_dyn.push((key, w));
            if wanted_dyn.len() >= 6 {
                break;
            }
        }

        let old_dyn_sig: Vec<(isize, &str, &str)> = self
            .items
            .iter()
            .filter(|i| i.is_dynamic)
            .map(|i| (i.running_hwnd, i.app.icon_svg.as_str(), i.running_title.as_str()))
            .collect();
        let new_dyn_sig: Vec<(isize, String, &str)> = wanted_dyn
            .iter()
            .map(|(_, w)| (w.hwnd_raw, format!("{}.svg", w.icon_svg), w.title.as_str()))
            .collect();
        let dyn_changed = old_dyn_sig.len() != new_dyn_sig.len()
            || old_dyn_sig.iter().zip(new_dyn_sig.iter()).any(|(a, b)| {
                a.0 != b.0 || a.1 != b.1.as_str() || a.2 != b.2
            });

        if dyn_changed {
            self.items.retain(|i| !i.is_dynamic);
            for (key, w) in wanted_dyn {
                let label = pretty_app_name_with_title(&w.exe_name, &w.title);
                self.items.push(DockItemState {
                    app: PinnedApp {
                        id: format!("open-{key}"),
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

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
    }

    /// Updates each dock item's `running` dot state from active window executable names.
    /// Returns `true` if any running indicator changed.
    pub fn update_running_apps(&mut self, running_exes: &[String]) -> bool {
        let mut changed = false;
        for item in &mut self.items {
            let is_running = running_exes.iter().any(|exe| {
                matches_running_window(&item.app.id, &item.app.label, &item.app.target, exe, "")
            });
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
                let item = &self.items[i];
                let target_l = item.app.target.trim().to_lowercase();
                let is_native = matches!(
                    target_l.as_str(),
                    "calc.exe" | "calculator" | "notepad.exe" | "notes"
                ) || target_l.starts_with("nothing:");
                if item.running && item.running_hwnd != 0 && !is_native {
                    return DockAction::FocusWindow(item.running_hwnd);
                }
                return DockAction::LaunchApp(item.app.target.clone());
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
    } else if lower.contains("antigravity") {
        "antigravity.svg"
    } else if lower.contains("claude") {
        "claude.svg"
    } else if lower.contains("figcraft") {
        "figcraft.svg"
    } else if lower.contains("artcraft") {
        "artcraft.svg"
    } else if lower.contains("media encoder") {
        "media_encoder.svg"
    } else if lower.contains("maxon") {
        "maxon.svg"
    } else if lower.contains("mister horse") {
        "mister_horse.svg"
    } else if lower.contains("voicemod") {
        "voicemod.svg"
    } else if lower.contains("grand theft auto") || lower.contains("gta") {
        "gta_vi.svg"
    } else if lower.contains("vodka") {
        "vodka.svg"
    } else if lower.contains("game bar") {
        "game_bar.svg"
    } else if lower.contains("netmarble") {
        "netmarble.svg"
    } else if lower.contains("seven knights") {
        "seven_knights.svg"
    } else if lower.contains("silver palace") {
        "silver_palace.svg"
    } else if lower.contains("nothing desktop") || lower == "nothing os" {
        "nothing_os.svg"
    } else if lower.contains("windhawk") {
        "windhawk.svg"
    } else if lower.contains("mangodisk") {
        "mangodisk.svg"
    } else if lower.contains("cyberspace") {
        "cyberspace.svg"
    } else if lower.contains("mister download") {
        "mister_download.svg"
    } else if lower.contains("tailremote") {
        "tailremote.svg"
    } else if lower.contains("remote desktop") || lower == "mstsc" {
        "remote_desktop.svg"
    } else if lower.contains("control panel") {
        "control_panel.svg"
    } else if lower.contains("task manager") || lower.contains("resource monitor") || lower.contains("performance monitor") {
        "task_manager.svg"
    } else if lower.contains("security") || lower.contains("defender") || lower.contains("firewall") {
        "windows_security.svg"
    } else if lower.contains("realtek") {
        "realtek_audio.svg"
    } else if lower.contains("registry") || lower.contains("regedit") {
        "registry_editor.svg"
    } else if lower.contains("disk cleanup") || lower.contains("defrag") || lower.contains("recovery") {
        "disk_cleanup.svg"
    } else if lower.contains("event viewer") {
        "event_viewer.svg"
    } else if lower.contains("services") || lower.contains("component services") {
        "services.svg"
    } else if lower.contains("live caption") {
        "live_captions.svg"
    } else if lower.contains("magnif") {
        "magnifier.svg"
    } else if lower.contains("on-screen keyboard") || lower == "osk" {
        "keyboard_osk.svg"
    } else if lower.contains("print") || lower.contains("fax") {
        "print_mgmt.svg"
    } else if lower.contains("backup") {
        "backup.svg"
    } else if lower.contains("ubuntu") {
        "ubuntu.svg"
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
        if lower.contains("rust-explorer") || lower.contains("rust explorer") {
            continue;
        }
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

fn matches_running_window(
    id: &str,
    label: &str,
    target: &str,
    exe_raw: &str,
    title_raw: &str,
) -> bool {
    let exe = exe_raw.trim().to_lowercase();
    if exe.is_empty() || exe == "app.exe" {
        return false;
    }
    let id_l = id.to_lowercase();
    let label_l = label.to_lowercase();
    let target_l = target.to_lowercase();
    let title_l = title_raw.to_lowercase();

    // Direct .exe target match (e.g. target="brave.exe" vs exe="brave.exe")
    if target_l.ends_with(".exe") {
        let target_base = target_l.rsplit(['\\', '/']).next().unwrap_or(&target_l);
        if exe == target_base {
            return true;
        }
    }

    // UWP ApplicationFrameHost.exe matching by real window title
    if exe == "applicationframehost.exe" {
        if label_l.contains("whatsapp") || id_l == "whatsapp" {
            return title_l.contains("whatsapp");
        }
        if label_l.contains("photo") || id_l == "gallery" {
            return title_l.contains("photo") || title_l.contains("foto");
        }
        if label_l.contains("setting") || id_l == "settings" {
            return title_l.contains("setting") || title_l.contains("setelan");
        }
        if label_l.contains("store") {
            return title_l.contains("store");
        }
        if label_l.contains("calc") || id_l == "calculator" {
            return title_l.contains("calc") || title_l.contains("kalkulator");
        }
        return false;
    }

    // Strict canonical matching for pinned & well-known apps (zero cross-browser or substring hijacking!)
    if id_l == "files" || label_l.contains("file explorer") || label_l == "explorer" {
        return exe == "explorer.exe";
    }
    if label_l.contains("brave") {
        return exe == "brave.exe";
    }
    if label_l.contains("chrome") {
        return exe == "chrome.exe";
    }
    if label_l.contains("firefox") {
        return exe == "firefox.exe";
    }
    if label_l.contains("edge") {
        return exe == "msedge.exe";
    }
    if id_l == "browser" {
        return matches!(exe.as_str(), "brave.exe" | "msedge.exe" | "chrome.exe" | "firefox.exe");
    }
    if id_l == "terminal" || label_l.contains("terminal") {
        return matches!(exe.as_str(), "windowsterminal.exe" | "wt.exe" | "cmd.exe");
    }
    if label_l.contains("powershell") {
        return exe == "powershell.exe" || exe == "pwsh.exe";
    }
    if label_l.contains("visual studio code") || label_l == "vs code" {
        return exe == "code.exe" || exe.contains("code - insiders");
    }
    if label_l.contains("antigravity") {
        return exe.contains("antigravity");
    }
    if label_l.contains("figcraft") {
        return exe.contains("figcraft");
    }
    if label_l.contains("figma") {
        return exe.contains("figma");
    }
    if label_l.contains("photoshop") {
        return exe.contains("photoshop");
    }
    if label_l.contains("premiere") {
        return exe.contains("premiere");
    }
    if label_l.contains("after effects") || label_l.contains("afterfx") {
        return exe.contains("afterfx");
    }
    if label_l.contains("illustrator") {
        return exe.contains("illustrator");
    }
    if label_l.contains("lightroom") {
        return exe.contains("lightroom");
    }
    if label_l.contains("creative cloud") {
        return exe.contains("creative cloud");
    }
    if label_l.contains("blender") {
        return exe.contains("blender");
    }
    if label_l.contains("cinema 4d") || label_l.contains("cinema4d") {
        return exe.contains("cinema 4d") || exe.contains("cinema4d");
    }
    if label_l.contains("valorant") {
        return exe.contains("valorant");
    }
    if label_l.contains("riot") {
        return exe.contains("riotclient");
    }
    if label_l.contains("steam") {
        return exe == "steam.exe";
    }
    if id_l == "whatsapp" || label_l.contains("whatsapp") {
        return exe.contains("whatsapp");
    }
    if id_l == "discord" || label_l.contains("discord") {
        return exe.contains("discord");
    }
    if id_l == "music" || label_l.contains("spotify") {
        return exe.contains("spotify");
    }
    if label_l.contains("vlc") {
        return exe == "vlc.exe";
    }
    if label_l.contains("obs") {
        return exe == "obs64.exe" || exe == "obs32.exe";
    }
    if id_l == "notes" || label_l.contains("notepad") {
        return exe == "notepad.exe";
    }
    if id_l == "gallery" || label_l.contains("photo") {
        return exe.contains("photos");
    }
    if id_l == "calendar" || label_l.contains("outlook") {
        return exe.contains("outlook");
    }
    if id_l == "settings" || label_l.contains("setting") {
        return exe == "systemsettings.exe";
    }

    // Strict whole-word token matching for any other custom app (never matches generic/short stems like "app"!).
    let exe_stem = exe.strip_suffix(".exe").unwrap_or(&exe);
    if exe_stem.len() < 4
        || matches!(
            exe_stem,
            "app" | "host" | "main" | "client" | "helper" | "service" | "launcher" | "setup" | "update"
        )
    {
        return false;
    }
    label_l
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == exe_stem)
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
            "Rust-explorer.lnk",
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
        assert!(
            !pins.iter().any(|p| p.label.to_lowercase().contains("rust-explorer")),
            "Rust-explorer must stay hidden from the dock"
        );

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

    #[test]
    fn generic_app_exe_never_hijacks_whatsapp_and_uwp_apps_separate_cleanly() {
        let cfg = AppConfig::default();
        let mut dock = DarkGlassDock::new_headless(1920, 1080, &cfg);
        let wins = vec![
            SwitcherWindow {
                hwnd_raw: 1001,
                title: "Elevated Utility".into(),
                exe_name: "app.exe".into(),
                icon_svg: "monitor".into(),
            },
            SwitcherWindow {
                hwnd_raw: 1002,
                title: "Photos".into(),
                exe_name: "ApplicationFrameHost.exe".into(),
                icon_svg: "gallery".into(),
            },
            SwitcherWindow {
                hwnd_raw: 1003,
                title: "Microsoft Store".into(),
                exe_name: "ApplicationFrameHost.exe".into(),
                icon_svg: "microsoft_store".into(),
            },
            SwitcherWindow {
                hwnd_raw: 1004,
                title: "WhatsApp".into(),
                exe_name: "ApplicationFrameHost.exe".into(),
                icon_svg: "whatsapp".into(),
            },
        ];

        assert!(dock.sync_open_windows(&wins));
        // WhatsApp must match its real UWP window (1004), NEVER hijacked by "app.exe" (1001)!
        let wa = dock.items.iter().find(|i| i.app.id == "whatsapp").unwrap();
        assert!(wa.running);
        assert_eq!(wa.running_hwnd, 1004);

        // Microsoft Store appears as its own dynamic item (not collapsed with Photos/WhatsApp).
        let store = dock
            .items
            .iter()
            .find(|i| i.is_dynamic && i.app.icon_svg == "microsoft_store.svg")
            .unwrap();
        assert_eq!(store.running_hwnd, 1003);

        // Clicking an already-running external app in Dock focuses its HWND cleanly.
        for _ in 0..120 {
            dock.step_animation(1.0 / 60.0, Some((960.0, 1078.0)), false);
        }
        let wa_idx = dock.items.iter().position(|i| i.app.id == "whatsapp").unwrap();
        let (wx, wy, _) = dock.item_layout()[wa_idx];
        assert_eq!(dock.hit_test(wx, wy), DockAction::FocusWindow(1004));
    }
}
