//! Dedicated `Customize Nothing` Studio Tab (4 Icon Variants, Glass/Font controls, & Atlas-Style RAM Optimizer).

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::{AppConfig, FontMode, IconVariant, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;
use crate::optimizer::TweakId;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CustomizeAction {
    None,
    SetIconVariant(IconVariant),
    SetFontMode(FontMode),
    SetDockOpacity(f32),
    ApplyAtlasTweaks,
    RestoreWindowsDefaults,
    ApplySingleTweak(TweakId),
}

#[derive(Debug, Clone)]
pub struct CustomizeStudio {
    pub open: bool,
    pub anim: Spring1D,
    pub icon_variant: IconVariant,
    pub font_mode: FontMode,
    pub dock_opacity: f32,
    pub status_line: String,
    screen_w: u32,
    screen_h: u32,
}

impl CustomizeStudio {
    pub fn new(screen_w: u32, screen_h: u32, cfg: &AppConfig) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            icon_variant: cfg.icon_variant,
            font_mode: cfg.font_mode,
            dock_opacity: cfg.dock_opacity,
            status_line: "Siap — perubahan langsung aktif & tersimpan otomatis.".to_string(),
            screen_w,
            screen_h,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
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
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 780.0_f32.min((self.screen_w as f32 - 40.0).max(580.0));
        let h = 580.0_f32.min((self.screen_h as f32 - 120.0).max(460.0));
        let x = ((self.screen_w as f32) - w) * 0.5;
        let y = ((self.screen_h as f32) - h) * 0.45;
        (x, y.max(54.0), w, h)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> CustomizeAction {
        if !self.open {
            return CustomizeAction::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return CustomizeAction::None;
        }
        // Close button top-right
        if x >= px + pw - 48.0 && y <= py + 44.0 {
            self.close();
            return CustomizeAction::None;
        }
        let cx = px + 210.0;
        let cw = pw - 234.0;
        // Row 1: 4 Icon Variations (y: py+92..py+168)
        if x >= cx && x <= cx + cw && y >= py + 92.0 && y <= py + 168.0 {
            let idx = (((x - cx) / (cw / 4.0)) as usize).min(3);
            let var = match idx {
                0 => IconVariant::DarkMono,
                1 => IconVariant::LightInvert,
                2 => IconVariant::DarkGlass,
                _ => IconVariant::ActiveRed,
            };
            self.icon_variant = var;
            self.status_line = format!("Variasi ikon diubah ke {var:?}.");
            return CustomizeAction::SetIconVariant(var);
        }
        // Row 2: Dock Glass Opacity slider (y: py+216..py+258)
        if x >= cx && x <= cx + cw && y >= py + 216.0 && y <= py + 258.0 {
            let pct = ((x - cx) / cw).clamp(0.0, 1.0);
            self.dock_opacity = 0.30 + pct * 0.65;
            self.status_line = format!("Transparansi Dock Glass: {:.0}%", self.dock_opacity * 100.0);
            return CustomizeAction::SetDockOpacity(self.dock_opacity);
        }
        // Row 3: Font Mode toggle (y: py+278..py+320)
        if x >= cx && x <= cx + cw && y >= py + 278.0 && y <= py + 320.0 {
            self.font_mode = if x < cx + cw * 0.5 {
                FontMode::EditorialSerif
            } else {
                FontMode::GeometricSans
            };
            self.status_line = format!("Gaya font diubah ke {:?}.", self.font_mode);
            return CustomizeAction::SetFontMode(self.font_mode);
        }
        // Row 4: Atlas Optimizer Buttons (y: py+ph-102..py+ph-54)
        if x >= cx && x <= cx + cw && y >= py + ph - 102.0 && y <= py + ph - 54.0 {
            if x < cx + cw * 0.5 {
                self.status_line = "Menerapkan Optimizer RAM Atlas-Style (backup otomatis)...".to_string();
                return CustomizeAction::ApplyAtlasTweaks;
            } else {
                self.status_line = "Memulihkan pengaturan default Windows dari backup...".to_string();
                return CustomizeAction::RestoreWindowsDefaults;
            }
        }
        CustomizeAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 16.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090C, 0.96 * alpha), None) else { return };
            let Ok(sb_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E12, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x15151A, alpha), None) else { return };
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

            // Sidebar
            let sbr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 1.0, top: py + 44.0, right: px + 190.0, bottom: py + ph - 1.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&sbr, &sb_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let tb: Vec<u16> = "●  NOTHING (R)  ·  CUSTOMIZE STUDIO".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &tb, &tfmt, &D2D_RECT_F { left: px + 22.0, top: py + 14.0, right: px + pw - 60.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &tfmt, &D2D_RECT_F { left: px + pw - 34.0, top: py + 14.0, right: px + pw - 12.0, bottom: py + 36.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(sfmt) = fonts.format(FONT_SERIF, 24.0, false, false) {
                let h: Vec<u16> = "Customize".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &sfmt, &D2D_RECT_F { left: px + 20.0, top: py + 62.0, right: px + 178.0, bottom: py + 96.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            let active_pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 16.0, top: py + 110.0, right: px + 174.0, bottom: py + 144.0 },
                radiusX: 17.0,
                radiusY: 17.0,
            };
            dc.FillRoundedRectangle(&active_pill, &white);
            if let Ok(bfmt) = fonts.format(FONT_SANS, 11.5, true, false) {
                let s1: Vec<u16> = "●  Gaya & Ikon".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &s1, &bfmt, &D2D_RECT_F { left: px + 28.0, top: py + 119.0, right: px + 170.0, bottom: py + 139.0 }, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                for (i, item) in ["Dock & Glass", "Notch & Bar Atas", "Layar Kunci", "Mode Game & WA", "Optimizer Atlas"].iter().enumerate() {
                    let iu: Vec<u16> = item.encode_utf16().collect();
                    let ty = py + 160.0 + i as f32 * 34.0;
                    let br = if i == 4 { &red } else { &muted };
                    ID2D1RenderTarget::DrawText(dc, &iu, &bfmt, &D2D_RECT_F { left: px + 28.0, top: ty, right: px + 178.0, bottom: ty + 22.0 }, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            let cx = px + 210.0;
            let cw = pw - 234.0;

            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let h1: Vec<u16> = "01 · VARIASI PAKET IKON NOTHING (KLIK UNTUK GANTI LIVE)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h1, &hfmt, &D2D_RECT_F { left: cx, top: py + 66.0, right: cx + cw, bottom: py + 84.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let h2: Vec<u16> = format!("02 · TRANSPARANSI DOCK GLASS  ({:.0}%)", self.dock_opacity * 100.0).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h2, &hfmt, &D2D_RECT_F { left: cx, top: py + 190.0, right: cx + cw, bottom: py + 208.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let h3: Vec<u16> = "03 · GAYA FONT SISTEM".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h3, &hfmt, &D2D_RECT_F { left: cx, top: py + 260.0, right: cx + cw, bottom: py + 276.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let h4: Vec<u16> = "04 · OPTIMIZER RAM ALA ATLAS OS (100% REVERSIBLE)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h4, &hfmt, &D2D_RECT_F { left: cx, top: py + 344.0, right: cx + cw, bottom: py + 362.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // 4 Icon Variant Cards
            let vw = (cw - 30.0) / 4.0;
            let variants = [
                (IconVariant::DarkMono, "Dark Mono"),
                (IconVariant::LightInvert, "Light Invert"),
                (IconVariant::DarkGlass, "Glass Dock"),
                (IconVariant::ActiveRed, "Red Live"),
            ];
            let cfmt = fonts.format(FONT_SANS, 11.5, true, true).ok();
            for (i, (var, lbl)) in variants.iter().enumerate() {
                let vx = cx + i as f32 * (vw + 10.0);
                let vr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: vx, top: py + 92.0, right: vx + vw, bottom: py + 168.0 },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                let active = self.icon_variant == *var;
                dc.FillRoundedRectangle(&vr, if active { &white } else { &card });
                dc.DrawRoundedRectangle(&vr, if active { &red } else { &border }, if active { 2.0 } else { 1.0 }, None);
                if let Some(ref fmt) = cfmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &vr.rect, if active { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Dock Opacity Thick White Slider
            let sl_tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx, top: py + 216.0, right: cx + cw, bottom: py + 250.0 },
                radiusX: 17.0,
                radiusY: 17.0,
            };
            dc.FillRoundedRectangle(&sl_tr, &card);
            let fill_w = (((self.dock_opacity - 0.30) / 0.65).clamp(0.05, 1.0)) * cw;
            let sl_fg = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx, top: py + 216.0, right: cx + fill_w, bottom: py + 250.0 },
                radiusX: 17.0,
                radiusY: 17.0,
            };
            dc.FillRoundedRectangle(&sl_fg, &white);

            // Font Mode 2 Cards
            let fw = (cw - 12.0) * 0.5;
            for (i, (fm, lbl)) in [(FontMode::EditorialSerif, "Newsreader Editorial"), (FontMode::GeometricSans, "Geist Geometris")].iter().enumerate() {
                let fx = cx + i as f32 * (fw + 12.0);
                let fr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: fx, top: py + 280.0, right: fx + fw, bottom: py + 322.0 },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                let act = self.font_mode == *fm;
                dc.FillRoundedRectangle(&fr, if act { &white } else { &card });
                if let Some(ref fmt) = cfmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &fr.rect, if act { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Atlas Optimizer Summary + Apply / Restore Buttons
            if let Ok(sfmt) = fonts.format(FONT_SANS, 11.5, false, false) {
                let info: Vec<u16> = "Matikan Windows Widgets/WebView2, Copilot & Background Apps secara aman\ndengan backup otomatis di %APPDATA%\\NothingDesktopOS\\optimizer-backup.json.".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &info, &sfmt, &D2D_RECT_F { left: cx, top: py + 372.0, right: cx + cw, bottom: py + 430.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let bw = (cw - 12.0) * 0.5;
            let b1 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx, top: py + ph - 102.0, right: cx + bw, bottom: py + ph - 58.0 },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            let b2 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx + bw + 12.0, top: py + ph - 102.0, right: cx + cw, bottom: py + ph - 58.0 },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            dc.FillRoundedRectangle(&b1, &white);
            dc.FillRoundedRectangle(&b2, &card);
            dc.DrawRoundedRectangle(&b2, &red, 1.2, None);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let t1: Vec<u16> = "TERAPKAN OPTIMIZER RAM".encode_utf16().collect();
                let t2: Vec<u16> = "PULIHKAN DEFAULT WINDOWS".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &t1, &bfmt, &b1.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &t2, &bfmt, &b2.rect, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let st: Vec<u16> = self.status_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &st, &mfmt, &D2D_RECT_F { left: cx, top: py + ph - 42.0, right: cx + cw, bottom: py + ph - 18.0 }, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}
