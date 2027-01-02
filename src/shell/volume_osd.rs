//! Nothing Volume OSD Notification (Page 12B: Floating LED Dot-Matrix Capsule, click-through).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT};
use crate::motion::Spring1D;

const OSD_HOLD_SECS: f32 = 1.85;
const OSD_H: f32 = 68.0;

#[derive(Debug, Clone)]
pub struct VolumeOsd {
    pub volume_pct: u8,
    pub muted: bool,
    pub device_label: String,
    pub device_icon: &'static str,
    pub hold_timer: f32,
    pub vis_anim: Spring1D,
    pub level_anim: Spring1D,
    screen_w: u32,
    screen_h: u32,
}

impl VolumeOsd {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self {
            volume_pct: 75,
            muted: false,
            device_label: "AUDIO OUTPUT".to_string(),
            device_icon: "headphones",
            hold_timer: 0.0,
            vis_anim: Spring1D::new(0.0),
            level_anim: Spring1D::new(75.0),
            screen_w,
            screen_h,
        }
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
    }

    pub fn trigger(&mut self, volume_pct: u8, muted: bool, device_icon: &'static str, label: &str) {
        self.volume_pct = volume_pct.min(100);
        self.muted = muted;
        self.device_icon = device_icon;
        self.device_label = if muted {
            "AUDIO MUTED".to_string()
        } else {
            format!("{}  ·  OUTPUT", label.to_uppercase())
        };
        self.hold_timer = OSD_HOLD_SECS;
        self.vis_anim.set_target(1.0);
        self.level_anim
            .set_target(if muted { 0.0 } else { self.volume_pct as f32 });
    }

    pub fn step(&mut self, dt: f32) {
        if self.hold_timer > 0.0 {
            self.hold_timer = (self.hold_timer - dt).max(0.0);
            if self.hold_timer <= 0.0 {
                self.vis_anim.set_target(0.0);
            }
        }
        self.vis_anim.step(dt, 320.0, 28.0);
        self.level_anim.step(dt, 360.0, 30.0);
    }

    pub fn is_active(&self) -> bool {
        self.hold_timer > 0.0 || !self.vis_anim.is_settled() || !self.level_anim.is_settled()
    }

    /// Computes Notch Volume Capsule rect `(x, y, w, h)` anchored directly at Top-Center Notch
    /// (`y = 8.0`) so adjusting volume smoothly pops out the Notch itself. When `avoid_top_center`
    /// is true (NotchPopover already expanded), places cleanly at bottom-center without collision.
    pub fn osd_rect(&self, avoid_top_center: bool) -> (f32, f32, f32, f32) {
        let alpha = self.vis_anim.value.clamp(0.0, 1.0);
        let w = 440.0_f32.min((self.screen_w as f32 - 32.0).max(320.0));
        let x = (self.screen_w as f32 - w) * 0.5;
        let y = if avoid_top_center {
            let base_y = (self.screen_h as f32 - 140.0).max(58.0);
            base_y + (1.0 - alpha) * 20.0
        } else {
            8.0 - (1.0 - alpha) * 22.0
        };
        (x, y, w, OSD_H)
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        avoid_top_center: bool,
    ) {
        let alpha = self.vis_anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (x, y, w, h) = self.osd_rect(avoid_top_center);

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.94 * alpha), None) else {
                return;
            };
            let Ok(border) = dc.CreateSolidColorBrush(
                &hex_color(
                    if self.muted {
                        COLOR_NOTHING_RED
                    } else {
                        0xFFFFFF
                    },
                    if self.muted {
                        0.95 * alpha
                    } else {
                        0.24 * alpha
                    },
                ),
                None,
            ) else {
                return;
            };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else {
                return;
            };
            let Ok(muted_br) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else {
                return;
            };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.16 * alpha), None) else {
                return;
            };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None)
            else {
                return;
            };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: 34.0,
                radiusY: 34.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, if self.muted { 1.6 } else { 1.2 }, None);

            // Left circular icon badge
            let icx = x + 34.0;
            let icy = y + h * 0.5;
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: icx, y: icy },
                    radiusX: 20.0,
                    radiusY: 20.0,
                },
                if self.muted { &red } else { &white },
            );
            let ico_name = if self.muted {
                "volume_mute"
            } else {
                self.device_icon
            };
            let ico_hex = if self.muted { "#FFFFFF" } else { "#000000" };
            svgs.draw_icon_alpha(dc, ico_name, icx - 10.0, icy - 10.0, 20.0, ico_hex, alpha);

            // Device label
            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let lu: Vec<u16> = self.device_label.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &lu,
                    &mfmt,
                    &D2D_RECT_F {
                        left: x + 68.0,
                        top: y + 12.0,
                        right: x + w - 96.0,
                        bottom: y + 28.0,
                    },
                    if self.muted { &red } else { &muted_br },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 20-segment Nothing LED Dot-Matrix bar
            let dots = 20usize;
            let lit_f = (self.level_anim.value.clamp(0.0, 100.0) / 100.0) * dots as f32;
            let lit_cnt = lit_f.round() as usize;
            let bar_left = x + 72.0;
            let bar_w = (w - 172.0).max(120.0);
            let step_x = bar_w / (dots - 1) as f32;
            for i in 0..dots {
                let dx = bar_left + i as f32 * step_x;
                let brush = if self.muted || lit_cnt == 0 {
                    &dim
                } else if i + 1 == lit_cnt {
                    &red
                } else if i < lit_cnt {
                    &white
                } else {
                    &dim
                };
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: dx, y: y + 43.0 },
                        radiusX: 3.4,
                        radiusY: 3.4,
                    },
                    brush,
                );
            }

            // Right NDOT 47 readout
            if let Ok(nfmt) = fonts.format(
                FONT_NDOT,
                if self.muted { 20.0 } else { 24.0 },
                true,
                false,
            ) {
                let _ = nfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let txt = if self.muted {
                    "MUTE".to_string()
                } else {
                    format!("{}%", self.volume_pct)
                };
                let tu: Vec<u16> = txt.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &tu,
                    &nfmt,
                    &D2D_RECT_F {
                        left: x + w - 96.0,
                        top: y + 10.0,
                        right: x + w - 22.0,
                        bottom: y + h - 10.0,
                    },
                    if self.muted { &red } else { &white },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_osd_activates_and_auto_hides() {
        let mut osd = VolumeOsd::new(1920, 1080);
        osd.trigger(80, false, "headphones", "Headset");
        assert!(osd.is_active());
        assert_eq!(osd.volume_pct, 80);
        assert!(!osd.muted);
        assert!(osd.device_label.contains("HEADSET"));
        for _ in 0..180 {
            osd.step(0.02);
        }
        assert_eq!(osd.hold_timer, 0.0);
        assert_eq!(osd.vis_anim.target, 0.0);
    }

    #[test]
    fn volume_osd_mute_and_unmute_transitions() {
        let mut osd = VolumeOsd::new(1920, 1080);
        osd.trigger(64, true, "speaker", "Speakers");
        assert!(osd.muted);
        assert_eq!(osd.level_anim.target, 0.0);
        assert!(osd.device_label.contains("MUTED"));

        osd.trigger(66, false, "speaker", "Speakers");
        assert!(!osd.muted);
        assert_eq!(osd.volume_pct, 66);
        assert_eq!(osd.level_anim.target, 66.0);
        assert!(osd.device_label.contains("SPEAKERS"));
    }

    #[test]
    fn volume_osd_avoids_notch_overlap_when_top_center_occupied() {
        let mut osd = VolumeOsd::new(1920, 1080);
        osd.vis_anim.value = 1.0;

        let (_, top_y, _, top_h) = osd.osd_rect(false);
        assert!((top_y - 8.0).abs() < 0.01);
        assert_eq!(top_h, 68.0);

        let (_, bot_y, _, bot_h) = osd.osd_rect(true);
        // NotchPopover spans y = 52..530; bottom-center OSD sits cleanly below it.
        assert!(bot_y >= 540.0, "expected bottom y >= 540, got {bot_y}");
        assert!((bot_y - (1080.0 - 140.0)).abs() < 0.01);
        assert_eq!(bot_h, 68.0);
    }
}
