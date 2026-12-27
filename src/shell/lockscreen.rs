//! Nothing OS Lockscreen Overlay (`Ctrl+Alt+L`) with clock styles and dot-matrix unlock ripple.

use std::f32::consts::TAU;

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL};

use crate::config::{LockClockStyle, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SERIF};
use crate::motion::{DotMatrixRipple, Spring1D};

#[derive(Debug, Clone)]
pub struct LockscreenOverlay {
    pub locked: bool,
    pub clock_style: LockClockStyle,
    pub opacity: Spring1D,
    pub unlock_ripple: DotMatrixRipple,
}

impl LockscreenOverlay {
    pub fn new(style: LockClockStyle) -> Self {
        Self {
            locked: false,
            clock_style: style,
            opacity: Spring1D::new(0.0),
            unlock_ripple: DotMatrixRipple::new(),
        }
    }

    pub fn lock(&mut self) {
        self.locked = true;
        self.opacity.set_target(1.0);
    }

    pub fn trigger_unlock(&mut self) {
        self.unlock_ripple.trigger();
        self.opacity.set_target(0.0);
    }

    pub fn cycle_clock_style(&mut self) {
        self.clock_style = match self.clock_style {
            LockClockStyle::EditorialSerif => LockClockStyle::DotMatrix,
            LockClockStyle::DotMatrix => LockClockStyle::Micrographics,
            LockClockStyle::Micrographics => LockClockStyle::EditorialSerif,
        };
    }

    pub fn step(&mut self, dt: f32) {
        self.opacity.step(dt, 180.0, 22.0);
        self.unlock_ripple.step(dt);
        if self.opacity.target == 0.0 && self.opacity.is_settled() {
            self.locked = false;
        }
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        screen_w: u32,
        screen_h: u32,
        time_hm: &str,
        date_line: &str,
    ) {
        let alpha = self.opacity.value.clamp(0.0, 1.0);
        if !self.locked && alpha <= 0.005 {
            return;
        }
        let a = if self.locked { alpha.max(0.05) } else { alpha };

        let sw = screen_w as f32;
        let sh = screen_h as f32;
        let cx = sw * 0.5;

        let bg_color = hex_color(0x040406, a);
        let grid_dot_color = rgba_f(255, 255, 255, 0.055 * a);
        let badge_bg = rgba_f(20, 20, 24, 0.92 * a);
        let badge_rim = rgba_f(255, 255, 255, 0.16 * a);
        let white = hex_color(0xFFFFFF, a);
        let muted = hex_color(0xFFFFFF, 0.65 * a);
        let red = hex_color(COLOR_NOTHING_RED, a);

        unsafe {
            let Ok(bg_brush) = dc.CreateSolidColorBrush(&bg_color, None) else {
                return;
            };
            let Ok(grid_brush) = dc.CreateSolidColorBrush(&grid_dot_color, None) else {
                return;
            };
            let Ok(badge_brush) = dc.CreateSolidColorBrush(&badge_bg, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&badge_rim, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red, None) else {
                return;
            };

            // Fullscreen #040406 canvas
            let full_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: sw,
                bottom: sh,
            };
            dc.FillRectangle(&full_rect, &bg_brush);

            // Subtle dot-grid background
            let step = 36.0;
            let mut y = 18.0;
            while y < sh {
                let mut x = 18.0;
                while x < sw {
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x, y },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    };
                    dc.FillEllipse(&dot, &grid_brush);
                    x += step;
                }
                y += step;
            }

            // Top Micrographics badges: SUN [27] (DEC) 24°C
            if let Ok(badge_fmt) = fonts.format(FONT_MONO, 12.5, true, true) {
                let pill_w = 276.0;
                let pill_h = 34.0;
                let pill_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - pill_w * 0.5,
                        top: 56.0,
                        right: cx + pill_w * 0.5,
                        bottom: 56.0 + pill_h,
                    },
                    radiusX: 17.0,
                    radiusY: 17.0,
                };
                dc.FillRoundedRectangle(&pill_rr, &badge_brush);
                dc.DrawRoundedRectangle(&pill_rr, &rim_brush, 1.0, None);

                let red_dot = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: pill_rr.rect.left + 16.0,
                        y: pill_rr.rect.top + pill_h * 0.5,
                    },
                    radiusX: 3.5,
                    radiusY: 3.5,
                };
                dc.FillEllipse(&red_dot, &red_brush);

                let badge_text = if date_line.trim().is_empty() {
                    "SUN [27] (DEC) 24°C"
                } else {
                    date_line
                };
                draw_text(
                    dc,
                    badge_text,
                    &badge_fmt,
                    &white_brush,
                    pill_rr.rect.left + 24.0,
                    pill_rr.rect.top,
                    pill_rr.rect.right - 12.0,
                    pill_rr.rect.bottom,
                );
            }

            // Giant centered clock using Newsreader (EditorialSerif) or NDOT 47 (DotMatrix / Micrographics)
            let (clock_family, clock_size) = match self.clock_style {
                LockClockStyle::EditorialSerif => (FONT_SERIF, 136.0),
                LockClockStyle::DotMatrix => (FONT_NDOT, 124.0),
                LockClockStyle::Micrographics => (FONT_NDOT, 108.0),
            };
            if let Ok(clock_fmt) = fonts.format(clock_family, clock_size, false, true) {
                let clock_top = sh * 0.28;
                draw_text(
                    dc,
                    time_hm,
                    &clock_fmt,
                    &white_brush,
                    0.0,
                    clock_top,
                    sw,
                    clock_top + 168.0,
                );
            }

            if self.clock_style == LockClockStyle::Micrographics {
                if let Ok(micro_fmt) = fonts.format(FONT_MONO, 12.0, false, true) {
                    let sub_y = sh * 0.28 + 170.0;
                    draw_text(
                        dc,
                        "NOTHING OS  •  PRESS ANY KEY TO UNLOCK",
                        &micro_fmt,
                        &muted_brush,
                        0.0,
                        sub_y,
                        sw,
                        sub_y + 24.0,
                    );
                }
            }

            // Animated dot-ripple ring at bottom center
            let ripple_cy = (sh - 110.0).max(sh * 0.65);
            let max_r = 56.0;
            for ring in 1..=4 {
                let norm_dist = ring as f32 / 4.0;
                let radius = norm_dist * max_r;
                let dots_in_ring = ring * 8;
                let wave = self.unlock_ripple.dot_alpha(norm_dist);
                let dot_a = ((0.16 + wave * 0.84) * a).clamp(0.0, 1.0);
                let dot_col = if wave > 0.25 {
                    hex_color(COLOR_NOTHING_RED, dot_a)
                } else {
                    rgba_f(255, 255, 255, dot_a)
                };
                if let Ok(ring_brush) = dc.CreateSolidColorBrush(&dot_col, None) {
                    for i in 0..dots_in_ring {
                        let angle = TAU * (i as f32 / dots_in_ring as f32);
                        let dx = cx + radius * angle.cos();
                        let dy = ripple_cy + radius * angle.sin();
                        let dot_r = 1.6 + wave * 1.4;
                        let ell = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: dx, y: dy },
                            radiusX: dot_r,
                            radiusY: dot_r,
                        };
                        dc.FillEllipse(&ell, &ring_brush);
                    }
                }
            }
            let _ = svgs.draw_icon(dc, "lock", cx - 10.0, ripple_cy - 10.0, 20.0, "#FFFFFF");

            // Bottom-left (notes.svg) & bottom-right (gallery.svg) circular shortcuts
            let shortcut_y = (sh - 68.0).max(40.0);
            for (sx, icon_name) in [(68.0, "notes"), ((sw - 68.0).max(120.0), "gallery")] {
                let ell = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: sx,
                        y: shortcut_y,
                    },
                    radiusX: 26.0,
                    radiusY: 26.0,
                };
                dc.FillEllipse(&ell, &badge_brush);
                dc.DrawEllipse(&ell, &rim_brush, 1.0, None);
                let _ = svgs.draw_icon(dc, icon_name, sx - 13.0, shortcut_y - 13.0, 26.0, "#FFFFFF");
            }
        }
    }
}

unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    format: &IDWriteTextFormat,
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
        format,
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
    fn lockscreen_cycles_clocks_and_unlocks_with_ripple() {
        let mut ls = LockscreenOverlay::new(LockClockStyle::EditorialSerif);
        assert!(!ls.locked);

        ls.cycle_clock_style();
        assert_eq!(ls.clock_style, LockClockStyle::DotMatrix);
        ls.cycle_clock_style();
        assert_eq!(ls.clock_style, LockClockStyle::Micrographics);
        ls.cycle_clock_style();
        assert_eq!(ls.clock_style, LockClockStyle::EditorialSerif);

        ls.lock();
        assert!(ls.locked);
        assert_eq!(ls.opacity.target, 1.0);
        for _ in 0..120 {
            ls.step(1.0 / 60.0);
        }
        assert!(ls.locked);
        assert!((ls.opacity.value - 1.0).abs() < 0.01);

        ls.trigger_unlock();
        assert!(ls.unlock_ripple.active);
        assert_eq!(ls.opacity.target, 0.0);

        for _ in 0..180 {
            ls.step(1.0 / 60.0);
        }
        assert!(!ls.locked);
        assert!(!ls.unlock_ripple.active);
        assert_eq!(ls.opacity.value, 0.0);
    }
}
