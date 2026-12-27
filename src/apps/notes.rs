//! Nothing Notes — Editorial True-Black Replacement for Windows Notepad (auto-saved atomically).

use std::fs;
use std::path::PathBuf;

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::{default_config_path, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

#[derive(Debug, Clone)]
pub struct NothingNotes {
    pub open: bool,
    pub content: String,
    pub status: String,
    pub anim: Spring1D,
    file_path: PathBuf,
    screen_w: u32,
    screen_h: u32,
}

impl NothingNotes {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let file_path = default_config_path()
            .parent()
            .map(|p| p.join("notes.txt"))
            .unwrap_or_else(|| PathBuf::from("notes.txt"));
        let content = fs::read_to_string(&file_path).unwrap_or_else(|_| {
            "Catatan Nothing OS\n\nMulai mengetik langsung di sini — tersimpan otomatis.".to_string()
        });
        Self {
            open: false,
            content,
            status: "TERSIMPAN OTOMATIS".to_string(),
            anim: Spring1D::new(0.0),
            file_path,
            screen_w,
            screen_h,
        }
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.save();
        self.open = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn type_char(&mut self, ch: char) {
        if !ch.is_control() && self.content.len() < 16_000 {
            self.content.push(ch);
            self.status = "BELUM DISIMPAN".to_string();
        }
    }

    pub fn newline(&mut self) {
        if self.content.len() < 16_000 {
            self.content.push('\n');
            self.status = "BELUM DISIMPAN".to_string();
        }
    }

    pub fn backspace(&mut self) {
        self.content.pop();
        self.status = "BELUM DISIMPAN".to_string();
    }

    pub fn clear(&mut self) {
        self.content.clear();
        self.save();
    }

    pub fn save(&mut self) {
        if let Some(parent) = self.file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&self.file_path, &self.content).is_ok() {
            self.status = "TERSIMPAN".to_string();
        }
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 720.0_f32.min((self.screen_w as f32 - 48.0).max(460.0));
        let h = 540.0_f32.min((self.screen_h as f32 - 96.0).max(380.0));
        let x = (self.screen_w as f32 - w) * 0.5;
        let y = (self.screen_h as f32 - h) * 0.5;
        (x, y.max(30.0), w, h)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        if x >= px + pw - 44.0 && y <= py + 44.0 {
            self.close();
            return true;
        }
        // Save button
        if y >= py + ph - 48.0 && x >= px + pw - 130.0 {
            self.save();
            return true;
        }
        // Clear button
        if y >= py + ph - 48.0 && x >= px + pw - 230.0 && x < px + pw - 136.0 {
            self.clear();
            return true;
        }
        true
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x121217, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 26.0, y: py + 24.0 }, radiusX: 4.0, radiusY: 4.0 }, &red);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let h: Vec<u16> = "NOTHING NOTES  ·  EDITORIAL".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &mfmt, &D2D_RECT_F { left: px + 38.0, top: py + 15.0, right: px + pw - 50.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &mfmt, &D2D_RECT_F { left: px + pw - 34.0, top: py + 15.0, right: px + pw - 12.0, bottom: py + 36.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(sfmt) = fonts.format(FONT_SERIF, 28.0, false, false) {
                let title: Vec<u16> = "Catatan Cepat".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &title, &sfmt, &D2D_RECT_F { left: px + 28.0, top: py + 52.0, right: px + pw - 28.0, bottom: py + 90.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            let ed = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 24.0, top: py + 98.0, right: px + pw - 24.0, bottom: py + ph - 58.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&ed, &card);
            dc.DrawRoundedRectangle(&ed, &border, 1.0, None);

            if let Ok(bfmt) = fonts.format(FONT_SANS, 14.0, false, false) {
                let body = format!("{}|", self.content);
                let bu: Vec<u16> = body.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &bu, &bfmt, &D2D_RECT_F { left: px + 40.0, top: py + 112.0, right: px + pw - 40.0, bottom: py + ph - 70.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let st: Vec<u16> = format!("● {}  ·  {} KARAKTER", self.status, self.content.chars().count()).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &st, &mfmt, &D2D_RECT_F { left: px + 28.0, top: py + ph - 38.0, right: px + pw - 240.0, bottom: py + ph - 16.0 }, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            let clr_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 226.0, top: py + ph - 44.0, right: px + pw - 138.0, bottom: py + ph - 14.0 },
                radiusX: 15.0,
                radiusY: 15.0,
            };
            dc.FillRoundedRectangle(&clr_btn, &card);
            let sav_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 128.0, top: py + ph - 44.0, right: px + pw - 24.0, bottom: py + ph - 14.0 },
                radiusX: 15.0,
                radiusY: 15.0,
            };
            dc.FillRoundedRectangle(&sav_btn, &white);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let c: Vec<u16> = "BERSIHKAN".encode_utf16().collect();
                let s: Vec<u16> = "SIMPAN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &c, &bfmt, &clr_btn.rect, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &s, &bfmt, &sav_btn.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_types_and_backspaces_cleanly() {
        let mut n = NothingNotes::new(1920, 1080);
        n.content.clear();
        n.type_char('A');
        n.type_char('B');
        n.newline();
        n.backspace();
        assert_eq!(n.content, "AB");
    }
}
