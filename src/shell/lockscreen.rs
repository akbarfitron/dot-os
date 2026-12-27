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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockscreenAction {
    None,
    CycleClockStyle,
    OpenNotes,
    OpenGallery,
    Unlock,
}

#[derive(Debug, Clone)]
pub struct LockscreenOverlay {
    pub locked: bool,
    pub clock_style: LockClockStyle,
    pub opacity: Spring1D,
    pub unlock_ripple: DotMatrixRipple,
    pub hovered_zone: LockscreenAction,
}

impl LockscreenOverlay {
    pub fn new(style: LockClockStyle) -> Self {
        Self {
            locked: false,
            clock_style: style,
            opacity: Spring1D::new(0.0),
            unlock_ripple: DotMatrixRipple::new(),
            hovered_zone: LockscreenAction::None,
        }
    }

    pub fn lock(&mut self) {
        self.locked = true;
        self.hovered_zone = LockscreenAction::None;
        self.opacity.set_target(1.0);
    }

    pub fn trigger_unlock(&mut self) {
        self.unlock_ripple.trigger();
        self.hovered_zone = LockscreenAction::None;
        self.opacity.set_target(0.0);
    }

    pub fn cycle_clock_style(&mut self) {
        self.clock_style = match self.clock_style {
            LockClockStyle::EditorialSerif => LockClockStyle::DotMatrix,
            LockClockStyle::DotMatrix => LockClockStyle::Micrographics,
            LockClockStyle::Micrographics => LockClockStyle::EditorialSerif,
        };
    }

    fn date_badge_rect(screen_w: u32) -> (f32, f32, f32, f32) {
        let cx = screen_w as f32 * 0.5;
        let pill_w = 276.0;
        let pill_h = 34.0;
        (cx - pill_w * 0.5, 56.0, pill_w, pill_h)
    }

    fn shortcut_centers(screen_w: u32, screen_h: u32) -> ((f32, f32), (f32, f32)) {
        let sw = screen_w as f32;
        let sh = screen_h as f32;
        let y = (sh - 68.0).max(40.0);
        ((68.0, y), ((sw - 68.0).max(120.0), y))
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, screen_w: u32, screen_h: u32) -> bool {
        let next = if !self.locked {
            LockscreenAction::None
        } else {
            let (bx, by, bw, bh) = Self::date_badge_rect(screen_w);
            let ((nx, ny), (gx, gy)) = Self::shortcut_centers(screen_w, screen_h);
            if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                LockscreenAction::CycleClockStyle
            } else if (x - nx).hypot(y - ny) <= 28.0 {
                LockscreenAction::OpenNotes
            } else if (x - gx).hypot(y - gy) <= 28.0 {
                LockscreenAction::OpenGallery
            } else {
                LockscreenAction::None
            }
        };
        if next != self.hovered_zone {
            self.hovered_zone = next;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32, screen_w: u32, screen_h: u32) -> LockscreenAction {
        if !self.locked {
            return LockscreenAction::None;
        }
        let (bx, by, bw, bh) = Self::date_badge_rect(screen_w);
        if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
            self.cycle_clock_style();
            return LockscreenAction::CycleClockStyle;
        }
        let ((nx, ny), (gx, gy)) = Self::shortcut_centers(screen_w, screen_h);
        if (x - nx).hypot(y - ny) <= 28.0 {
            self.trigger_unlock();
            return LockscreenAction::OpenNotes;
        }
        if (x - gx).hypot(y - gy) <= 28.0 {
            self.trigger_unlock();
            return LockscreenAction::OpenGallery;
        }
        self.trigger_unlock();
        LockscreenAction::Unlock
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

            // Top Micrographics badges: SUN [27] (DEC) 24°C (click cycles clock style)
            if let Ok(badge_fmt) = fonts.format(FONT_MONO, 12.5, true, true) {
                let (bx, by, pill_w, pill_h) = Self::date_badge_rect(screen_w);
                let badge_hovered = self.hovered_zone == LockscreenAction::CycleClockStyle;
                let pill_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: by,
                        right: bx + pill_w,
                        bottom: by + pill_h,
                    },
                    radiusX: 17.0,
                    radiusY: 17.0,
                };
                dc.FillRoundedRectangle(&pill_rr, &badge_brush);
                dc.DrawRoundedRectangle(
                    &pill_rr,
                    if badge_hovered { &red_brush } else { &rim_brush },
                    if badge_hovered { 1.5 } else { 1.0 },
                    None,
                );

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

            // Subtle unlock hint shown cleanly across all 3 clock styles
            if let Ok(micro_fmt) = fonts.format(FONT_MONO, 11.5, false, true) {
                let sub_y = sh * 0.28 + 174.0;
                draw_text(
                    dc,
                    "NOTHING OS  •  KLIK / TEKAN TOMBOL UNTUK BUKA  •  KLIK TANGGAL: GANTI JAM",
                    &micro_fmt,
                    &muted_brush,
                    0.0,
                    sub_y,
                    sw,
                    sub_y + 24.0,
                );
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
            let _ = svgs.draw_icon_alpha(dc, "lock", cx - 10.0, ripple_cy - 10.0, 20.0, "#FFFFFF", a);

            // Bottom-left (notes.svg) & bottom-right (gallery.svg) circular shortcuts
            let ((nx, ny), (gx, gy)) = Self::shortcut_centers(screen_w, screen_h);
            for ((sx, sy), icon_name, action) in [
                ((nx, ny), "notes", LockscreenAction::OpenNotes),
                ((gx, gy), "gallery", LockscreenAction::OpenGallery),
            ] {
                let hovered = self.hovered_zone == action;
                let ell = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: sx, y: sy },
                    radiusX: 26.0,
                    radiusY: 26.0,
                };
                dc.FillEllipse(&ell, if hovered { &white_brush } else { &badge_brush });
                dc.DrawEllipse(
                    &ell,
                    if hovered { &red_brush } else { &rim_brush },
                    if hovered { 1.6 } else { 1.0 },
                    None,
                );
                let _ = svgs.draw_icon_alpha(
                    dc,
                    icon_name,
                    sx - 13.0,
                    sy - 13.0,
                    26.0,
                    if hovered { "#000000" } else { "#FFFFFF" },
                    a,
                );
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

    #[test]
    fn lockscreen_hit_tests_date_badge_and_corner_shortcuts() {
        let mut ls = LockscreenOverlay::new(LockClockStyle::EditorialSerif);
        ls.lock();

        // Top date badge cycles clock style without unlocking.
        assert_eq!(ls.hit_test_click(960.0, 72.0, 1920, 1080), LockscreenAction::CycleClockStyle);
        assert_eq!(ls.clock_style, LockClockStyle::DotMatrix);
        assert!(ls.locked);

        // Bottom-left Notes circle triggers unlock + OpenNotes.
        assert_eq!(ls.hit_test_click(68.0, 1012.0, 1920, 1080), LockscreenAction::OpenNotes);
        assert_eq!(ls.opacity.target, 0.0);

        // Bottom-right Gallery circle triggers unlock + OpenGallery.
        ls.lock();
        assert_eq!(ls.hit_test_click(1852.0, 1012.0, 1920, 1080), LockscreenAction::OpenGallery);
        assert_eq!(ls.opacity.target, 0.0);
    }
}
