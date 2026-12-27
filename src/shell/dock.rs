//! Dark Transparent Glass Dock with 144Hz interruptible spring magnification and 3px gaming auto-hide.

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

const BASE_ICON_DIAM: f32 = 48.0;
const ICON_GAP: f32 = 10.0;
const BASE_SLOT_PITCH: f32 = BASE_ICON_DIAM + ICON_GAP;
const DOCK_PAD_X: f32 = 18.0;
const DOCK_CORNER_RADIUS: f32 = 28.0;
const DOCK_BOTTOM_MARGIN: f32 = 12.0;
const HANDLE_HIDE_THRESHOLD: f32 = 6.0;
const HANDLE_W: f32 = 140.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    None,
    LaunchApp(String),
    ToggleContextMenu(usize),
}

#[derive(Debug, Clone)]
pub struct DockItemState {
    pub app: PinnedApp,
    pub scale: Spring1D,
    pub running: bool,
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
        let items = cfg
            .pinned_apps
            .iter()
            .cloned()
            .map(|app| DockItemState {
                app,
                scale: Spring1D::new(1.0),
                running: false,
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
        let h = self.visible_height();

        let content_w: f32 = self
            .items
            .iter()
            .map(|item| BASE_ICON_DIAM * item.scale.value.clamp(0.8, 1.6))
            .sum::<f32>()
            + (self.items.len().saturating_sub(1) as f32) * ICON_GAP;
        let full_w = (DOCK_PAD_X * 2.0 + content_w).max(HANDLE_W);
        let w = HANDLE_W + (full_w - HANDLE_W) * vis;

        let x = ((self.screen_w as f32) - w) * 0.5;
        let y = (self.screen_h as f32) - h - (DOCK_BOTTOM_MARGIN * vis);
        (x, y, w, h)
    }

    pub fn step_animation(&mut self, dt: f32, cursor: Option<(f32, f32)>, fullscreen_game: bool) {
        let was_visible = self.visibility.target > 0.5;
        let center_x = self.screen_w as f32 * 0.5;
        let reveal_zone = cursor
            .map(|(cx, cy)| {
                let in_center_x = (cx - center_x).abs() <= 360.0;
                if was_visible {
                    in_center_x && cy >= (self.screen_h as f32 - 98.0)
                } else {
                    in_center_x && cy >= (self.screen_h as f32 - 6.0)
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
                return DockAction::LaunchApp(self.items[i].app.target.clone());
            }
        }

        DockAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let (r, g, b, _) = COLOR_DOCK_GLASS_RGBA;
        let glass_color = rgba_f(r, g, b, self.dock_opacity);
        let rim_color = hex_color(0xFFFFFF, 0x26 as f32 / 255.0);
        let red_color = hex_color(COLOR_NOTHING_RED, 1.0);
        let white_color = hex_color(0xFFFFFF, 1.0);
        let dark_circle_color = hex_color(0x18181C, 0xD8 as f32 / 255.0);
        let dark_glass_circle = hex_color(0x18181C, 0xA0 as f32 / 255.0);
        let light_circle_color = hex_color(0xFFFFFF, 0.90);
        let tooltip_bg_color = hex_color(0x0D0D10, 0.90);

        unsafe {
            let Ok(glass_brush) = dc.CreateSolidColorBrush(&glass_color, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&rim_color, None) else {
                return;
            };

            // Completely hidden until mouse hovers bottom edge (true 100% fullscreen for apps).
            if self.visible_height() <= HANDLE_HIDE_THRESHOLD {
                return;
            }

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
                let _ = svgs.draw_icon(
                    dc,
                    icon_stem,
                    cx - icon_size * 0.5,
                    cy - icon_size * 0.5,
                    icon_size,
                    tint_hex,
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

                // Floating glass tooltip pill above hovered icon.
                if is_hovered {
                    if let Some(ref fmt) = tooltip_fmt {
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
}
