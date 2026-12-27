//! Nothing Calendar & Clock Popover (Foto 3: Full Nothing Calendar UI with interactive month grid,
//! today highlighted in Nothing Red `#D71921`, `<` `>` month navigation, and live NDOT 47 clock).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::config::{COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

#[derive(Debug, Clone)]
pub struct ClockPopover {
    pub open: bool,
    pub anim: Spring1D,
    pub hovered_wa_card: bool,
    pub view_year: i32,
    pub view_month: u32, // 1..=12
    screen_w: u32,
}

impl ClockPopover {
    pub fn new(screen_w: u32) -> Self {
        let st = unsafe { GetLocalTime() };
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            hovered_wa_card: false,
            view_year: st.wYear as i32,
            view_month: (st.wMonth as u32).clamp(1, 12),
            screen_w,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            let st = unsafe { GetLocalTime() };
            self.view_year = st.wYear as i32;
            self.view_month = (st.wMonth as u32).clamp(1, 12);
        } else {
            self.hovered_wa_card = false;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_wa_card = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
    }

    pub fn set_screen_size(&mut self, screen_w: u32) {
        self.screen_w = screen_w;
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 388.0;
        let x = (self.screen_w as f32 - w - 16.0).max(16.0);
        (x, 52.0, w, 456.0)
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let next = self.hit_test_demo_wa(x, y);
        if next != self.hovered_wa_card {
            self.hovered_wa_card = next;
            true
        } else {
            false
        }
    }

    /// Handles `<` / `>` month switching clicks inside the Calendar header. Returns `true` if handled.
    pub fn hit_test_month_nav(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, _) = self.panel_rect();
        if y >= py + 84.0 && y <= py + 116.0 {
            if x >= px + pw - 86.0 && x <= px + pw - 54.0 {
                if self.view_month == 1 {
                    self.view_month = 12;
                    self.view_year -= 1;
                } else {
                    self.view_month -= 1;
                }
                return true;
            }
            if x >= px + pw - 50.0 && x <= px + pw - 18.0 {
                if self.view_month == 12 {
                    self.view_month = 1;
                    self.view_year += 1;
                } else {
                    self.view_month += 1;
                }
                return true;
            }
        }
        false
    }

    /// Returns true if user clicked the bottom WA Gaming test pill.
    pub fn hit_test_demo_wa(&self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        x >= px + 20.0 && x <= px + pw - 20.0 && y >= py + ph - 74.0 && y <= py + ph - 34.0
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        time_hm: &str,
        date_line: &str,
    ) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py - (1.0 - alpha) * 14.0;
        let st = unsafe { GetLocalTime() };
        let today_y = st.wYear as i32;
        let today_m = st.wMonth as u32;
        let today_d = st.wDay as u32;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1D1D25, alpha), None) else { return };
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

            // Live NDOT 47 clock + date line
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 38.0, true, false) {
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let tu: Vec<u16> = time_hm.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 22.0, top: py + 14.0, right: px + 204.0, bottom: py + 68.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(dfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = dfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = dfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let du: Vec<u16> = date_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &du, &dfmt, &D2D_RECT_F { left: px + 200.0, top: py + 18.0, right: px + pw - 22.0, bottom: py + 64.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Month Heading + < > Navigation buttons
            let month_title = format!("{} {}", month_name_id(self.view_month), self.view_year);
            if let Ok(sfmt) = fonts.format(FONT_SERIF, 20.0, false, false) {
                let mu: Vec<u16> = month_title.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &mu, &sfmt, &D2D_RECT_F { left: px + 24.0, top: py + 84.0, right: px + pw - 96.0, bottom: py + 116.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            for (bx, sym) in [(px + pw - 86.0, "‹"), (px + pw - 50.0, "›")] {
                let nb = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: bx, top: py + 86.0, right: bx + 30.0, bottom: py + 114.0 },
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                dc.FillRoundedRectangle(&nb, &card);
                dc.DrawRoundedRectangle(&nb, &border, 1.0, None);
                if let Ok(bfmt) = fonts.format(FONT_MONO, 14.0, true, true) {
                    let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let su: Vec<u16> = sym.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &su, &bfmt, &nb.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Calendar Card Container
            let cal_box = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 18.0, top: py + 124.0, right: px + pw - 18.0, bottom: py + ph - 88.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&cal_box, &card);
            dc.DrawRoundedRectangle(&cal_box, &border, 1.0, None);

            // Day-of-week headers (MON..SUN)
            let col_w = (pw - 56.0) / 7.0;
            let dow_fmt = fonts.format(FONT_MONO, 9.5, true, true).ok();
            let day_fmt = fonts.format(FONT_SANS, 12.0, true, true).ok();
            for (i, d) in ["SEN", "SEL", "RAB", "KAM", "JUM", "SAB", "MIN"].iter().enumerate() {
                let cx = px + 28.0 + i as f32 * col_w;
                if let Some(ref fmt) = dow_fmt {
                    let du: Vec<u16> = d.encode_utf16().collect();
                    let br = if i == 6 { &red } else { &muted };
                    ID2D1RenderTarget::DrawText(dc, &du, fmt, &D2D_RECT_F { left: cx, top: py + 134.0, right: cx + col_w, bottom: py + 154.0 }, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Day cells (Monday = 0 .. Sunday = 6)
            let first_dow = first_weekday_monday0(self.view_year, self.view_month);
            let dim = days_in_month(self.view_year, self.view_month);
            let row_h = 34.0;
            for day in 1..=dim {
                let slot = first_dow + (day - 1) as usize;
                let col = (slot % 7) as f32;
                let row = (slot / 7) as f32;
                let cx = px + 28.0 + col * col_w;
                let cy = py + 160.0 + row * row_h;
                let is_today = self.view_year == today_y && self.view_month == today_m && day == today_d;
                if is_today {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx + col_w * 0.5, y: cy + 14.0 },
                            radiusX: 14.0,
                            radiusY: 14.0,
                        },
                        &red,
                    );
                }
                if let Some(ref fmt) = day_fmt {
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let ds: Vec<u16> = format!("{day}").encode_utf16().collect();
                    let br = if is_today {
                        &white
                    } else if slot % 7 == 6 {
                        &red
                    } else {
                        &white
                    };
                    ID2D1RenderTarget::DrawText(dc, &ds, fmt, &D2D_RECT_F { left: cx, top: cy, right: cx + col_w, bottom: cy + 28.0 }, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Compact WA Gaming Test pill at bottom
            let wa_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 20.0, top: py + ph - 74.0, right: px + pw - 20.0, bottom: py + ph - 34.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&wa_btn, if self.hovered_wa_card { &card_hover } else { &card });
            dc.DrawRoundedRectangle(&wa_btn, if self.hovered_wa_card { &green } else { &border }, 1.1, None);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let s: Vec<u16> = "● TES NOTIF WA GAMING (CTRL+ALT+W)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s, &mfmt, &wa_btn.rect, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(ffmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let f: Vec<u16> = "KALENDER NOTHING  ·  ESC TUTUP".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &f, &ffmt, &D2D_RECT_F { left: px + 20.0, top: py + ph - 26.0, right: px + pw - 20.0, bottom: py + ph - 8.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

fn month_name_id(m: u32) -> &'static str {
    match m {
        1 => "Januari",
        2 => "Februari",
        3 => "Maret",
        4 => "April",
        5 => "Mei",
        6 => "Juni",
        7 => "Juli",
        8 => "Agustus",
        9 => "September",
        10 => "Oktober",
        11 => "November",
        _ => "Desember",
    }
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(y) { 29 } else { 28 },
        _ => 30,
    }
}

/// Sakamoto's algorithm returning Monday=0 .. Sunday=6 for the 1st of `(year, month)`.
pub fn first_weekday_monday0(year: i32, month: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[(month - 1) as usize] + 1).rem_euclid(7);
    ((sun0 + 6) % 7) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_math_computes_days_and_weekdays() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 12), 31);
        // Dec 1, 2026 is a Tuesday -> Monday0 = 1
        assert_eq!(first_weekday_monday0(2026, 12), 1);
    }
}
