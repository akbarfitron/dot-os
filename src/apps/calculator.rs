//! Nothing N-Calc — Native Circular Dot-Matrix Calculator Replacement for Windows Calc.

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::apps::copy_to_windows_clipboard;
use crate::config::{COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::eval_math_expr;

const KEYS: [[&str; 4]; 5] = [
    ["C", "()", "%", "÷"],
    ["7", "8", "9", "×"],
    ["4", "5", "6", "-"],
    ["1", "2", "3", "+"],
    ["0", ".", "⌫", "="],
];

const MAX_EXPR_CHARS: usize = 48;
const KEY_RADIUS: f32 = 30.0;
const KEY_HIT_RADIUS: f32 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CalcHover {
    #[default]
    None,
    Close,
    Display,
    Key(usize, usize),
}

#[derive(Debug, Clone)]
pub struct NothingCalculator {
    pub open: bool,
    pub expr: String,
    pub result_text: String,
    pub anim: Spring1D,
    pub history_line: String,
    hover: CalcHover,
    flash_key: Option<(usize, usize)>,
    flash_anim: Spring1D,
    copied_timer: f32,
    dragging_window: bool,
    window_pos: Option<(f32, f32)>,
    drag_offset: (f32, f32),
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
            history_line: String::new(),
            hover: CalcHover::None,
            flash_key: None,
            flash_anim: Spring1D::new(0.0),
            copied_timer: 0.0,
            dragging_window: false,
            window_pos: None,
            drag_offset: (0.0, 0.0),
            screen_w,
            screen_h,
        }
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.hover = CalcHover::None;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.dragging_window = false;
        self.hover = CalcHover::None;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_window = false;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging_window
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 26.0);
        self.flash_anim.step(dt, 380.0, 28.0);
        if self.flash_anim.value <= 0.01 && self.flash_anim.target == 0.0 {
            self.flash_key = None;
        }
        if self.copied_timer > 0.0 {
            self.copied_timer = (self.copied_timer - dt.clamp(0.0, 0.05)).max(0.0);
        }
    }

    pub fn is_animating(&self) -> bool {
        !self.anim.is_settled() || !self.flash_anim.is_settled() || self.copied_timer > 0.0
    }

    pub fn copy_value(&mut self) -> String {
        self.copied_timer = 1.4;
        self.result_text.clone()
    }

    pub fn paste_text(&mut self, text: &str) {
        for ch in text.chars() {
            if self.expr.chars().count() >= MAX_EXPR_CHARS {
                break;
            }
            match ch {
                '0'..='9' | '.' | '(' | ')' | '+' | '-' | '×' | '÷' | '%' => {
                    self.expr.push(ch);
                }
                '*' | 'x' | 'X' => self.expr.push('×'),
                '/' => self.expr.push('÷'),
                _ => {}
            }
        }
        self.update_preview();
    }

    fn trigger_key_flash(&mut self, k: &str) {
        let lookup = match k {
            "(" | ")" => "()",
            "*" | "x" | "X" => "×",
            "/" => "÷",
            other => other,
        };
        for (r, row) in KEYS.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if *cell == lookup {
                    self.flash_key = Some((r, c));
                    self.flash_anim.value = 1.0;
                    self.flash_anim.velocity = 0.0;
                    self.flash_anim.set_target(0.0);
                    return;
                }
            }
        }
    }

    pub fn press_key(&mut self, k: &str) {
        self.trigger_key_flash(k);
        match k {
            "C" => {
                self.expr.clear();
                self.history_line.clear();
                self.result_text = "0".to_string();
            }
            "⌫" => {
                self.expr.pop();
                self.update_preview();
            }
            "()" => {
                if self.expr.chars().count() < MAX_EXPR_CHARS {
                    let next_paren = choose_smart_paren(&self.expr);
                    self.expr.push_str(next_paren);
                    self.update_preview();
                }
            }
            "%" => {
                let last = self.expr.chars().last();
                if self.expr.chars().count() < MAX_EXPR_CHARS
                    && matches!(last, Some('0'..='9' | ')'))
                {
                    self.expr.push('%');
                    self.update_preview();
                }
            }
            "=" => {
                if let Some(val) = eval_calc_expr(&self.expr) {
                    let trimmed = self.expr.trim();
                    if !trimmed.is_empty() {
                        self.history_line = format!("{trimmed} =");
                    }
                    let s = format_num(val);
                    self.result_text = s.clone();
                    self.expr = s;
                }
            }
            other => {
                if self.expr.chars().count() < MAX_EXPR_CHARS {
                    self.expr.push_str(other);
                    self.update_preview();
                }
            }
        }
    }

    pub fn type_char(&mut self, ch: char) {
        match ch {
            '0'..='9' | '.' | '(' | ')' | '+' | '-' | '%' => self.press_key(&ch.to_string()),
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
            return;
        }
        if let Some(v) = eval_calc_expr(&self.expr) {
            self.result_text = format_num(v);
            return;
        }
        // Strip trailing incomplete operators/open-parens/dots and evaluate longest valid prefix
        let mut candidate = self.expr.as_str();
        while !candidate.is_empty() {
            if let Some(last) = candidate.chars().last() {
                if matches!(last, '+' | '-' | '×' | '÷' | '*' | '/' | '(' | '.' | ' ') {
                    let new_len = candidate.len() - last.len_utf8();
                    candidate = &candidate[..new_len];
                    if !candidate.is_empty() {
                        if let Some(v) = eval_calc_expr(candidate) {
                            self.result_text = format_num(v);
                            return;
                        }
                    }
                    continue;
                }
            }
            let opens = candidate.chars().filter(|&c| c == '(').count();
            let closes = candidate.chars().filter(|&c| c == ')').count();
            if opens > closes {
                let mut closed = candidate.to_string();
                for _ in 0..(opens - closes) {
                    closed.push(')');
                }
                if let Some(v) = eval_calc_expr(&closed) {
                    self.result_text = format_num(v);
                    return;
                }
            }
            let prev = candidate
                .char_indices()
                .last()
                .map(|(idx, _)| idx)
                .unwrap_or(0);
            candidate = &candidate[..prev];
            if !candidate.is_empty() {
                if let Some(v) = eval_calc_expr(candidate) {
                    self.result_text = format_num(v);
                    return;
                }
            }
        }
        self.result_text = "0".to_string();
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
        if let Some((x, y)) = self.window_pos {
            self.window_pos = Some(self.clamp_pos(x, y));
        }
    }

    fn clamp_pos(&self, x: f32, y: f32) -> (f32, f32) {
        let w = 360.0;
        let h = 568.0;
        let max_x = (self.screen_w as f32 - w - 12.0).max(12.0);
        let max_y = (self.screen_h as f32 - h - 12.0).max(48.0);
        (x.clamp(12.0, max_x), y.clamp(48.0, max_y))
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 360.0;
        let h = 568.0;
        let (x, y) = self.window_pos.map(|(px, py)| self.clamp_pos(px, py)).unwrap_or_else(|| {
            let cx = (self.screen_w as f32 - w) * 0.5;
            let cy = ((self.screen_h as f32 - h) * 0.5).max(48.0);
            (cx, cy)
        });
        (x, y, w, h)
    }

    fn key_center(px: f32, py: f32, pw: f32, row: usize, col: usize) -> (f32, f32) {
        let gx = px + 24.0;
        let gy = py + 186.0;
        let cell_w = (pw - 48.0) / 4.0;
        let cell_h = 72.0;
        (
            gx + cell_w * (col as f32 + 0.5),
            gy + cell_h * (row as f32 + 0.5),
        )
    }

    fn hit_target(&self, x: f32, y: f32) -> CalcHover {
        if !self.open {
            return CalcHover::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return CalcHover::None;
        }

        let close_cx = px + pw - 26.0;
        let close_cy = py + 23.0;
        if (x - close_cx).hypot(y - close_cy) <= 15.0 {
            return CalcHover::Close;
        }

        if x >= px + 18.0 && x <= px + pw - 18.0 && y >= py + 48.0 && y <= py + 174.0 {
            return CalcHover::Display;
        }

        for r in 0..5 {
            for c in 0..4 {
                let (cx, cy) = Self::key_center(px, py, pw, r, c);
                if (x - cx).hypot(y - cy) <= KEY_HIT_RADIUS {
                    return CalcHover::Key(r, c);
                }
            }
        }
        CalcHover::None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.dragging_window && self.open {
            let next_pos = self.clamp_pos(x - self.drag_offset.0, y - self.drag_offset.1);
            if self.window_pos != Some(next_pos) {
                self.window_pos = Some(next_pos);
                return true;
            }
            return false;
        }
        let next = self.hit_target(x, y);
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        match self.hit_target(x, y) {
            CalcHover::Close => {
                self.close();
            }
            CalcHover::Display => {
                let val = self.copy_value();
                copy_to_windows_clipboard(&val);
            }
            CalcHover::Key(r, c) => {
                self.press_key(KEYS[r][c]);
            }
            CalcHover::None => {
                if y <= py + 46.0 {
                    self.dragging_window = true;
                    self.drag_offset = (x - px, y - py);
                }
            }
        }
        true
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, base_py, pw, ph) = self.panel_rect();
        let py = base_py + (1.0 - alpha) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(disp_bg) = dc.CreateSolidColorBrush(&hex_color(0x101015, alpha), None) else { return };
            let Ok(disp_hov_bg) = dc.CreateSolidColorBrush(&hex_color(0x15151C, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20 * alpha), None) else { return };
            let Ok(border_hi) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.45 * alpha), None) else { return };
            let Ok(key_dark) = dc.CreateSolidColorBrush(&hex_color(0x16161C, alpha), None) else { return };
            let Ok(key_dark_hov) = dc.CreateSolidColorBrush(&hex_color(0x23232E, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(white_hov) = dc.CreateSolidColorBrush(&hex_color(0xE4E4EA, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0x6B7280, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(red_hov) = dc.CreateSolidColorBrush(&hex_color(0xEF232C, alpha), None) else { return };
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };

            // Outer container
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 30.0,
                radiusY: 30.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Header bar
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px + 26.0, y: py + 23.0 },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &red,
            );
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let h: Vec<u16> = "N-CALC  ·  NOTHING".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &mfmt,
                    &D2D_RECT_F { left: px + 38.0, top: py + 10.0, right: px + pw - 52.0, bottom: py + 36.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Top-center subtle window drag grip
            let grip = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + pw * 0.5 - 18.0,
                    top: py + 7.0,
                    right: px + pw * 0.5 + 18.0,
                    bottom: py + 10.5,
                },
                radiusX: 1.75,
                radiusY: 1.75,
            };
            dc.FillRoundedRectangle(&grip, if self.dragging_window { &red } else { &border });

            // Centered circular close button
            let close_hov = self.hover == CalcHover::Close;
            let close_cx = px + pw - 26.0;
            let close_cy = py + 23.0;
            let close_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: close_cx, y: close_cy },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillEllipse(&close_ell, if close_hov { &red } else { &key_dark });
            dc.DrawEllipse(&close_ell, if close_hov { &red } else { &border }, 1.0, None);
            if let Ok(cfmt) = fonts.format(FONT_SANS, 13.5, true, true) {
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &cl,
                    &cfmt,
                    &D2D_RECT_F {
                        left: close_cx - 13.0,
                        top: close_cy - 13.0,
                        right: close_cx + 13.0,
                        bottom: close_cy + 13.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Display card (clickable to copy)
            let disp_hov = self.hover == CalcHover::Display;
            let disp_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 18.0,
                    top: py + 48.0,
                    right: px + pw - 18.0,
                    bottom: py + 174.0,
                },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&disp_rr, if disp_hov { &disp_hov_bg } else { &disp_bg });
            dc.DrawRoundedRectangle(&disp_rr, if disp_hov { &border_hi } else { &border }, 0.9, None);

            // Copied badge or hover hint in top-left of display
            if self.copied_timer > 0.0 {
                let badge = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: disp_rr.rect.left + 12.0,
                        top: disp_rr.rect.top + 8.0,
                        right: disp_rr.rect.left + 84.0,
                        bottom: disp_rr.rect.top + 26.0,
                    },
                    radiusX: 9.0,
                    radiusY: 9.0,
                };
                dc.FillRoundedRectangle(&badge, &green);
                if let Ok(bfmt) = fonts.format(FONT_MONO, 9.0, true, true) {
                    let btxt: Vec<u16> = "DISALIN".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &btxt, &bfmt, &badge.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            } else if disp_hov {
                if let Ok(hfmt) = fonts.format(FONT_MONO, 8.5, true, false) {
                    let htxt: Vec<u16> = "KLIK SALIN".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &htxt,
                        &hfmt,
                        &D2D_RECT_F {
                            left: disp_rr.rect.left + 14.0,
                            top: disp_rr.rect.top + 10.0,
                            right: disp_rr.rect.left + 110.0,
                            bottom: disp_rr.rect.top + 26.0,
                        },
                        &dim,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // History tape line (right-aligned)
            if !self.history_line.is_empty() {
                if let Ok(hfmt) = fonts.format(FONT_MONO, 11.0, false, false) {
                    let _ = hfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let _ = hfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = hfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let tape = trailing_slice(&self.history_line, 30);
                    let hu: Vec<u16> = tape.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &hu,
                        &hfmt,
                        &D2D_RECT_F {
                            left: px + 104.0,
                            top: py + 54.0,
                            right: px + pw - 28.0,
                            bottom: py + 74.0,
                        },
                        &dim,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Live expression line (right-aligned, shows trailing slice when long)
            if let Ok(efmt) = fonts.format(FONT_MONO, 14.5, false, false) {
                let _ = efmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = efmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = efmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let disp_expr = trailing_slice(&self.expr, 24);
                let eu: Vec<u16> = disp_expr.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &eu,
                    &efmt,
                    &D2D_RECT_F {
                        left: px + 28.0,
                        top: py + 74.0,
                        right: px + pw - 28.0,
                        bottom: py + 102.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Hero result in NDOT 47 (right-aligned, auto-scaled so 16+ digits never clip)
            let res_pt = result_font_size(&self.result_text);
            if let Ok(nfmt) = fonts.format(FONT_NDOT, res_pt, true, false) {
                let _ = nfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = nfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let ru: Vec<u16> = self.result_text.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &ru,
                    &nfmt,
                    &D2D_RECT_F {
                        left: px + 28.0,
                        top: py + 104.0,
                        right: px + pw - 28.0,
                        bottom: py + 166.0,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Circular 4x5 keypad
            let kfmt = fonts.format(FONT_MONO, 17.5, true, true).ok();
            for (r, row) in KEYS.iter().enumerate() {
                for (c, key) in row.iter().enumerate() {
                    let (cx, cy) = Self::key_center(px, py, pw, r, c);
                    let is_eq = *key == "=";
                    let is_op = matches!(*key, "÷" | "×" | "-" | "+" | "C");
                    let is_hov = self.hover == CalcHover::Key(r, c);
                    let flash = if self.flash_key == Some((r, c)) {
                        self.flash_anim.value.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let radius = KEY_RADIUS - 1.5 * flash;

                    let fill = if is_eq {
                        if is_hov { &red_hov } else { &red }
                    } else if is_op {
                        if is_hov { &white_hov } else { &white }
                    } else if is_hov {
                        &key_dark_hov
                    } else {
                        &key_dark
                    };
                    let fg = if is_op { &black } else { &white };

                    let ell = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: radius,
                        radiusY: radius,
                    };
                    dc.FillEllipse(&ell, fill);
                    if is_hov || flash > 0.05 {
                        let ring_r = KEY_RADIUS + 1.5;
                        let ring_ell = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx, y: cy },
                            radiusX: ring_r,
                            radiusY: ring_r,
                        };
                        dc.DrawEllipse(
                            &ring_ell,
                            if flash > 0.05 { &red } else { &border_hi },
                            if flash > 0.05 { 1.8 } else { 1.2 },
                            None,
                        );
                    }
                    if let Some(ref fmt) = kfmt {
                        let ku: Vec<u16> = key.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &ku,
                            fmt,
                            &D2D_RECT_F {
                                left: cx - KEY_RADIUS,
                                top: cy - KEY_RADIUS,
                                right: cx + KEY_RADIUS,
                                bottom: cy + KEY_RADIUS,
                            },
                            fg,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }
    }
}

/// Auto-scales the NDOT 47 result size so 16+ digit outputs never clip horizontally.
pub fn result_font_size(text: &str) -> f32 {
    let len = text.chars().count();
    if len <= 8 {
        44.0
    } else if len <= 11 {
        34.0
    } else if len <= 15 {
        26.0
    } else if len <= 20 {
        20.0
    } else {
        16.0
    }
}

fn trailing_slice(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        s.to_string()
    } else {
        let keep = max_chars.saturating_sub(1);
        let tail: String = s.chars().skip(total - keep).collect();
        format!("…{tail}")
    }
}

fn choose_smart_paren(expr: &str) -> &'static str {
    let opens = expr.chars().filter(|&c| c == '(').count();
    let closes = expr.chars().filter(|&c| c == ')').count();
    let last = expr.chars().last();
    if opens > closes && matches!(last, Some('0'..='9' | ')' | '%')) {
        ")"
    } else if matches!(last, Some('0'..='9' | ')' | '%')) {
        "×("
    } else {
        "("
    }
}

/// Evaluates calculator expressions including percentage `%` (e.g. `50%` -> `0.5`, `200×15%` -> `30`).
pub fn eval_calc_expr(input: &str) -> Option<f64> {
    let expanded = expand_percentages(input);
    eval_math_expr(&expanded)
}

fn expand_percentages(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            // Convert preceding number or parenthesized group into `(<token>/100)`
            if out.ends_with(')') {
                let bytes = out.as_bytes();
                let mut depth = 0i32;
                let mut start = out.len();
                let mut idx = out.len();
                while idx > 0 {
                    idx -= 1;
                    if bytes[idx] == b')' {
                        depth += 1;
                    } else if bytes[idx] == b'(' {
                        depth -= 1;
                        if depth == 0 {
                            start = idx;
                            break;
                        }
                    }
                }
                let group = out[start..].to_string();
                out.truncate(start);
                out.push('(');
                out.push_str(&group);
                out.push_str("/100)");
            } else {
                let mut start = out.len();
                for (pos, ch) in out.char_indices().rev() {
                    if ch.is_ascii_digit() || ch == '.' {
                        start = pos;
                    } else {
                        break;
                    }
                }
                let num = out[start..].to_string();
                if num.is_empty() {
                    out.push('%');
                } else {
                    out.truncate(start);
                    out.push('(');
                    out.push_str(&num);
                    out.push_str("/100)");
                }
            }
        } else {
            out.push(chars[i]);
        }
        i += 1;
    }
    out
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
        assert_eq!(calc.history_line, "12+8 =");
        calc.press_key("C");
        assert_eq!(calc.result_text, "0");
        assert!(calc.history_line.is_empty());
    }

    #[test]
    fn ncalc_supports_percentage_and_paste_and_copy() {
        let mut calc = NothingCalculator::new(1920, 1080);
        calc.paste_text("200 * 15%");
        assert_eq!(calc.result_text, "30");
        calc.press_key("=");
        assert_eq!(calc.copy_value(), "30");
        assert!(calc.copied_timer > 0.0);

        calc.press_key("C");
        calc.paste_text("(40+10)%");
        assert_eq!(calc.result_text, "0.5");
    }

    #[test]
    fn result_font_scales_down_for_long_numbers() {
        assert_eq!(result_font_size("12345678"), 44.0);
        assert_eq!(result_font_size("1234567890"), 34.0);
        assert_eq!(result_font_size("12345678901234"), 26.0);
        assert_eq!(result_font_size("12345678901234567"), 20.0);
        assert_eq!(result_font_size("123456789012345678901"), 16.0);
    }

    #[test]
    fn circular_key_hit_test_rejects_corner_gaps() {
        let mut calc = NothingCalculator::new(1920, 1080);
        calc.open = true;
        let (px, py, pw, _) = calc.panel_rect();
        // Exact center of key (1, 0) = "7"
        let (cx, cy) = NothingCalculator::key_center(px, py, pw, 1, 0);
        assert!(calc.hit_test_click(cx, cy));
        assert_eq!(calc.expr, "7");

        // Dead corner between 4 adjacent circles should NOT trigger any key
        let (cx2, cy2) = NothingCalculator::key_center(px, py, pw, 2, 1);
        let mid_x = (cx + cx2) * 0.5;
        let mid_y = (cy + cy2) * 0.5;
        assert!(calc.hit_test_click(mid_x, mid_y));
        assert_eq!(calc.expr, "7");
    }

    #[test]
    fn hover_change_detection_tracks_transitions() {
        let mut calc = NothingCalculator::new(1920, 1080);
        calc.open = true;
        let (px, py, pw, _) = calc.panel_rect();
        let (cx, cy) = NothingCalculator::key_center(px, py, pw, 4, 3);
        assert!(calc.on_mouse_move(cx, cy));
        assert!(!calc.on_mouse_move(cx, cy));
        assert!(calc.on_mouse_move(px + 2.0, py + 2.0));
    }

    #[test]
    fn backspace_updates_preview_without_stale_result() {
        let mut calc = NothingCalculator::new(1920, 1080);
        for k in ["5", "0", "×", "4"] {
            calc.press_key(k);
        }
        assert_eq!(calc.result_text, "200");
        calc.press_key("⌫");
        assert_eq!(calc.expr, "50×");
        assert_eq!(calc.result_text, "50");

        calc.press_key("C");
        for k in ["(", "1", "2", "+", "8"] {
            calc.press_key(k);
        }
        assert_eq!(calc.result_text, "20");
        calc.press_key("⌫");
        assert_eq!(calc.result_text, "12");
    }

    #[test]
    fn calculator_title_bar_drags_window_smoothly() {
        let mut calc = NothingCalculator::new(1920, 1080);
        calc.open_panel();
        let (x0, y0, _, _) = calc.panel_rect();
        assert!(calc.hit_test_click(x0 + 120.0, y0 + 20.0));
        assert!(calc.is_dragging());
        assert!(calc.on_mouse_move(x0 + 220.0, y0 + 80.0));
        let (x1, y1, _, _) = calc.panel_rect();
        assert!((x1 - (x0 + 100.0)).abs() < 1.0);
        assert!((y1 - (y0 + 60.0)).abs() < 1.0);
        calc.on_mouse_up();
        assert!(!calc.is_dragging());
    }
}
