//! Asymmetric Nothing OS Control Center Bento (`#1A1A1E` <-> `#FFFFFF` binary flip + thick sliders).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use crate::config::{AppConfig, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_MONO, FONT_SANS};
use crate::motion::Spring1D;
use crate::optimizer::TweakId;
use crate::shell::audio::{get_master_volume_pct, set_master_volume_pct};

const PANEL_W: f32 = 420.0;
const PANEL_H: f32 = 560.0;
const PANEL_Y: f32 = 52.0;
const PANEL_RIGHT_MARGIN: f32 = 16.0;
const PAD: f32 = 18.0;

const BENTO_TOP_OFFSET: f32 = 50.0;
const PILL_W: f32 = 186.0;
const PILL_H: f32 = 62.0;
const PILL_GAP: f32 = 12.0;
const BT_CARD_H: f32 = PILL_H * 2.0 + PILL_GAP;

const CIRCLE_ROW_OFFSET: f32 = 202.0;
const CIRCLE_DIAM: f32 = 84.0;
const CIRCLE_GAP: f32 = 16.0;

const SLIDER_START_OFFSET: f32 = 304.0;
const SLIDER_W: f32 = PANEL_W - PAD * 2.0;
const SLIDER_H: f32 = 48.0;
const SLIDER_GAP: f32 = 12.0;

const BOTTOM_ROW_OFFSET: f32 = 490.0;
const FOOTER_BTN_DIAM: f32 = 52.0;

const DOCK_OPACITY_MIN: f32 = 0.30;
const DOCK_OPACITY_MAX: f32 = 0.95;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlAction {
    None,
    ToggleWifi,
    ToggleHotspot,
    ToggleBluetooth,
    ToggleFocus,
    ToggleGameMode,
    ToggleWarm,
    TriggerOptimizer(TweakId),
    SetVolume(u8),
    SetDockOpacity(f32),
    LockScreen,
    OpenSettings,
}

#[derive(Debug, Clone)]
pub struct ControlCenter {
    pub open: bool,
    pub anim: Spring1D,
    pub wifi_on: bool,
    pub hotspot_on: bool,
    pub bluetooth_on: bool,
    pub focus_on: bool,
    pub game_mode: bool,
    pub warm_shift: bool,
    pub brightness: f32,
    pub volume: f32,
    pub dock_opacity: f32,
    pub hovered_zone: Option<u8>,
    pub active_slider: Option<usize>,
    panel_rect: (f32, f32, f32, f32),
}

impl ControlCenter {
    pub fn new(screen_w: u32, cfg: &AppConfig) -> Self {
        let x = ((screen_w as f32) - (PANEL_W + PANEL_RIGHT_MARGIN)).max(PANEL_RIGHT_MARGIN);
        let init_vol = (get_master_volume_pct() as f32 / 100.0).clamp(0.0, 1.0);
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            wifi_on: true,
            hotspot_on: false,
            bluetooth_on: true,
            focus_on: false,
            game_mode: false,
            warm_shift: false,
            brightness: 0.80,
            volume: init_vol,
            dock_opacity: cfg.dock_opacity.clamp(DOCK_OPACITY_MIN, DOCK_OPACITY_MAX),
            hovered_zone: None,
            active_slider: None,
            panel_rect: (x, PANEL_Y, PANEL_W, PANEL_H),
        }
    }

    pub fn set_screen_size(&mut self, screen_w: u32) {
        let w = PANEL_W.min((screen_w as f32 - 32.0).max(280.0));
        let x = ((screen_w as f32) - (w + PANEL_RIGHT_MARGIN)).max(PANEL_RIGHT_MARGIN);
        self.panel_rect = (x, PANEL_Y, w, PANEL_H);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        self.panel_rect
    }

    pub fn refresh_volume(&mut self) {
        self.volume = (get_master_volume_pct() as f32 / 100.0).clamp(0.0, 1.0);
    }

    pub fn sync_volume_pct(&mut self, pct: u8) {
        self.volume = (pct.min(100) as f32) / 100.0;
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.refresh_volume();
        } else {
            self.hovered_zone = None;
            self.active_slider = None;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_zone = None;
        self.active_slider = None;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_up(&mut self) {
        self.active_slider = None;
    }

    fn apply_slider_x(&mut self, idx: usize, x: f32) -> ControlAction {
        let rect = self.slider_rect(idx);
        let norm = ((x - rect.0) / rect.2).clamp(0.0, 1.0);
        match idx {
            0 => {
                self.brightness = norm;
                ControlAction::None
            }
            1 => {
                self.volume = norm;
                let pct = (norm * 100.0).round() as u8;
                let _ = set_master_volume_pct(pct);
                ControlAction::SetVolume(pct)
            }
            2 => {
                self.dock_opacity = (DOCK_OPACITY_MIN + norm * (DOCK_OPACITY_MAX - DOCK_OPACITY_MIN))
                    .clamp(DOCK_OPACITY_MIN, DOCK_OPACITY_MAX);
                ControlAction::SetDockOpacity(self.dock_opacity)
            }
            _ => ControlAction::None,
        }
    }

    fn hit_hover_zone(&self, x: f32, y: f32) -> Option<u8> {
        if !self.open {
            return None;
        }
        if point_in_rect(x, y, self.wifi_rect()) {
            return Some(1);
        }
        if point_in_rect(x, y, self.hotspot_rect()) {
            return Some(2);
        }
        if point_in_rect(x, y, self.bluetooth_rect()) {
            return Some(3);
        }
        for i in 0..4 {
            if point_in_circle(x, y, self.circle_center(i)) {
                return Some(4 + i as u8);
            }
        }
        for i in 0..3 {
            if point_in_rect(x, y, self.slider_rect(i)) {
                return Some(8 + i as u8);
            }
        }
        if point_in_circle(x, y, self.settings_btn_center()) {
            return Some(11);
        }
        if point_in_circle(x, y, self.lock_btn_center()) {
            return Some(12);
        }
        None
    }

    /// Updates hover feedback and drags any active slider smoothly.
    /// Returns `(needs_redraw, emitted_action)`.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> (bool, ControlAction) {
        let mut dirty = false;
        let mut action = ControlAction::None;
        if let Some(slider_idx) = self.active_slider {
            if self.open {
                action = self.apply_slider_x(slider_idx, x);
                dirty = true;
            } else {
                self.active_slider = None;
            }
        }
        let next_hover = self.hit_hover_zone(x, y);
        if next_hover != self.hovered_zone {
            self.hovered_zone = next_hover;
            dirty = true;
        }
        (dirty, action)
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 260.0, 26.0);
    }

    fn wifi_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        (px + PAD, py + BENTO_TOP_OFFSET, PILL_W, PILL_H)
    }

    fn hotspot_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        (
            px + PAD,
            py + BENTO_TOP_OFFSET + PILL_H + PILL_GAP,
            PILL_W,
            PILL_H,
        )
    }

    fn bluetooth_rect(&self) -> (f32, f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        (
            px + PAD + PILL_W + PILL_GAP,
            py + BENTO_TOP_OFFSET,
            PILL_W,
            BT_CARD_H,
        )
    }

    fn circle_center(&self, idx: usize) -> (f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        let r = CIRCLE_DIAM * 0.5;
        let cx = px + PAD + (idx as f32) * (CIRCLE_DIAM + CIRCLE_GAP) + r;
        let cy = py + CIRCLE_ROW_OFFSET + r;
        (cx, cy, r)
    }

    fn slider_rect(&self, idx: usize) -> (f32, f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        let y = py + SLIDER_START_OFFSET + (idx as f32) * (SLIDER_H + SLIDER_GAP);
        (px + PAD, y, SLIDER_W, SLIDER_H)
    }

    fn settings_btn_center(&self) -> (f32, f32, f32) {
        let (px, py, _, _) = self.panel_rect;
        let r = FOOTER_BTN_DIAM * 0.5;
        (px + PAD + r, py + BOTTOM_ROW_OFFSET + r, r)
    }

    fn lock_btn_center(&self) -> (f32, f32, f32) {
        let (px, py, pw, _) = self.panel_rect;
        let r = FOOTER_BTN_DIAM * 0.5;
        (px + pw - PAD - r, py + BOTTOM_ROW_OFFSET + r, r)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> ControlAction {
        if !self.open {
            return ControlAction::None;
        }

        if point_in_rect(x, y, self.wifi_rect()) {
            self.wifi_on = !self.wifi_on;
            return ControlAction::ToggleWifi;
        }
        if point_in_rect(x, y, self.hotspot_rect()) {
            self.hotspot_on = !self.hotspot_on;
            return ControlAction::ToggleHotspot;
        }
        if point_in_rect(x, y, self.bluetooth_rect()) {
            self.bluetooth_on = !self.bluetooth_on;
            return ControlAction::ToggleBluetooth;
        }

        if point_in_circle(x, y, self.circle_center(0)) {
            self.focus_on = !self.focus_on;
            return ControlAction::ToggleFocus;
        }
        if point_in_circle(x, y, self.circle_center(1)) {
            self.game_mode = !self.game_mode;
            return ControlAction::ToggleGameMode;
        }
        if point_in_circle(x, y, self.circle_center(2)) {
            self.warm_shift = !self.warm_shift;
            return ControlAction::ToggleWarm;
        }
        if point_in_circle(x, y, self.circle_center(3)) {
            return ControlAction::TriggerOptimizer(TweakId::DisableBackgroundApps);
        }

        let b_rect = self.slider_rect(0);
        if point_in_rect(x, y, b_rect) {
            self.active_slider = Some(0);
            return self.apply_slider_x(0, x);
        }

        let v_rect = self.slider_rect(1);
        if point_in_rect(x, y, v_rect) {
            self.active_slider = Some(1);
            return self.apply_slider_x(1, x);
        }

        let d_rect = self.slider_rect(2);
        if point_in_rect(x, y, d_rect) {
            self.active_slider = Some(2);
            return self.apply_slider_x(2, x);
        }

        if point_in_circle(x, y, self.settings_btn_center()) {
            return ControlAction::OpenSettings;
        }
        if point_in_circle(x, y, self.lock_btn_center()) {
            return ControlAction::LockScreen;
        }

        ControlAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let progress = self.anim.value.clamp(0.0, 1.0);
        if !self.open && progress <= 0.01 {
            return;
        }
        let alpha = if self.open { progress.max(0.05) } else { progress };
        let slide_y = (1.0 - progress) * -14.0;

        let panel_bg = rgba_f(9, 9, 13, 0.90 * alpha);
        let panel_rim = rgba_f(255, 255, 255, 0.14 * alpha);
        let hover_rim = rgba_f(255, 255, 255, 0.44 * alpha);
        let inactive_tile = hex_color(0x1A1A1E, alpha);
        let inactive_hover = hex_color(0x24242C, alpha);
        let active_tile = hex_color(0xFFFFFF, alpha);
        let white_text = hex_color(0xFFFFFF, alpha);
        let muted_text = hex_color(0xFFFFFF, 0.62 * alpha);
        let black_text = hex_color(0x000000, alpha);
        let muted_black = hex_color(0x000000, 0.62 * alpha);
        let red_accent = hex_color(COLOR_NOTHING_RED, alpha);

        unsafe {
            let Ok(panel_brush) = dc.CreateSolidColorBrush(&panel_bg, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&panel_rim, None) else {
                return;
            };
            let Ok(hover_rim_brush) = dc.CreateSolidColorBrush(&hover_rim, None) else {
                return;
            };
            let Ok(inactive_brush) = dc.CreateSolidColorBrush(&inactive_tile, None) else {
                return;
            };
            let Ok(inactive_hover_brush) = dc.CreateSolidColorBrush(&inactive_hover, None) else {
                return;
            };
            let Ok(active_brush) = dc.CreateSolidColorBrush(&active_tile, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_text, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted_text, None) else {
                return;
            };
            let Ok(black_brush) = dc.CreateSolidColorBrush(&black_text, None) else {
                return;
            };
            let Ok(muted_black_brush) = dc.CreateSolidColorBrush(&muted_black, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red_accent, None) else {
                return;
            };

            let Ok(mono_header) = fonts.format(FONT_MONO, 10.5, true, false) else {
                return;
            };
            let _ = mono_header.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(title_left) = fonts.format(FONT_SANS, 13.0, true, false) else {
                return;
            };
            let _ = title_left.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(sub_left) = fonts.format(FONT_MONO, 10.0, false, false) else {
                return;
            };
            let _ = sub_left.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(circle_fmt) = fonts.format(FONT_MONO, 11.0, true, true) else {
                return;
            };

            let Ok(slider_right) = fonts.format(FONT_MONO, 11.0, true, false) else {
                return;
            };
            let _ = slider_right.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = slider_right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);

            let (px, py, pw, ph) = self.panel_rect;
            let py = py + slide_y;

            // Main dark glass container
            let panel_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px,
                    top: py,
                    right: px + pw,
                    bottom: py + ph,
                },
                radiusX: 32.0,
                radiusY: 32.0,
            };
            dc.FillRoundedRectangle(&panel_rr, &panel_brush);
            dc.DrawRoundedRectangle(&panel_rr, &rim_brush, 1.0, None);

            // Header row
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: px + PAD + 4.0,
                        y: py + PAD + 10.0,
                    },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &red_brush,
            );
            draw_text(
                dc,
                "CONTROL CENTER",
                &mono_header,
                &muted_brush,
                px + PAD + 14.0,
                py + PAD,
                px + pw - PAD,
                py + PAD + 20.0,
            );

            // Top-left: 2 stacked 2x1 stadium pills (WI-FI 6, HOTSPOT)
            for (zone_id, rect, label, active) in [
                (1u8, self.wifi_rect(), "WI-FI 6", self.wifi_on),
                (2u8, self.hotspot_rect(), "HOTSPOT", self.hotspot_on),
            ] {
                let (rx, ry, rw, rh) = (rect.0, rect.1 + slide_y, rect.2, rect.3);
                let hovered = self.hovered_zone == Some(zone_id);
                let fill = if active {
                    &active_brush
                } else if hovered {
                    &inactive_hover_brush
                } else {
                    &inactive_brush
                };
                let fg = if active { &black_brush } else { &white_brush };
                let sub_fg = if active {
                    &muted_black_brush
                } else {
                    &muted_brush
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rx,
                        top: ry,
                        right: rx + rw,
                        bottom: ry + rh,
                    },
                    radiusX: rh * 0.5,
                    radiusY: rh * 0.5,
                };
                dc.FillRoundedRectangle(&rr, fill);
                if hovered {
                    dc.DrawRoundedRectangle(
                        &rr,
                        if active { &red_brush } else { &hover_rim_brush },
                        1.4,
                        None,
                    );
                }
                draw_text(
                    dc,
                    label,
                    &title_left,
                    fg,
                    rx + 20.0,
                    ry + 10.0,
                    rx + rw - 16.0,
                    ry + 34.0,
                );
                draw_text(
                    dc,
                    if active { "ON" } else { "OFF" },
                    &sub_left,
                    sub_fg,
                    rx + 20.0,
                    ry + 32.0,
                    rx + rw - 16.0,
                    ry + 52.0,
                );
            }

            // Top-right: 2x2 rounded-square BLUETOOTH card with authentic bluetooth.svg
            let (bx, by, bw, bh) = self.bluetooth_rect();
            let by = by + slide_y;
            let bt_hovered = self.hovered_zone == Some(3);
            let bt_fill = if self.bluetooth_on {
                &active_brush
            } else if bt_hovered {
                &inactive_hover_brush
            } else {
                &inactive_brush
            };
            let bt_fg = if self.bluetooth_on {
                &black_brush
            } else {
                &white_brush
            };
            let bt_sub = if self.bluetooth_on {
                &muted_black_brush
            } else {
                &muted_brush
            };
            let bt_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx,
                    top: by,
                    right: bx + bw,
                    bottom: by + bh,
                },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&bt_rr, bt_fill);
            if bt_hovered {
                dc.DrawRoundedRectangle(
                    &bt_rr,
                    if self.bluetooth_on { &red_brush } else { &hover_rim_brush },
                    1.4,
                    None,
                );
            }
            let _ = svgs.draw_icon_alpha(
                dc,
                "bluetooth",
                bx + bw - 38.0,
                by + 18.0,
                20.0,
                if self.bluetooth_on { "#000000" } else { "#FFFFFF" },
                alpha,
            );
            draw_text(
                dc,
                "BLUETOOTH",
                &title_left,
                bt_fg,
                bx + 20.0,
                by + 20.0,
                bx + bw - 44.0,
                by + 46.0,
            );
            draw_text(
                dc,
                if self.bluetooth_on {
                    "ACTIVE · READY"
                } else {
                    "OFF"
                },
                &sub_left,
                bt_sub,
                bx + 20.0,
                by + bh - 38.0,
                bx + bw - 16.0,
                by + bh - 16.0,
            );

            // Middle row: 4 circular 1x1 toggles (FOCUS, GAME, WARM, OPT)
            let circles = [
                ("FOCUS", self.focus_on, false),
                ("GAME", self.game_mode, true),
                ("WARM", self.warm_shift, false),
                ("OPT", false, false),
            ];
            for (idx, (label, active, red_dot)) in circles.into_iter().enumerate() {
                let (cx, cy, r) = self.circle_center(idx);
                let cy = cy + slide_y;
                let hovered = self.hovered_zone == Some(4 + idx as u8);
                let fill = if active {
                    &active_brush
                } else if hovered {
                    &inactive_hover_brush
                } else {
                    &inactive_brush
                };
                let fg = if active { &black_brush } else { &white_brush };
                let ell = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                };
                dc.FillEllipse(&ell, fill);
                if hovered {
                    dc.DrawEllipse(
                        &ell,
                        if active { &red_brush } else { &hover_rim_brush },
                        1.4,
                        None,
                    );
                }
                draw_text(
                    dc,
                    label,
                    &circle_fmt,
                    fg,
                    cx - r,
                    cy - 14.0,
                    cx + r,
                    cy + 14.0,
                );
                if active && red_dot {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: cx,
                                y: cy + r - 12.0,
                            },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        &red_brush,
                    );
                }
            }

            // Sliders: 3 thick solid-white fill pill sliders with pixel-perfect Binary-Flip clip!
            let dock_norm = ((self.dock_opacity - DOCK_OPACITY_MIN)
                / (DOCK_OPACITY_MAX - DOCK_OPACITY_MIN))
                .clamp(0.0, 1.0);
            let sliders = [
                (
                    "BRIGHTNESS",
                    "monitor",
                    self.brightness.clamp(0.0, 1.0),
                    (self.brightness * 100.0).round() as i32,
                ),
                (
                    "VOLUME",
                    "volume_high",
                    self.volume.clamp(0.0, 1.0),
                    (self.volume * 100.0).round() as i32,
                ),
                (
                    "DOCK GLASS",
                    "settings",
                    dock_norm,
                    (self.dock_opacity * 100.0).round() as i32,
                ),
            ];
            for (idx, (label, icon_name, norm, pct)) in sliders.into_iter().enumerate() {
                let (sx, sy, sw, sh) = self.slider_rect(idx);
                let sy = sy + slide_y;
                let hovered = self.hovered_zone == Some(8 + idx as u8)
                    || self.active_slider == Some(idx);
                let track_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: sx,
                        top: sy,
                        right: sx + sw,
                        bottom: sy + sh,
                    },
                    radiusX: sh * 0.5,
                    radiusY: sh * 0.5,
                };
                dc.FillRoundedRectangle(
                    &track_rr,
                    if hovered {
                        &inactive_hover_brush
                    } else {
                        &inactive_brush
                    },
                );

                let pct_text = format!("{pct}%");
                let icon_sz = 15.0;
                let icon_x = sx + 16.0;
                let icon_y = sy + (sh - icon_sz) * 0.5;

                // Pass 1: Dark-track white text & white SVG icon
                let _ = svgs.draw_icon_alpha(dc, icon_name, icon_x, icon_y, icon_sz, "#FFFFFF", alpha);
                draw_text(
                    dc,
                    label,
                    &mono_header,
                    &white_brush,
                    sx + 38.0,
                    sy,
                    sx + sw - 72.0,
                    sy + sh,
                );
                draw_text(
                    dc,
                    &pct_text,
                    &slider_right,
                    &white_brush,
                    sx + sw - 80.0,
                    sy,
                    sx + sw - 18.0,
                    sy + sh,
                );

                // Pass 2: Clipped solid-white fill + inverted pure-black text & SVG icon
                if norm > 0.005 {
                    let fill_w = (sw * norm).clamp(0.0, sw);
                    let clip_rect = D2D_RECT_F {
                        left: sx,
                        top: sy,
                        right: sx + fill_w,
                        bottom: sy + sh,
                    };
                    dc.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    let fill_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: sx,
                            top: sy,
                            right: sx + fill_w.max(sh),
                            bottom: sy + sh,
                        },
                        radiusX: sh * 0.5,
                        radiusY: sh * 0.5,
                    };
                    dc.FillRoundedRectangle(&fill_rr, &active_brush);
                    let _ = svgs.draw_icon_alpha(dc, icon_name, icon_x, icon_y, icon_sz, "#000000", alpha);
                    draw_text(
                        dc,
                        label,
                        &mono_header,
                        &black_brush,
                        sx + 38.0,
                        sy,
                        sx + sw - 72.0,
                        sy + sh,
                    );
                    draw_text(
                        dc,
                        &pct_text,
                        &slider_right,
                        &black_brush,
                        sx + sw - 80.0,
                        sy,
                        sx + sw - 18.0,
                        sy + sh,
                    );
                    dc.PopAxisAlignedClip();
                }

                if hovered {
                    dc.DrawRoundedRectangle(&track_rr, &hover_rim_brush, 1.2, None);
                }
            }

            // Bottom row: circular settings.svg and lock.svg buttons via svgs.draw_icon
            for (zone_id, (cx, cy, r), icon_name) in [
                (11u8, self.settings_btn_center(), "settings"),
                (12u8, self.lock_btn_center(), "lock"),
            ] {
                let cy = cy + slide_y;
                let hovered = self.hovered_zone == Some(zone_id);
                let ell = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                };
                dc.FillEllipse(&ell, if hovered { &active_brush } else { &inactive_brush });
                dc.DrawEllipse(
                    &ell,
                    if hovered { &red_brush } else { &rim_brush },
                    if hovered { 1.4 } else { 1.0 },
                    None,
                );
                let icon_size = 24.0;
                let _ = svgs.draw_icon_alpha(
                    dc,
                    icon_name,
                    cx - icon_size * 0.5,
                    cy - icon_size * 0.5,
                    icon_size,
                    if hovered { "#000000" } else { "#FFFFFF" },
                    alpha,
                );
            }

            draw_text(
                dc,
                "NOTHING OS · BENTO",
                &circle_fmt,
                &muted_brush,
                px + PAD + FOOTER_BTN_DIAM + 8.0,
                py + BOTTOM_ROW_OFFSET,
                px + pw - PAD - FOOTER_BTN_DIAM - 8.0,
                py + BOTTOM_ROW_OFFSET + FOOTER_BTN_DIAM,
            );
        }
    }
}

fn point_in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn point_in_circle(x: f32, y: f32, c: (f32, f32, f32)) -> bool {
    let dx = x - c.0;
    let dy = y - c.1;
    dx * dx + dy * dy <= c.2 * c.2
}

unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    fmt: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let rect = D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    };
    ID2D1RenderTarget::DrawText(
        dc,
        &wide,
        fmt,
        &rect,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_center_binary_flip_toggles_and_sliders() {
        let cfg = AppConfig::default();
        let mut cc = ControlCenter::new(1920, &cfg);

        // Closed by default: clicks do nothing until toggled open.
        assert!(!cc.open);
        let (wx, wy, ww, wh) = cc.wifi_rect();
        assert_eq!(
            cc.hit_test_click(wx + ww * 0.5, wy + wh * 0.5),
            ControlAction::None
        );

        // Open and advance spring animation.
        cc.toggle();
        assert!(cc.open);
        for _ in 0..30 {
            cc.step(1.0 / 60.0);
        }
        assert!(cc.anim.value > 0.8);

        // Top-left stacked stadium pills: WI-FI 6 and HOTSPOT binary flip.
        let initial_wifi = cc.wifi_on;
        assert_eq!(
            cc.hit_test_click(wx + ww * 0.5, wy + wh * 0.5),
            ControlAction::ToggleWifi
        );
        assert_eq!(cc.wifi_on, !initial_wifi);

        let (hx, hy, hw, hh) = cc.hotspot_rect();
        assert_eq!(
            cc.hit_test_click(hx + hw * 0.5, hy + hh * 0.5),
            ControlAction::ToggleHotspot
        );
        assert!(cc.hotspot_on);

        // Top-right 2x2 BLUETOOTH card.
        let (bx, by, bw, bh) = cc.bluetooth_rect();
        let initial_bt = cc.bluetooth_on;
        assert_eq!(
            cc.hit_test_click(bx + bw * 0.5, by + bh * 0.5),
            ControlAction::ToggleBluetooth
        );
        assert_eq!(cc.bluetooth_on, !initial_bt);

        // Middle 4 circular 1x1 toggles: FOCUS, GAME, WARM, OPT.
        let (fx, fy, _) = cc.circle_center(0);
        assert_eq!(cc.hit_test_click(fx, fy), ControlAction::ToggleFocus);
        assert!(cc.focus_on);

        let (gx, gy, _) = cc.circle_center(1);
        assert_eq!(cc.hit_test_click(gx, gy), ControlAction::ToggleGameMode);
        assert!(cc.game_mode);

        let (wax, way, _) = cc.circle_center(2);
        assert_eq!(cc.hit_test_click(wax, way), ControlAction::ToggleWarm);
        assert!(cc.warm_shift);

        let (ox, oy, _) = cc.circle_center(3);
        assert_eq!(
            cc.hit_test_click(ox, oy),
            ControlAction::TriggerOptimizer(TweakId::DisableBackgroundApps)
        );

        // Sliders: BRIGHTNESS, VOLUME, DOCK GLASS.
        let (bsx, bsy, bsw, bsh) = cc.slider_rect(0);
        assert_eq!(
            cc.hit_test_click(bsx + bsw * 0.5, bsy + bsh * 0.5),
            ControlAction::None
        );
        assert!((cc.brightness - 0.5).abs() < 1e-3);

        let (vsx, vsy, vsw, vsh) = cc.slider_rect(1);
        assert_eq!(
            cc.hit_test_click(vsx + vsw * 0.25, vsy + vsh * 0.5),
            ControlAction::SetVolume(25)
        );
        assert!((cc.volume - 0.25).abs() < 1e-3);

        // Live drag scrubbing on volume slider updates smoothly until mouse up.
        let (drag_dirty, drag_act) = cc.on_mouse_move(vsx + vsw * 0.75, vsy + vsh * 0.5);
        assert!(drag_dirty);
        assert_eq!(drag_act, ControlAction::SetVolume(75));
        cc.on_mouse_up();
        assert!(cc.active_slider.is_none());

        let (dsx, dsy, dsw, dsh) = cc.slider_rect(2);
        let dock_act = cc.hit_test_click(dsx + dsw * 0.5, dsy + dsh * 0.5);
        match dock_act {
            ControlAction::SetDockOpacity(val) => {
                assert!((val - 0.625).abs() < 1e-3);
                assert!((cc.dock_opacity - val).abs() < f32::EPSILON);
            }
            other => panic!("expected SetDockOpacity, got {other:?}"),
        }

        // Bottom circular buttons: Settings & Lock.
        let (sx, sy, _) = cc.settings_btn_center();
        assert_eq!(cc.hit_test_click(sx, sy), ControlAction::OpenSettings);

        let (lx, ly, _) = cc.lock_btn_center();
        assert_eq!(cc.hit_test_click(lx, ly), ControlAction::LockScreen);
    }
}
