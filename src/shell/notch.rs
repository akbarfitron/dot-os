//! Interactive Top Notch Popover (Music LED Equalizer | Timer | Voice Recorder).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_NDOT, FONT_SERIF};
use crate::motion::Spring1D;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchTab {
    Music,
    Timer,
    Recorder,
}

#[derive(Debug, Clone)]
pub struct NotchPopover {
    pub open: bool,
    pub tab: NotchTab,
    pub playing: bool,
    pub timer_running: bool,
    pub timer_secs: f32,
    pub anim: Spring1D,
    screen_w: u32,
}

impl NotchPopover {
    pub fn new(screen_w: u32) -> Self {
        Self {
            open: false,
            tab: NotchTab::Music,
            playing: true,
            timer_running: false,
            timer_secs: 25.0 * 60.0,
            anim: Spring1D::new(0.0),
            screen_w,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
        if self.timer_running && dt.is_finite() && dt > 0.0 {
            self.timer_secs = (self.timer_secs - dt).max(0.0);
            if self.timer_secs <= 0.0 {
                self.timer_running = false;
            }
        }
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 440.0_f32.min((self.screen_w as f32 - 32.0).max(300.0));
        let x = ((self.screen_w as f32) - w) * 0.5;
        (x, 52.0, w, 240.0)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        // Top tabs row (y in py+16..py+50)
        if y >= py + 14.0 && y <= py + 52.0 {
            let rel = (x - px) / pw;
            self.tab = if rel < 0.34 {
                NotchTab::Music
            } else if rel < 0.67 {
                NotchTab::Timer
            } else {
                NotchTab::Recorder
            };
            return true;
        }
        // Bottom control area toggles play/pause or timer start/pause
        if y >= py + 170.0 {
            match self.tab {
                NotchTab::Music => self.playing = !self.playing,
                NotchTab::Timer => self.timer_running = !self.timer_running,
                NotchTab::Recorder => {}
            }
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
        let py = py - (1.0 - alpha) * 14.0;
        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.94 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20 * alpha), None) else { return };
            let Ok(tab_bg) = dc.CreateSolidColorBrush(&hex_color(0x16161C, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.18 * alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 26.0,
                radiusY: 26.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Tab strip
            let tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 18.0, top: py + 16.0, right: px + pw - 18.0, bottom: py + 48.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&tr, &tab_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let labels = [
                    (NotchTab::Music, "MUSIK"),
                    (NotchTab::Timer, "TIMER"),
                    (NotchTab::Recorder, "REKAM"),
                ];
                let tw = (pw - 36.0) / 3.0;
                for (i, (tb, lbl)) in labels.iter().enumerate() {
                    let tx = px + 18.0 + (i as f32) * tw;
                    let text_u16: Vec<u16> = lbl.encode_utf16().collect();
                    let brush = if self.tab == *tb { &white } else { &muted };
                    ID2D1RenderTarget::DrawText(dc, &text_u16, &tfmt, &D2D_RECT_F { left: tx, top: py + 16.0, right: tx + tw, bottom: py + 48.0 }, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            match self.tab {
                NotchTab::Music => {
                    if let Ok(sfmt) = fonts.format(FONT_SERIF, 22.0, false, false) {
                        let s: Vec<u16> = "Midnight City".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &s, &sfmt, &D2D_RECT_F { left: px + 24.0, top: py + 64.0, right: px + pw - 24.0, bottom: py + 94.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                        let sub: Vec<u16> = "M83  ·  02:14 / 04:03".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &sub, &mfmt, &D2D_RECT_F { left: px + 24.0, top: py + 96.0, right: px + pw - 24.0, bottom: py + 114.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    // LED Dot-Matrix Equalizer
                    for ci in 0..20 {
                        let col_h = 2 + ((ci * 5 + 2) % 4);
                        for ri in 0..col_h {
                            let b = if ci == 11 { &red } else if ci < 11 { &white } else { &dim };
                            dc.FillEllipse(&D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: px + 30.0 + ci as f32 * 20.0, y: py + 168.0 - ri as f32 * 11.0 },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            }, b);
                        }
                    }
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 12.0, true, true) {
                        let c = if self.playing { "⏮     ❚❚ JEDA     ⏭" } else { "⏮     ▶ PUTAR     ⏭" };
                        let cu: Vec<u16> = c.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &D2D_RECT_F { left: px + 24.0, top: py + 190.0, right: px + pw - 24.0, bottom: py + 224.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Timer => {
                    let mins = (self.timer_secs as u32) / 60;
                    let secs = (self.timer_secs as u32) % 60;
                    let tstr = format!("{mins:02}:{secs:02}");
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 46.0, true, true) {
                        let tu: Vec<u16> = tstr.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 24.0, top: py + 76.0, right: px + pw - 24.0, bottom: py + 150.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 11.5, true, true) {
                        let lbl = if self.timer_running { "●  KLIK UNTUK JEDA TIMER" } else { "▶  KLIK UNTUK MULAI FOKUS" };
                        let cu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &D2D_RECT_F { left: px + 24.0, top: py + 186.0, right: px + pw - 24.0, bottom: py + 220.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Recorder => {
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 34.0, true, true) {
                        let tu: Vec<u16> = "00:00.00".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 24.0, top: py + 82.0, right: px + pw - 24.0, bottom: py + 136.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + pw * 0.5, y: py + 184.0 }, radiusX: 22.0, radiusY: 22.0 }, &red);
                }
            }
        }
    }
}
