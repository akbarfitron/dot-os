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
use crate::motion::Spring1D;

const PILL_Y: f32 = 10.0;
const PILL_H: f32 = 32.0;
const PILL_RADIUS: f32 = 16.0;
const LEFT_PILL_X: f32 = 16.0;
const LEFT_PILL_W: f32 = 380.0;
const CENTER_PILL_W: f32 = 280.0;
const RIGHT_PILL_W: f32 = 360.0;
const RIGHT_PILL_MARGIN: f32 = 16.0;
const HIDE_BTN_W: f32 = 86.0;
const HIDE_BADGE_W: f32 = 46.0;
const NOTIF_ZONE_W: f32 = 108.0;
const CLOCK_ZONE_W: f32 = 96.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuBarAction {
    None,
    OpenStartMenu,
    HideActiveApp,
    ToggleHiddenApps,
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
    pub hidden_count: usize,
    pub game_mode: bool,
}

impl Default for MenuBarState {
    fn default() -> Self {
        Self {
            time_text: "12:00".to_string(),
            now_playing: None,
            audio_icon: "headphones",
            unread_notifs: 0,
            hidden_count: 0,
            game_mode: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SplitMenuBar {
    pub screen_w: u32,
    pub bar_h: u32,
    pub visibility: Spring1D,
    pub hovered_zone: MenuBarAction,
}

impl SplitMenuBar {
    pub fn new(screen_w: u32) -> Self {
        Self {
            screen_w,
            bar_h: 52,
            visibility: Spring1D::new(0.0),
            hovered_zone: MenuBarAction::None,
        }
    }

    pub fn set_screen_size(&mut self, screen_w: u32) {
        self.screen_w = screen_w;
    }

    /// Computes responsive `(left_w, center_w, right_w)` so the 3 pills NEVER overlap on narrow screens.
    fn pill_widths(&self) -> (f32, f32, f32) {
        let sw = self.screen_w as f32;
        if sw >= 1100.0 {
            return (LEFT_PILL_W, CENTER_PILL_W, RIGHT_PILL_W);
        }
        let usable = (sw - RIGHT_PILL_MARGIN * 2.0 - 24.0).max(540.0);
        let scale = (usable / (LEFT_PILL_W + CENTER_PILL_W + RIGHT_PILL_W)).clamp(0.55, 1.0);
        (
            (LEFT_PILL_W * scale).floor(),
            (CENTER_PILL_W * scale).floor(),
            (RIGHT_PILL_W * scale).floor(),
        )
    }

    /// Updates hovered menu bar zone and returns `true` if hover visual state changed.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let next = if self.is_visible() {
            self.hit_test(x, y)
        } else {
            MenuBarAction::None
        };
        if next != self.hovered_zone {
            self.hovered_zone = next;
            true
        } else {
            false
        }
    }

    /// Auto-hides the top Menu Bar completely until the mouse hovers the top edge (`y <= 6px`),
    /// staying visible while cursor remains in the top zone (`y <= 56px`) or a popover is open.
    pub fn step_hover(
        &mut self,
        dt: f32,
        cursor: Option<(f32, f32)>,
        force_visible: bool,
        fullscreen_game: bool,
    ) {
        let was_visible = self.visibility.target > 0.5;
        let near_top = cursor
            .map(|(_, cy)| if was_visible { cy <= 56.0 } else { cy <= 6.0 })
            .unwrap_or(false);
        let target = if !fullscreen_game && (force_visible || near_top) {
            1.0
        } else {
            0.0
        };
        self.visibility.set_target(target);
        self.visibility.step(dt, 260.0, 26.0);
    }

    pub fn is_visible(&self) -> bool {
        self.visibility.value > 0.04
    }

    fn y_offset(&self) -> f32 {
        -(1.0 - self.visibility.value.clamp(0.0, 1.0)) * 54.0
    }

    pub fn left_pill_rect(&self) -> (f32, f32, f32, f32) {
        let (lw, _, _) = self.pill_widths();
        (LEFT_PILL_X, PILL_Y, lw, PILL_H)
    }

    pub fn center_pill_rect(&self) -> (f32, f32, f32, f32) {
        let (lw, cw, rw) = self.pill_widths();
        let min_x = LEFT_PILL_X + lw + 12.0;
        let max_x = ((self.screen_w as f32) - RIGHT_PILL_MARGIN - rw - 12.0 - cw).max(min_x);
        let ideal = ((self.screen_w as f32) - cw) * 0.5;
        (ideal.clamp(min_x, max_x), PILL_Y, cw, PILL_H)
    }

    pub fn right_pill_rect(&self) -> (f32, f32, f32, f32) {
        let (_, _, rw) = self.pill_widths();
        let x = (self.screen_w as f32) - (rw + RIGHT_PILL_MARGIN);
        (x.max(LEFT_PILL_X), PILL_Y, rw, PILL_H)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> MenuBarAction {
        let (rx, ry, rw, rh) = self.right_pill_rect();
        if point_in_rect(x, y, rx, ry, rw, rh) {
            let scale = rw / RIGHT_PILL_W;
            let notif_w = NOTIF_ZONE_W * scale;
            let clock_w = CLOCK_ZONE_W * scale;
            if x < rx + notif_w {
                return MenuBarAction::ToggleNotifications;
            }
            if x >= rx + rw - clock_w {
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
            let scale = lw / LEFT_PILL_W;
            let badge_w = (HIDE_BADGE_W * scale).max(34.0);
            let hide_w = (HIDE_BTN_W * scale).max(58.0);
            if x >= lx + lw - badge_w - 6.0 {
                return MenuBarAction::ToggleHiddenApps;
            }
            if x >= lx + lw - badge_w - hide_w - 10.0 {
                return MenuBarAction::HideActiveApp;
            }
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
        let vis = self.visibility.value.clamp(0.0, 1.0);
        if vis <= 0.02 {
            return;
        }
        let dy = self.y_offset();
        let pill_fill_color = hex_color(0x0D0D10, (0xD0 as f32 / 255.0) * vis);
        let pill_hover_color = hex_color(0x181820, (0xE0 as f32 / 255.0) * vis);
        let pill_stroke_color = hex_color(0xFFFFFF, (0x20 as f32 / 255.0) * vis);
        let pill_hover_stroke = hex_color(0xFFFFFF, 0.42 * vis);
        let red_color = hex_color(COLOR_NOTHING_RED, vis);
        let white_color = hex_color(0xFFFFFF, vis);
        let muted_color = hex_color(0xFFFFFF, 0.72 * vis);
        let subtle_bg = hex_color(COLOR_SURFACE, 0.9 * vis);
        let black_color = hex_color(0x000000, vis);

        unsafe {
            let Ok(pill_brush) = dc.CreateSolidColorBrush(&pill_fill_color, None) else {
                return;
            };
            let Ok(pill_hover_brush) = dc.CreateSolidColorBrush(&pill_hover_color, None) else {
                return;
            };
            let Ok(stroke_brush) = dc.CreateSolidColorBrush(&pill_stroke_color, None) else {
                return;
            };
            let Ok(hover_stroke_brush) = dc.CreateSolidColorBrush(&pill_hover_stroke, None) else {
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

            // 1. Left Pill: red dot + NOTHING (R) + APPS + [HIDE APP] + [count] badge
            let (lx, ly_raw, lw, lh) = self.left_pill_rect();
            let ly = ly_raw + dy;
            let left_scale = lw / LEFT_PILL_W;
            let left_hovered = matches!(
                self.hovered_zone,
                MenuBarAction::OpenStartMenu
                    | MenuBarAction::HideActiveApp
                    | MenuBarAction::ToggleHiddenApps
            );
            draw_pill(
                dc,
                lx,
                ly,
                lw,
                lh,
                PILL_RADIUS,
                if left_hovered { &pill_hover_brush } else { &pill_brush },
                if left_hovered { &hover_stroke_brush } else { &stroke_brush },
            );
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
            let badge_w = (HIDE_BADGE_W * left_scale).max(34.0);
            let hide_w = (HIDE_BTN_W * left_scale).max(58.0);
            let badge_x = lx + lw - badge_w - 5.0;
            let hide_x = badge_x - hide_w - 4.0;

            let brand_right = (lx + 144.0).min(hide_x - 6.0);
            draw_text(
                dc,
                "NOTHING (R)",
                &ndot_fmt,
                &white_brush,
                lx + 28.0,
                ly,
                brand_right,
                ly + lh,
            );
            if hide_x > lx + 205.0 {
                draw_text(
                    dc,
                    "APPS",
                    &mono_left,
                    &muted_brush,
                    lx + 148.0,
                    ly,
                    hide_x - 6.0,
                    ly + lh,
                );
            }

            // [^ TRAY] Background Tray Apps button (replaces Windows Taskbar ^ Show Hidden Icons)
            let hide_hovered = self.hovered_zone == MenuBarAction::HideActiveApp;
            let hide_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: hide_x,
                    top: ly + 5.0,
                    right: hide_x + hide_w,
                    bottom: ly + 27.0,
                },
                radiusX: 11.0,
                radiusY: 11.0,
            };
            dc.FillRoundedRectangle(
                &hide_rr,
                if hide_hovered { &white_brush } else { &subtle_brush },
            );
            let _ = svgs.draw_icon_alpha(
                dc,
                "chevron_up",
                hide_rr.rect.left + 8.0,
                hide_rr.rect.top + 4.0,
                14.0,
                if hide_hovered { "#000000" } else { "#FFFFFF" },
                vis,
            );
            draw_text(
                dc,
                "TRAY",
                &mono_center,
                if hide_hovered { &black_brush } else { &white_brush },
                hide_rr.rect.left + 18.0,
                hide_rr.rect.top,
                hide_rr.rect.right - 4.0,
                hide_rr.rect.bottom,
            );

            // Hidden apps count badge pill (Nothing Red when > 0, opens HiddenAppsOverlay)
            let hbadge_hovered = self.hovered_zone == MenuBarAction::ToggleHiddenApps;
            let hbadge_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: badge_x,
                    top: ly + 5.0,
                    right: badge_x + badge_w,
                    bottom: ly + 27.0,
                },
                radiusX: 11.0,
                radiusY: 11.0,
            };
            let hbadge_fill = if state.hidden_count > 0 {
                &red_brush
            } else if hbadge_hovered {
                &pill_hover_brush
            } else {
                &subtle_brush
            };
            dc.FillRoundedRectangle(&hbadge_rr, hbadge_fill);
            let hidden_lbl = format!("{}", state.hidden_count);
            draw_text(
                dc,
                &hidden_lbl,
                &mono_center,
                if state.hidden_count > 0 || hbadge_hovered {
                    &white_brush
                } else {
                    &muted_brush
                },
                hbadge_rr.rect.left,
                hbadge_rr.rect.top,
                hbadge_rr.rect.right,
                hbadge_rr.rect.bottom,
            );

            // 2. Center Pill: red live dot + audio icon + now_playing or NOTHING DESKTOP · READY
            let (cx, cy_raw, cw, ch) = self.center_pill_rect();
            let cy = cy_raw + dy;
            let center_hovered = self.hovered_zone == MenuBarAction::ToggleNotch;
            let center_stroke = if state.game_mode {
                &red_brush
            } else if center_hovered {
                &hover_stroke_brush
            } else {
                &stroke_brush
            };
            draw_pill(
                dc,
                cx,
                cy,
                cw,
                ch,
                PILL_RADIUS,
                if center_hovered { &pill_hover_brush } else { &pill_brush },
                center_stroke,
            );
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
            let icon_drawn = svgs.draw_icon_alpha(
                dc,
                state.audio_icon,
                cx + 28.0,
                cy + (ch - 14.0) * 0.5,
                14.0,
                "#FFFFFF",
                vis,
            );
            let text_left = if icon_drawn { cx + 48.0 } else { cx + 28.0 };
            draw_text(
                dc,
                center_label,
                &mono_center,
                &white_brush,
                text_left,
                cy,
                cx + cw - 16.0,
                cy + ch,
            );

            // 3. Right Pill: unread notif badge + WIFI · VOL + white inverted clock pill
            let (rx, ry_raw, rw, rh) = self.right_pill_rect();
            let ry = ry_raw + dy;
            let right_scale = rw / RIGHT_PILL_W;
            let right_hovered = matches!(
                self.hovered_zone,
                MenuBarAction::ToggleNotifications
                    | MenuBarAction::ToggleControlCenter
                    | MenuBarAction::ToggleClockPopover
            );
            draw_pill(
                dc,
                rx,
                ry,
                rw,
                rh,
                PILL_RADIUS,
                if right_hovered { &pill_hover_brush } else { &pill_brush },
                if right_hovered { &hover_stroke_brush } else { &stroke_brush },
            );

            // Unread notifications badge
            let badge_x = rx + 6.0;
            let badge_y = ry + 5.0;
            let badge_w = (96.0 * right_scale).max(58.0);
            let badge_h = 22.0;
            let badge_fill = if state.unread_notifs > 0 {
                &red_brush
            } else if self.hovered_zone == MenuBarAction::ToggleNotifications {
                &pill_hover_brush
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
            let notif_text_brush = if state.unread_notifs > 0
                || self.hovered_zone == MenuBarAction::ToggleNotifications
            {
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

            // White inverted clock pill (clicking toggles separated Clock & Calendar popover)
            let clock_w = (92.0 * right_scale).max(62.0);
            let clock_h = 24.0;
            let clock_x = rx + rw - clock_w - 4.0;
            let clock_y = ry + (rh - clock_h) * 0.5;

            // WIFI · VOL quick status
            let cc_brush = if self.hovered_zone == MenuBarAction::ToggleControlCenter {
                &white_brush
            } else {
                &muted_brush
            };
            draw_text(
                dc,
                "WIFI · VOL",
                &mono_center,
                cc_brush,
                badge_x + badge_w + 4.0,
                ry,
                clock_x - 4.0,
                ry + rh,
            );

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
            if self.hovered_zone == MenuBarAction::ToggleClockPopover {
                dc.DrawRoundedRectangle(&clock_rr, &red_brush, 1.4, None);
            }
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

        // Clicking left pill opens Nothing Start Menu; HIDE APP hides active app; badge opens hidden popover.
        let (lx, ly, lw, lh) = bar.left_pill_rect();
        assert_eq!(
            bar.hit_test(lx + 60.0, ly + lh * 0.5),
            MenuBarAction::OpenStartMenu
        );
        assert_eq!(
            bar.hit_test(lx + lw - 80.0, ly + lh * 0.5),
            MenuBarAction::HideActiveApp
        );
        assert_eq!(
            bar.hit_test(lx + lw - 20.0, ly + lh * 0.5),
            MenuBarAction::ToggleHiddenApps
        );
        assert_eq!(bar.hit_test(500.0, 26.0), MenuBarAction::None);
    }

    #[test]
    fn menubar_scales_pills_without_overlap_on_narrow_screens() {
        for width in [800u32, 960, 1024, 1280] {
            let bar = SplitMenuBar::new(width);
            let (lx, _, lw, _) = bar.left_pill_rect();
            let (cx, _, cw, _) = bar.center_pill_rect();
            let (rx, _, rw, _) = bar.right_pill_rect();
            assert!(
                lx + lw + 8.0 <= cx,
                "left [{lx}..{}] overlaps center [{cx}..{}] at w={width}",
                lx + lw,
                cx + cw
            );
            assert!(
                cx + cw + 8.0 <= rx,
                "center [{cx}..{}] overlaps right [{rx}..{}] at w={width}",
                cx + cw,
                rx + rw
            );
            assert!(rx + rw <= width as f32 - 8.0);
        }
    }
}
