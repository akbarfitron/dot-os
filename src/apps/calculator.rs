//! Nothing N-Calc — Native Circular Dot-Matrix Calculator Replacement for Windows Calc.

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT};
use crate::motion::Spring1D;
use crate::shell::eval_math_expr;

const KEYS: [[&str; 4]; 5] = [
    ["C", "(", ")", "÷"],
    ["7", "8", "9", "×"],
    ["4", "5", "6", "-"],
    ["1", "2", "3", "+"],
    ["0", ".", "⌫", "="],
];

#[derive(Debug, Clone)]
pub struct NothingCalculator {
    pub open: bool,
    pub expr: String,
    pub result_text: String,
    pub anim: Spring1D,
    screen_w: u32,
    screen_h: u32,
}

impl NothingCalculator {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self {
            open: false,
            expr: String::new(),
            result_text: "0".to_string(),
            anim: Spring1D::new(0.0),
            screen_w,
            screen_h,
        }
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 26.0);
    }

    pub fn press_key(&mut self, k: &str) {
        match k {
            "C" => {
                self.expr.clear();
                self.result_text = "0".to_string();
            }
            "⌫" => {
                self.expr.pop();
                self.update_preview();
            }
            "=" => {
                if let Some(val) = eval_math_expr(&self.expr) {
                    let s = format_num(val);
                    self.result_text = s.clone();
                    self.expr = s;
                }
            }
            other => {
                if self.expr.len() < 48 {
                    self.expr.push_str(other);
                    self.update_preview();
                }
            }
        }
    }

    pub fn type_char(&mut self, ch: char) {
        match ch {
            '0'..='9' | '.' | '(' | ')' | '+' | '-' => self.press_key(&ch.to_string()),
            '*' | 'x' | 'X' => self.press_key("×"),
            '/' => self.press_key("÷"),
            '=' => self.press_key("="),
            'c' | 'C' => self.press_key("C"),
            _ => {}
        }
    }

    fn update_preview(&mut self) {
        if self.expr.is_empty() {
            self.result_text = "0".to_string();
        } else if let Some(v) = eval_math_expr(&self.expr) {
            self.result_text = format_num(v);
        }
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 360.0;
        let h = 560.0;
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
        let gx = px + 24.0;
        let gy = py + 178.0;
        let cell_w = (pw - 48.0) / 4.0;
        let cell_h = 72.0;
        if x >= gx && x <= gx + cell_w * 4.0 && y >= gy && y <= gy + cell_h * 5.0 {
            let col = ((x - gx) / cell_w) as usize;
            let row = ((y - gy) / cell_h) as usize;
            if row < 5 && col < 4 {
                self.press_key(KEYS[row][col]);
            }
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
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(key_dark) = dc.CreateSolidColorBrush(&hex_color(0x16161C, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 30.0,
                radiusY: 30.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 26.0, y: py + 24.0 }, radiusX: 4.0, radiusY: 4.0 }, &red);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let h: Vec<u16> = "N-CALC  ·  NOTHING".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &mfmt, &D2D_RECT_F { left: px + 38.0, top: py + 15.0, right: px + pw - 50.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &mfmt, &D2D_RECT_F { left: px + pw - 34.0, top: py + 15.0, right: px + pw - 12.0, bottom: py + 36.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Display area
            if let Ok(efmt) = fonts.format(FONT_MONO, 15.0, false, false) {
                let eu: Vec<u16> = self.expr.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &eu, &efmt, &D2D_RECT_F { left: px + 26.0, top: py + 58.0, right: px + pw - 26.0, bottom: py + 86.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 44.0, true, false) {
                let ru: Vec<u16> = self.result_text.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &ru, &nfmt, &D2D_RECT_F { left: px + 26.0, top: py + 92.0, right: px + pw - 26.0, bottom: py + 158.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Circular 4x5 keypad
            let gx = px + 24.0;
            let gy = py + 178.0;
            let cell_w = (pw - 48.0) / 4.0;
            let cell_h = 72.0;
            let kfmt = fonts.format(FONT_MONO, 18.0, true, true).ok();
            for (r, row) in KEYS.iter().enumerate() {
                for (c, key) in row.iter().enumerate() {
                    let cx = gx + cell_w * (c as f32 + 0.5);
                    let cy = gy + cell_h * (r as f32 + 0.5);
                    let is_eq = *key == "=";
                    let is_op = matches!(*key, "÷" | "×" | "-" | "+" | "C");
                    let fill = if is_eq {
                        &red
                    } else if is_op {
                        &white
                    } else {
                        &key_dark
                    };
                    let fg = if is_op { &black } else { &white };
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 30.0, radiusY: 30.0 }, fill);
                    if let Some(ref fmt) = kfmt {
                        let ku: Vec<u16> = key.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &ku, fmt, &D2D_RECT_F { left: cx - 30.0, top: cy - 30.0, right: cx + 30.0, bottom: cy + 30.0 }, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        }
    }
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{:.0}", v.round())
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ncalc_evaluates_key_presses_cleanly() {
        let mut calc = NothingCalculator::new(1920, 1080);
        for k in ["1", "2", "+", "8", "="] {
            calc.press_key(k);
        }
        assert_eq!(calc.result_text, "20");
        calc.press_key("C");
        assert_eq!(calc.result_text, "0");
    }
}
