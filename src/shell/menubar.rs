//! Split 3-Pill Nothing OS Menu Bar (`NOTHING (R)` / live status / notifications + Control Center).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};

use crate::config::{COLOR_NOTHING_RED, COLOR_SURFACE};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT};

const PILL_Y: f32 = 10.0;
const PILL_H: f32 = 32.0;
const PILL_RADIUS: f32 = 16.0;
const LEFT_PILL_X: f32 = 16.0;
const LEFT_PILL_W: f32 = 340.0;
const CENTER_PILL_W: f32 = 280.0;
const RIGHT_PILL_W: f32 = 360.0;
const RIGHT_PILL_MARGIN: f32 = 16.0;
const NOTIF_ZONE_W: f32 = 108.0;
const CLOCK_ZONE_W: f32 = 96.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuBarAction {
    None,
    OpenStartMenu,
    ToggleNotch,
    ToggleControlCenter,
    ToggleClockPopover,
    ToggleNotifications,
    OpenSpotlight,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuBarState {
    pub time_text: String,
    pub now_playing: Option<String>,
    pub audio_icon: &'static str,
    pub unread_notifs: usize,
    pub game_mode: bool,
}

impl Default for MenuBarState {
    fn default() -> Self {
        Self {
            time_text: "12:00".to_string(),
            now_playing: None,
            audio_icon: "headphones",
            unread_notifs: 0,
            game_mode: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SplitMenuBar {
    pub screen_w: u32,
    pub bar_h: u32,
}

impl SplitMenuBar {
    pub fn new(screen_w: u32) -> Self {
        Self {
            screen_w,
            bar_h: 52,
        }
    }

    pub fn left_pill_rect(&self) -> (f32, f32, f32, f32) {
        (LEFT_PILL_X, PILL_Y, LEFT_PILL_W, PILL_H)
    }

    pub fn center_pill_rect(&self) -> (f32, f32, f32, f32) {
        let x = ((self.screen_w as f32) - CENTER_PILL_W) * 0.5;
        (x.max(LEFT_PILL_X), PILL_Y, CENTER_PILL_W, PILL_H)
    }

    pub fn right_pill_rect(&self) -> (f32, f32, f32, f32) {
        let x = (self.screen_w as f32) - (RIGHT_PILL_W + RIGHT_PILL_MARGIN);
        (x.max(LEFT_PILL_X), PILL_Y, RIGHT_PILL_W, PILL_H)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> MenuBarAction {
        let (rx, ry, rw, rh) = self.right_pill_rect();
        if point_in_rect(x, y, rx, ry, rw, rh) {
            if x < rx + NOTIF_ZONE_W {
                return MenuBarAction::ToggleNotifications;
            }
            if x >= rx + rw - CLOCK_ZONE_W {
                return MenuBarAction::ToggleClockPopover;
            }
            return MenuBarAction::ToggleControlCenter;
        }

        let (cx, cy, cw, ch) = self.center_pill_rect();
        if point_in_rect(x, y, cx, cy, cw, ch) {
            return MenuBarAction::ToggleNotch;
        }

        let (lx, ly, lw, lh) = self.left_pill_rect();
        if point_in_rect(x, y, lx, ly, lw, lh) {
            return MenuBarAction::OpenStartMenu;
        }

        MenuBarAction::None
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        state: &MenuBarState,
    ) {
        let pill_fill_color = hex_color(0x0D0D10, 0xD0 as f32 / 255.0);
        let pill_stroke_color = hex_color(0xFFFFFF, 0x20 as f32 / 255.0);
        let red_color = hex_color(COLOR_NOTHING_RED, 1.0);
        let white_color = hex_color(0xFFFFFF, 1.0);
        let muted_color = hex_color(0xFFFFFF, 0.72);
        let subtle_bg = hex_color(COLOR_SURFACE, 0.9);
        let black_color = hex_color(0x000000, 1.0);

        unsafe {
            let Ok(pill_brush) = dc.CreateSolidColorBrush(&pill_fill_color, None) else {
                return;
            };
            let Ok(stroke_brush) = dc.CreateSolidColorBrush(&pill_stroke_color, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red_color, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_color, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted_color, None) else {
                return;
            };
            let Ok(subtle_brush) = dc.CreateSolidColorBrush(&subtle_bg, None) else {
                return;
            };
            let Ok(black_brush) = dc.CreateSolidColorBrush(&black_color, None) else {
                return;
            };

            let Ok(ndot_fmt) = fonts.format(FONT_NDOT, 11.5, true, false) else {
                return;
            };
            let _ = ndot_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(mono_left) = fonts.format(FONT_MONO, 10.5, false, false) else {
                return;
            };
            let _ = mono_left.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(mono_center) = fonts.format(FONT_MONO, 10.5, false, true) else {
                return;
            };
            let Ok(clock_fmt) = fonts.format(FONT_MONO, 11.0, true, true) else {
                return;
            };

            // 1. Left Pill: red dot + NOTHING (R) + BERANDA · WIDGET · APPS
            let (lx, ly, lw, lh) = self.left_pill_rect();
            draw_pill(dc, lx, ly, lw, lh, PILL_RADIUS, &pill_brush, &stroke_brush);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: lx + 16.0,
                        y: ly + lh * 0.5,
                    },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &red_brush,
            );
            draw_text(
                dc,
                "NOTHING (R)",
                &ndot_fmt,
                &white_brush,
                lx + 28.0,
                ly,
                lx + 148.0,
                ly + lh,
            );
            draw_text(
                dc,
                "BERANDA · WIDGET · APPS",
                &mono_left,
                &muted_brush,
                lx + 150.0,
                ly,
                lx + lw - 12.0,
                ly + lh,
            );

            // 2. Center Pill: red live dot + now_playing or NOTHING DESKTOP · READY
            let (cx, cy, cw, ch) = self.center_pill_rect();
            let center_stroke = if state.game_mode {
                &red_brush
            } else {
                &stroke_brush
            };
            draw_pill(dc, cx, cy, cw, ch, PILL_RADIUS, &pill_brush, center_stroke);
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx + 16.0,
                        y: cy + ch * 0.5,
                    },
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                &red_brush,
            );
            let center_label = state
                .now_playing
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("NOTHING DESKTOP · READY");
            let icon_drawn = svgs.draw_icon(
                dc,
                state.audio_icon,
                cx + 28.0,
                cy + (ch - 15.0) * 0.5,
                15.0,
                "#FFFFFF",
            );
            let text_left = if icon_drawn { cx + 48.0 } else { cx + 26.0 };
            draw_text(
                dc,
                center_label,
                &mono_center,
                &white_brush,
                text_left,
                cy,
                cx + cw - 12.0,
                cy + ch,
            );

            // 3. Right Pill: unread notif badge + WIFI · VOL + white inverted clock pill
            let (rx, ry, rw, rh) = self.right_pill_rect();
            draw_pill(dc, rx, ry, rw, rh, PILL_RADIUS, &pill_brush, &stroke_brush);

            // Unread notifications badge
            let badge_x = rx + 8.0;
            let badge_y = ry + 5.0;
            let badge_w = 96.0;
            let badge_h = 22.0;
            let badge_fill = if state.unread_notifs > 0 {
                &red_brush
            } else {
                &subtle_brush
            };
            let badge_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: badge_x,
                    top: badge_y,
                    right: badge_x + badge_w,
                    bottom: badge_y + badge_h,
                },
                radiusX: 11.0,
                radiusY: 11.0,
            };
            dc.FillRoundedRectangle(&badge_rr, badge_fill);
            let notif_label = if state.unread_notifs > 0 {
                format!("{} NOTIF", state.unread_notifs)
            } else {
                "0 NOTIF".to_string()
            };
            let notif_text_brush = if state.unread_notifs > 0 {
                &white_brush
            } else {
                &muted_brush
            };
            draw_text(
                dc,
                &notif_label,
                &mono_center,
                notif_text_brush,
                badge_x,
                badge_y,
                badge_x + badge_w,
                badge_y + badge_h,
            );

            // WIFI · VOL quick status
            draw_text(
                dc,
                "WIFI · VOL",
                &mono_center,
                &muted_brush,
                rx + NOTIF_ZONE_W,
                ry,
                rx + rw - 102.0,
                ry + rh,
            );

            // White inverted clock pill (clicking toggles separated Clock & Calendar popover)
            let clock_w = 92.0;
            let clock_h = 24.0;
            let clock_x = rx + rw - clock_w - 4.0;
            let clock_y = ry + (rh - clock_h) * 0.5;
            let clock_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: clock_x,
                    top: clock_y,
                    right: clock_x + clock_w,
                    bottom: clock_y + clock_h,
                },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&clock_rr, &white_brush);
            let time_str = if state.time_text.is_empty() {
                "00:00"
            } else {
                state.time_text.as_str()
            };
            draw_text(
                dc,
                time_str,
                &clock_fmt,
                &black_brush,
                clock_x,
                clock_y,
                clock_x + clock_w,
                clock_y + clock_h,
            );
        }
    }
}

fn point_in_rect(x: f32, y: f32, rx: f32, ry: f32, rw: f32, rh: f32) -> bool {
    x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
}

unsafe fn draw_pill(
    dc: &ID2D1DeviceContext5,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    fill: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    stroke: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: radius,
        radiusY: radius,
    };
    dc.FillRoundedRectangle(&rr, fill);
    dc.DrawRoundedRectangle(&rr, stroke, 1.0, None);
}

unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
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
    fn menubar_hit_tests_control_center_and_notifications() {
        let bar = SplitMenuBar::new(1920);
        let (rx, ry, rw, rh) = bar.right_pill_rect();
        assert_eq!(rx, 1920.0 - 376.0);
        assert_eq!(rw, 360.0);

        // Clicking unread notif badge on left side of right pill toggles Notifications.
        assert_eq!(
            bar.hit_test(rx + 40.0, ry + rh * 0.5),
            MenuBarAction::ToggleNotifications
        );

        // Clicking WIFI · VOL toggles Control Center; white clock pill toggles ClockPopover.
        assert_eq!(
            bar.hit_test(rx + 180.0, ry + rh * 0.5),
            MenuBarAction::ToggleControlCenter
        );
        assert_eq!(
            bar.hit_test(rx + rw - 30.0, ry + rh * 0.5),
            MenuBarAction::ToggleClockPopover
        );

        // Clicking center notch toggles NotchPopover.
        let (cx, cy, cw, ch) = bar.center_pill_rect();
        assert_eq!(
            bar.hit_test(cx + cw * 0.5, cy + ch * 0.5),
            MenuBarAction::ToggleNotch
        );

        // Clicking left pill opens Nothing Start Menu; empty gap between pills returns None.
        let (lx, ly, _, lh) = bar.left_pill_rect();
        assert_eq!(
            bar.hit_test(lx + 60.0, ly + lh * 0.5),
            MenuBarAction::OpenStartMenu
        );
        assert_eq!(bar.hit_test(500.0, 26.0), MenuBarAction::None);
    }
}
