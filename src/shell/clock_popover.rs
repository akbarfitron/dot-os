//! Separated Clock & Calendar Agenda Popover (opened by clicking the Clock pill — NOT Control Center).

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use crate::config::{COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;

#[derive(Debug, Clone)]
pub struct ClockPopover {
    pub open: bool,
    pub anim: Spring1D,
    pub hovered_demo_wa: bool,
    screen_w: u32,
}

impl ClockPopover {
    pub fn new(screen_w: u32) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            hovered_demo_wa: false,
            screen_w,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.hovered_demo_wa = false;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_demo_wa = false;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let next = self.hit_test_demo_wa(x, y);
        if next != self.hovered_demo_wa {
            self.hovered_demo_wa = next;
            true
        } else {
            false
        }
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 360.0;
        let x = (self.screen_w as f32 - w - 16.0).max(16.0);
        (x, 52.0, w, 320.0)
    }

    /// Returns true if user clicked the "Mode Game · Overlay WA" card to trigger a live demo toast.
    pub fn hit_test_demo_wa(&self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, _) = self.panel_rect();
        x >= px + 20.0 && x <= px + pw - 20.0 && y >= py + 182.0 && y <= py + 256.0
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, time_hm: &str, date_line: &str) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py - (1.0 - alpha) * 14.0;
        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.94 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x15151A, alpha), None) else { return };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1E1E26, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 26.0,
                radiusY: 26.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            if let Ok(nfmt) = fonts.format(FONT_NDOT, 40.0, true, false) {
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let tu: Vec<u16> = time_hm.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 22.0, top: py + 16.0, right: px + 196.0, bottom: py + 76.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(dfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = dfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = dfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let du: Vec<u16> = date_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &du, &dfmt, &D2D_RECT_F { left: px + 196.0, top: py + 16.0, right: px + pw - 20.0, bottom: py + 76.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Highlighted Today Agenda Card (White Invert)
            let c1 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 20.0, top: py + 90.0, right: px + pw - 20.0, bottom: py + 168.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&c1, &white);
            if let Ok(bfmt) = fonts.format(FONT_SANS, 13.0, true, false) {
                let s: Vec<u16> = "Agenda Hari Ini · Nothing OS".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s, &bfmt, &D2D_RECT_F { left: px + 34.0, top: py + 104.0, right: px + pw - 34.0, bottom: py + 128.0 }, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(sfmt) = fonts.format(FONT_SANS, 11.5, false, false) {
                let s: Vec<u16> = "Jam & Kalender terpisah dari Control Center".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s, &sfmt, &D2D_RECT_F { left: px + 34.0, top: py + 130.0, right: px + pw - 34.0, bottom: py + 156.0 }, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Secondary Card
            let c2 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 20.0, top: py + 182.0, right: px + pw - 20.0, bottom: py + 256.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&c2, if self.hovered_demo_wa { &card_hover } else { &card });
            dc.DrawRoundedRectangle(&c2, if self.hovered_demo_wa { &green } else { &border }, if self.hovered_demo_wa { 1.4 } else { 1.0 }, None);
            if let Ok(bfmt) = fonts.format(FONT_SANS, 12.5, true, false) {
                let s: Vec<u16> = "Mode Game · Overlay WA Kiri Atas".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s, &bfmt, &D2D_RECT_F { left: px + 34.0, top: py + 196.0, right: px + pw - 34.0, bottom: py + 218.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let s: Vec<u16> = "● KLIK DI SINI: TES NOTIF WA (CTRL+ALT+W)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s, &mfmt, &D2D_RECT_F { left: px + 34.0, top: py + 224.0, right: px + pw - 34.0, bottom: py + 244.0 }, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(ffmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let f: Vec<u16> = "ESC UNTUK TUTUP  ·  KALENDER NOTHING".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &f, &ffmt, &D2D_RECT_F { left: px + 20.0, top: py + 276.0, right: px + pw - 20.0, bottom: py + 302.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}
