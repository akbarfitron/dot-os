//! Interactive Top Notch Popover (Page 11B: Musik LED Equalizer | Audio Output Switcher | Timer | Rekam).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;
use crate::shell::audio::{
    get_master_volume_pct, list_output_devices, set_default_output_device, set_master_volume_pct,
    AudioDevice,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchTab {
    Music,
    Audio,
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
    pub audio_devices: Vec<AudioDevice>,
    pub volume_pct: u8,
    pub anim: Spring1D,
    screen_w: u32,
}

impl NotchPopover {
    pub fn new(screen_w: u32) -> Self {
        let mut s = Self {
            open: false,
            tab: NotchTab::Audio,
            playing: true,
            timer_running: false,
            timer_secs: 25.0 * 60.0,
            audio_devices: Vec::new(),
            volume_pct: 75,
            anim: Spring1D::new(0.0),
            screen_w,
        };
        s.refresh_audio();
        s
    }

    pub fn refresh_audio(&mut self) {
        self.audio_devices = list_output_devices();
        self.volume_pct = get_master_volume_pct();
    }

    /// Returns `(icon_svg_stem, pill_text)` for the collapsed Center Notch pill.
    pub fn active_audio_summary(&self) -> (&'static str, String) {
        if let Some(dev) = self.audio_devices.iter().find(|d| d.is_default).or_else(|| self.audio_devices.first()) {
            (dev.icon_svg, format!("{} · {}%", dev.short_name, self.volume_pct))
        } else {
            ("headphones", format!("AUDIO · {}%", self.volume_pct))
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.refresh_audio();
        }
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
        let w = 500.0_f32.min((self.screen_w as f32 - 32.0).max(360.0));
        let h = if self.tab == NotchTab::Audio { 420.0 } else { 250.0 };
        let x = ((self.screen_w as f32) - w) * 0.5;
        (x, 52.0, w, h)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        // Top 4-tab strip (y in py+14..py+54)
        if y >= py + 14.0 && y <= py + 56.0 {
            let rel = ((x - (px + 18.0)) / (pw - 36.0)).clamp(0.0, 0.999);
            self.tab = match (rel * 4.0) as usize {
                0 => NotchTab::Music,
                1 => {
                    self.refresh_audio();
                    NotchTab::Audio
                }
                2 => NotchTab::Timer,
                _ => NotchTab::Recorder,
            };
            return true;
        }

        match self.tab {
            NotchTab::Audio => {
                // Volume slider (y in py+90..py+132)
                if y >= py + 88.0 && y <= py + 134.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                    let pct = (((x - (px + 22.0)) / (pw - 44.0)).clamp(0.0, 1.0) * 100.0).round() as u8;
                    self.volume_pct = pct;
                    let _ = set_master_volume_pct(pct);
                    return true;
                }
                // Output devices list (up to 4 rows starting at py+164, each 58px high + 8px gap)
                if y >= py + 162.0 {
                    let idx = ((y - (py + 162.0)) / 62.0) as usize;
                    if let Some(dev) = self.audio_devices.get(idx).cloned() {
                        if set_default_output_device(&dev.id) {
                            self.refresh_audio();
                        }
                    }
                    return true;
                }
            }
            NotchTab::Music => {
                if y >= py + 176.0 {
                    self.playing = !self.playing;
                }
            }
            NotchTab::Timer => {
                if y >= py + 176.0 {
                    self.timer_running = !self.timer_running;
                }
            }
            NotchTab::Recorder => {}
        }
        true
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py - (1.0 - alpha) * 14.0;
        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(tab_bg) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(circ_dark) = dc.CreateSolidColorBrush(&hex_color(0x1F1F27, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.18 * alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // 4-Tab Strip
            let tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 18.0, top: py + 16.0, right: px + pw - 18.0, bottom: py + 52.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&tr, &tab_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let labels = [
                    (NotchTab::Music, "MUSIK"),
                    (NotchTab::Audio, "AUDIO"),
                    (NotchTab::Timer, "TIMER"),
                    (NotchTab::Recorder, "REKAM"),
                ];
                let tw = (pw - 36.0) / 4.0;
                for (i, (tb, lbl)) in labels.iter().enumerate() {
                    let tx = px + 18.0 + (i as f32) * tw;
                    let active = self.tab == *tb;
                    if active {
                        let ap = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: tx + 3.0, top: py + 19.0, right: tx + tw - 3.0, bottom: py + 49.0 },
                            radiusX: 15.0,
                            radiusY: 15.0,
                        };
                        dc.FillRoundedRectangle(&ap, &white);
                    }
                    let text_u16: Vec<u16> = lbl.encode_utf16().collect();
                    let brush = if active { &black } else { &muted };
                    ID2D1RenderTarget::DrawText(dc, &text_u16, &tfmt, &D2D_RECT_F { left: tx, top: py + 16.0, right: tx + tw, bottom: py + 52.0 }, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            match self.tab {
                NotchTab::Audio => {
                    if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                        let h: Vec<u16> = "VOLUME UTAMA  ·  OUTPUT AKTIF".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 68.0, right: px + pw - 90.0, bottom: py + 86.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        let h2: Vec<u16> = "PILIH PERANGKAT OUTPUT AUDIO (1-KLIK PINDAH)".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &h2, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 140.0, right: px + pw - 24.0, bottom: py + 158.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 18.0, true, false) {
                        let pv: Vec<u16> = format!("{}%", self.volume_pct).encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &pv, &nfmt, &D2D_RECT_F { left: px + pw - 86.0, top: py + 62.0, right: px + pw - 22.0, bottom: py + 88.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }

                    // Thick Nothing White Volume Slider
                    let sl_w = pw - 44.0;
                    let sl_tr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 22.0, top: py + 92.0, right: px + pw - 22.0, bottom: py + 126.0 },
                        radiusX: 17.0,
                        radiusY: 17.0,
                    };
                    dc.FillRoundedRectangle(&sl_tr, &tab_bg);
                    let fill_w = ((self.volume_pct as f32 / 100.0).clamp(0.08, 1.0)) * sl_w;
                    let sl_fg = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 22.0, top: py + 92.0, right: px + 22.0 + fill_w, bottom: py + 126.0 },
                        radiusX: 17.0,
                        radiusY: 17.0,
                    };
                    dc.FillRoundedRectangle(&sl_fg, &white);
                    svgs.draw_icon(dc, "volume_high", px + 34.0, py + 101.0, 16.0, "#000000");

                    // Output Devices List (up to 4)
                    let name_fmt = fonts.format(FONT_SANS, 12.5, true, false).ok();
                    let sub_fmt = fonts.format(FONT_MONO, 9.5, true, false).ok();
                    let tag_fmt = fonts.format(FONT_MONO, 9.5, true, true).ok();

                    for (i, dev) in self.audio_devices.iter().take(4).enumerate() {
                        let ry = py + 162.0 + i as f32 * 62.0;
                        let dr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + 22.0, top: ry, right: px + pw - 22.0, bottom: ry + 54.0 },
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        dc.FillRoundedRectangle(&dr, if dev.is_default { &white } else { &tab_bg });
                        dc.DrawRoundedRectangle(&dr, if dev.is_default { &red } else { &border }, if dev.is_default { 1.6 } else { 1.0 }, None);

                        let icx = px + 48.0;
                        let icy = ry + 27.0;
                        dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 17.0, radiusY: 17.0 }, if dev.is_default { &black } else { &circ_dark });
                        svgs.draw_icon(dc, dev.icon_svg, icx - 9.0, icy - 9.0, 18.0, "#FFFFFF");

                        if let Some(ref fmt) = name_fmt {
                            let nu: Vec<u16> = dev.name.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 8.0, right: px + pw - 100.0, bottom: ry + 28.0 }, if dev.is_default { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        if let Some(ref fmt) = sub_fmt {
                            let sub = match dev.icon_svg {
                                "headphones" => "HEADSET / AUDIO PORT",
                                "bluetooth" => "BLUETOOTH AUDIO",
                                "monitor_audio" => "DISPLAY / HDMI AUDIO",
                                _ => "SPEAKER / LINE OUT",
                            };
                            let su: Vec<u16> = sub.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 29.0, right: px + pw - 100.0, bottom: ry + 46.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        if dev.is_default {
                            let ap = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: px + pw - 88.0, top: ry + 15.0, right: px + pw - 34.0, bottom: ry + 39.0 },
                                radiusX: 12.0,
                                radiusY: 12.0,
                            };
                            dc.FillRoundedRectangle(&ap, &red);
                            if let Some(ref fmt) = tag_fmt {
                                let au: Vec<u16> = "AKTIF".encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(dc, &au, fmt, &ap.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                            }
                        }
                    }
                }
                NotchTab::Music => {
                    if let Ok(sfmt) = fonts.format(FONT_SERIF, 22.0, false, false) {
                        let s: Vec<u16> = "Midnight City".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &s, &sfmt, &D2D_RECT_F { left: px + 24.0, top: py + 68.0, right: px + pw - 24.0, bottom: py + 98.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                        let sub: Vec<u16> = "M83  ·  02:14 / 04:03".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &sub, &mfmt, &D2D_RECT_F { left: px + 24.0, top: py + 100.0, right: px + pw - 24.0, bottom: py + 118.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    for ci in 0..22 {
                        let col_h = 2 + ((ci * 5 + 2) % 4);
                        for ri in 0..col_h {
                            let b = if ci == 12 { &red } else if ci < 12 { &white } else { &dim };
                            dc.FillEllipse(&D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: px + 32.0 + ci as f32 * 20.0, y: py + 174.0 - ri as f32 * 11.0 },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            }, b);
                        }
                    }
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 12.0, true, true) {
                        let c = if self.playing { "⏮     ❚❚ JEDA     ⏭" } else { "⏮     ▶ PUTAR     ⏭" };
                        let cu: Vec<u16> = c.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &D2D_RECT_F { left: px + 24.0, top: py + 196.0, right: px + pw - 24.0, bottom: py + 230.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Timer => {
                    let mins = (self.timer_secs as u32) / 60;
                    let secs = (self.timer_secs as u32) % 60;
                    let tstr = format!("{mins:02}:{secs:02}");
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 46.0, true, true) {
                        let tu: Vec<u16> = tstr.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 24.0, top: py + 80.0, right: px + pw - 24.0, bottom: py + 156.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 11.5, true, true) {
                        let lbl = if self.timer_running { "●  KLIK UNTUK JEDA TIMER" } else { "▶  KLIK UNTUK MULAI FOKUS" };
                        let cu: Vec<u16> = lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &D2D_RECT_F { left: px + 24.0, top: py + 192.0, right: px + pw - 24.0, bottom: py + 226.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Recorder => {
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 34.0, true, true) {
                        let tu: Vec<u16> = "00:00.00".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 24.0, top: py + 86.0, right: px + pw - 24.0, bottom: py + 140.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + pw * 0.5, y: py + 190.0 }, radiusX: 22.0, radiusY: 22.0 }, &red);
                }
            }
        }
    }
}
