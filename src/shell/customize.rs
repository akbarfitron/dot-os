//! Dedicated `Customize Nothing` Studio Tab (4 Icon Variants, Glass/Font/Lockscreen controls, & Atlas-Style RAM Optimizer).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};

use crate::config::{
    AppConfig, FontMode, IconVariant, LockClockStyle, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN,
};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_SANS};
use crate::motion::Spring1D;
use crate::optimizer::TweakId;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CustomizeAction {
    None,
    SetIconVariant(IconVariant),
    SetFontMode(FontMode),
    SetLockClockStyle(LockClockStyle),
    SetDockOpacity(f32),
    ApplyAtlasTweaks,
    RestoreWindowsDefaults,
    ApplySingleTweak(TweakId),
}

const SIDEBAR_ITEMS: [&str; 4] = [
    "Gaya & Ikon",
    "Dock & Glass",
    "Font & Layar Kunci",
    "Optimizer Atlas",
];

#[derive(Debug, Clone)]
pub struct CustomizeStudio {
    pub open: bool,
    pub anim: Spring1D,
    pub active_section: usize,
    pub icon_variant: IconVariant,
    pub font_mode: FontMode,
    pub lock_clock_style: LockClockStyle,
    pub dock_opacity: f32,
    pub status_line: String,
    pub dragging_opacity: bool,
    pub hovered_zone: Option<u8>,
    screen_w: u32,
    screen_h: u32,
}

impl CustomizeStudio {
    pub fn new(screen_w: u32, screen_h: u32, cfg: &AppConfig) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            active_section: 0,
            icon_variant: cfg.icon_variant,
            font_mode: cfg.font_mode,
            lock_clock_style: cfg.lockscreen_clock,
            dock_opacity: cfg.dock_opacity,
            status_line: "Siap — perubahan langsung aktif & tersimpan otomatis.".to_string(),
            dragging_opacity: false,
            hovered_zone: None,
            screen_w,
            screen_h,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.dragging_opacity = false;
            self.hovered_zone = None;
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.dragging_opacity = false;
        self.hovered_zone = None;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_opacity = false;
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 796.0_f32.min((self.screen_w as f32 - 40.0).max(580.0));
        let h = 590.0_f32.min((self.screen_h as f32 - 96.0).max(520.0));
        let x = ((self.screen_w as f32) - w) * 0.5;
        let y = ((self.screen_h as f32) - h) * 0.45;
        (x, y.max(54.0), w, h)
    }

    fn apply_opacity_x(&mut self, x: f32) -> CustomizeAction {
        let (px, _, pw, _) = self.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;
        let pct = ((x - cx) / cw).clamp(0.0, 1.0);
        self.dock_opacity = 0.30 + pct * 0.65;
        self.active_section = 1;
        self.status_line = format!("Transparansi Dock Glass: {:.0}%", self.dock_opacity * 100.0);
        CustomizeAction::SetDockOpacity(self.dock_opacity)
    }

    fn hit_hover_zone(&self, x: f32, y: f32) -> Option<u8> {
        if !self.open {
            return None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return None;
        }
        if x >= px + pw - 48.0 && y <= py + 44.0 {
            return Some(1); // close
        }
        // Sidebar items (0..4 -> zone 10..14)
        if x >= px + 14.0 && x <= px + 182.0 {
            for i in 0..SIDEBAR_ITEMS.len() {
                let iy = py + 108.0 + i as f32 * 40.0;
                if y >= iy && y <= iy + 34.0 {
                    return Some(10 + i as u8);
                }
            }
        }
        let cx = px + 210.0;
        let cw = pw - 234.0;
        if x >= cx && x <= cx + cw {
            if y >= py + 76.0 && y <= py + 132.0 {
                let idx = (((x - cx) / (cw / 4.0)) as usize).min(3);
                return Some(20 + idx as u8);
            }
            if y >= py + 166.0 && y <= py + 198.0 {
                return Some(30); // opacity slider
            }
            if y >= py + 232.0 && y <= py + 268.0 {
                return Some(if x < cx + cw * 0.5 { 40 } else { 41 });
            }
            if y >= py + 278.0 && y <= py + 314.0 {
                let idx = (((x - cx) / (cw / 3.0)) as usize).min(2);
                return Some(50 + idx as u8);
            }
            if y >= py + ph - 98.0 && y <= py + ph - 54.0 {
                return Some(if x < cx + cw * 0.5 { 60 } else { 61 });
            }
        }
        None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> (bool, CustomizeAction) {
        let mut dirty = false;
        let mut act = CustomizeAction::None;
        if self.dragging_opacity && self.open {
            act = self.apply_opacity_x(x);
            dirty = true;
        }
        let next = self.hit_hover_zone(x, y);
        if next != self.hovered_zone {
            self.hovered_zone = next;
            dirty = true;
        }
        (dirty, act)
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
        // Interactive Sidebar section selector
        if x >= px + 14.0 && x <= px + 182.0 {
            for i in 0..SIDEBAR_ITEMS.len() {
                let iy = py + 108.0 + i as f32 * 40.0;
                if y >= iy && y <= iy + 34.0 {
                    self.active_section = i;
                    self.status_line = format!("Bagian aktif: {}.", SIDEBAR_ITEMS[i]);
                    return CustomizeAction::None;
                }
            }
        }

        let cx = px + 210.0;
        let cw = pw - 234.0;
        // Row 1: 4 Icon Variations (y: py+76..py+132)
        if x >= cx && x <= cx + cw && y >= py + 76.0 && y <= py + 132.0 {
            let idx = (((x - cx) / (cw / 4.0)) as usize).min(3);
            let var = match idx {
                0 => IconVariant::DarkMono,
                1 => IconVariant::LightInvert,
                2 => IconVariant::DarkGlass,
                _ => IconVariant::ActiveRed,
            };
            self.active_section = 0;
            self.icon_variant = var;
            self.status_line = format!("Variasi ikon diubah ke {var:?}.");
            return CustomizeAction::SetIconVariant(var);
        }
        // Row 2: Dock Glass Opacity slider (y: py+166..py+198)
        if x >= cx && x <= cx + cw && y >= py + 166.0 && y <= py + 198.0 {
            self.dragging_opacity = true;
            return self.apply_opacity_x(x);
        }
        // Row 3a: Font Mode toggle (y: py+232..py+268)
        if x >= cx && x <= cx + cw && y >= py + 232.0 && y <= py + 268.0 {
            self.active_section = 2;
            self.font_mode = if x < cx + cw * 0.5 {
                FontMode::EditorialSerif
            } else {
                FontMode::GeometricSans
            };
            self.status_line = format!("Gaya font diubah ke {:?}.", self.font_mode);
            return CustomizeAction::SetFontMode(self.font_mode);
        }
        // Row 3b: Lockscreen Clock Style selector (y: py+278..py+314)
        if x >= cx && x <= cx + cw && y >= py + 278.0 && y <= py + 314.0 {
            let idx = (((x - cx) / (cw / 3.0)) as usize).min(2);
            let style = match idx {
                0 => LockClockStyle::EditorialSerif,
                1 => LockClockStyle::DotMatrix,
                _ => LockClockStyle::Micrographics,
            };
            self.active_section = 2;
            self.lock_clock_style = style;
            self.status_line = format!("Jam Layar Kunci diubah ke {style:?}.");
            return CustomizeAction::SetLockClockStyle(style);
        }
        // Row 4: Atlas Optimizer Buttons (y: py+ph-98..py+ph-54)
        if x >= cx && x <= cx + cw && y >= py + ph - 98.0 && y <= py + ph - 54.0 {
            self.active_section = 3;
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
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1F1F28, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(hover_border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.48 * alpha), None) else { return };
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
                rect: D2D_RECT_F { left: px + 1.0, top: py + 44.0, right: px + 194.0, bottom: py + ph - 1.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&sbr, &sb_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = tfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let tb: Vec<u16> = "●  NOTHING (R)  ·  CUSTOMIZE STUDIO".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &tb, &tfmt, &D2D_RECT_F { left: px + 22.0, top: py + 10.0, right: px + pw - 60.0, bottom: py + 38.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            // Circular Close button
            let close_cx = px + pw - 24.0;
            let close_cy = py + 24.0;
            let close_hovered = self.hovered_zone == Some(1);
            dc.FillEllipse(
                &D2D1_ELLIPSE { point: D2D_POINT_2F { x: close_cx, y: close_cy }, radiusX: 12.0, radiusY: 12.0 },
                if close_hovered { &red } else { &card },
            );
            if let Ok(clfmt) = fonts.format(FONT_MONO, 11.0, true, true) {
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &clfmt, &D2D_RECT_F { left: close_cx - 12.0, top: close_cy - 12.0, right: close_cx + 12.0, bottom: close_cy + 12.0 }, if close_hovered { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            let disp_font = FontPalette::display_font(self.font_mode);
            if let Ok(sfmt) = fonts.format(disp_font, 24.0, false, false) {
                let h: Vec<u16> = "Customize".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &sfmt, &D2D_RECT_F { left: px + 20.0, top: py + 58.0, right: px + 186.0, bottom: py + 94.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Interactive Sidebar Tabs
            if let Ok(bfmt) = fonts.format(FONT_SANS, 11.5, true, false) {
                let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                for (i, item) in SIDEBAR_ITEMS.iter().enumerate() {
                    let iy = py + 108.0 + i as f32 * 40.0;
                    let active = self.active_section == i;
                    let hovered = self.hovered_zone == Some(10 + i as u8);
                    let pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 14.0, top: iy, right: px + 182.0, bottom: iy + 34.0 },
                        radiusX: 17.0,
                        radiusY: 17.0,
                    };
                    if active {
                        dc.FillRoundedRectangle(&pill, &white);
                    } else if hovered {
                        dc.FillRoundedRectangle(&pill, &card_hover);
                    }
                    let label = if active { format!("●  {item}") } else { item.to_string() };
                    let iu: Vec<u16> = label.encode_utf16().collect();
                    let br = if active {
                        &black
                    } else if i == 3 {
                        &red
                    } else if hovered {
                        &white
                    } else {
                        &muted
                    };
                    ID2D1RenderTarget::DrawText(dc, &iu, &bfmt, &D2D_RECT_F { left: px + 26.0, top: iy, right: px + 178.0, bottom: iy + 34.0 }, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            let cx = px + 210.0;
            let cw = pw - 234.0;

            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let h1: Vec<u16> = "01 · VARIASI PAKET IKON NOTHING (LIVE)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h1, &hfmt, &D2D_RECT_F { left: cx, top: py + 54.0, right: cx + cw, bottom: py + 72.0 }, if self.active_section == 0 { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);

                let h2: Vec<u16> = format!("02 · TRANSPARANSI DOCK GLASS  ({:.0}%)", self.dock_opacity * 100.0).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h2, &hfmt, &D2D_RECT_F { left: cx, top: py + 144.0, right: cx + cw, bottom: py + 162.0 }, if self.active_section == 1 { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);

                let h3: Vec<u16> = "03 · GAYA FONT SISTEM & JAM LAYAR KUNCI".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h3, &hfmt, &D2D_RECT_F { left: cx, top: py + 210.0, right: cx + cw, bottom: py + 228.0 }, if self.active_section == 2 { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);

                let h4: Vec<u16> = "04 · OPTIMIZER RAM ALA ATLAS OS (100% REVERSIBLE)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h4, &hfmt, &D2D_RECT_F { left: cx, top: py + 328.0, right: cx + cw, bottom: py + 346.0 }, if self.active_section == 3 { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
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
                    rect: D2D_RECT_F { left: vx, top: py + 76.0, right: vx + vw, bottom: py + 132.0 },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                let active = self.icon_variant == *var;
                let hovered = self.hovered_zone == Some(20 + i as u8);
                dc.FillRoundedRectangle(&vr, if active { &white } else if hovered { &card_hover } else { &card });
                dc.DrawRoundedRectangle(&vr, if active { &red } else if hovered { &hover_border } else { &border }, if active { 2.0 } else { 1.0 }, None);
                if let Some(ref fmt) = cfmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &vr.rect, if active { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Dock Opacity Thick White Slider with Binary-Flip Clipped Label
            let sl_tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx, top: py + 166.0, right: cx + cw, bottom: py + 198.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let sl_hovered = self.hovered_zone == Some(30) || self.dragging_opacity;
            dc.FillRoundedRectangle(&sl_tr, if sl_hovered { &card_hover } else { &card });
            let sl_lbl = format!("OPASITAS KACA  {:.0}%", self.dock_opacity * 100.0);
            let sl_u16: Vec<u16> = sl_lbl.encode_utf16().collect();
            let mfmt_center = fonts.format(FONT_MONO, 10.0, true, true).ok();
            if let Some(ref fmt) = mfmt_center {
                ID2D1RenderTarget::DrawText(dc, &sl_u16, fmt, &sl_tr.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let norm = ((self.dock_opacity - 0.30) / 0.65).clamp(0.0, 1.0);
            if norm > 0.01 {
                let fill_w = norm * cw;
                let clip_r = D2D_RECT_F { left: cx, top: py + 166.0, right: cx + fill_w, bottom: py + 198.0 };
                dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                let sl_fg = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: cx, top: py + 166.0, right: cx + fill_w.max(32.0), bottom: py + 198.0 },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                dc.FillRoundedRectangle(&sl_fg, &white);
                if let Some(ref fmt) = mfmt_center {
                    ID2D1RenderTarget::DrawText(dc, &sl_u16, fmt, &sl_tr.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                dc.PopAxisAlignedClip();
            }
            if sl_hovered {
                dc.DrawRoundedRectangle(&sl_tr, &hover_border, 1.2, None);
            }

            // Font Mode 2 Cards (y: py+232..py+268)
            let fw = (cw - 12.0) * 0.5;
            for (i, (fm, lbl)) in [
                (FontMode::EditorialSerif, "Newsreader Editorial"),
                (FontMode::GeometricSans, "Geist Geometris"),
            ]
            .iter()
            .enumerate()
            {
                let fx = cx + i as f32 * (fw + 12.0);
                let fr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: fx, top: py + 232.0, right: fx + fw, bottom: py + 268.0 },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                let act = self.font_mode == *fm;
                let hovered = self.hovered_zone == Some(40 + i as u8);
                dc.FillRoundedRectangle(&fr, if act { &white } else if hovered { &card_hover } else { &card });
                dc.DrawRoundedRectangle(&fr, if act { &red } else if hovered { &hover_border } else { &border }, if act { 1.6 } else { 1.0 }, None);
                if let Some(ref fmt) = cfmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &fr.rect, if act { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Lockscreen Clock Style 3 Cards (y: py+278..py+314)
            let lw = (cw - 20.0) / 3.0;
            for (i, (st, lbl)) in [
                (LockClockStyle::EditorialSerif, "Jam: Serif"),
                (LockClockStyle::DotMatrix, "Jam: Dot-Matrix"),
                (LockClockStyle::Micrographics, "Jam: Micrographics"),
            ]
            .iter()
            .enumerate()
            {
                let lx = cx + i as f32 * (lw + 10.0);
                let lr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: lx, top: py + 278.0, right: lx + lw, bottom: py + 314.0 },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                let act = self.lock_clock_style == *st;
                let hovered = self.hovered_zone == Some(50 + i as u8);
                dc.FillRoundedRectangle(&lr, if act { &white } else if hovered { &card_hover } else { &card });
                dc.DrawRoundedRectangle(&lr, if act { &red } else if hovered { &hover_border } else { &border }, if act { 1.6 } else { 1.0 }, None);
                if let Some(ref fmt) = mfmt_center {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &lr.rect, if act { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Atlas Optimizer Summary + Apply / Restore Buttons
            if let Ok(sfmt) = fonts.format(FONT_SANS, 11.5, false, false) {
                let info: Vec<u16> = "Matikan Windows Widgets/WebView2, Copilot & Background Apps secara aman\ndengan backup otomatis di %APPDATA%\\NothingDesktopOS\\optimizer-backup.json.".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &info, &sfmt, &D2D_RECT_F { left: cx, top: py + 354.0, right: cx + cw, bottom: py + 412.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let bw = (cw - 12.0) * 0.5;
            let b1 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx, top: py + ph - 98.0, right: cx + bw, bottom: py + ph - 54.0 },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            let b2 = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx + bw + 12.0, top: py + ph - 98.0, right: cx + cw, bottom: py + ph - 54.0 },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            let b1_hov = self.hovered_zone == Some(60);
            let b2_hov = self.hovered_zone == Some(61);
            dc.FillRoundedRectangle(&b1, &white);
            if b1_hov {
                dc.DrawRoundedRectangle(&b1, &red, 2.0, None);
            }
            dc.FillRoundedRectangle(&b2, if b2_hov { &red } else { &card });
            dc.DrawRoundedRectangle(&b2, &red, 1.3, None);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let t1: Vec<u16> = "TERAPKAN OPTIMIZER RAM".encode_utf16().collect();
                let t2: Vec<u16> = "PULIHKAN DEFAULT WINDOWS".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &t1, &bfmt, &b1.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &t2, &bfmt, &b2.rect, if b2_hov { &white } else { &red }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let st: Vec<u16> = self.status_line.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &st, &mfmt, &D2D_RECT_F { left: cx, top: py + ph - 40.0, right: cx + cw, bottom: py + ph - 16.0 }, &green, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customize_studio_switches_lock_clock_sidebar_and_drags_opacity() {
        let cfg = AppConfig::default();
        let mut studio = CustomizeStudio::new(1920, 1080, &cfg);
        studio.open_panel();
        let (px, py, pw, _) = studio.panel_rect();
        let cx = px + 210.0;
        let cw = pw - 234.0;

        // Sidebar item 2 click selects section 2
        let _ = studio.hit_test_click(px + 60.0, py + 108.0 + 2.0 * 40.0 + 16.0);
        assert_eq!(studio.active_section, 2);

        // Lockscreen clock style middle button selects DotMatrix
        assert_eq!(
            studio.hit_test_click(cx + cw * 0.5, py + 296.0),
            CustomizeAction::SetLockClockStyle(LockClockStyle::DotMatrix)
        );
        assert_eq!(studio.lock_clock_style, LockClockStyle::DotMatrix);

        // Opacity slider click + drag scrubs smoothly
        let act = studio.hit_test_click(cx + cw * 0.5, py + 180.0);
        assert!(matches!(act, CustomizeAction::SetDockOpacity(_)));
        assert!(studio.dragging_opacity);
        let (dirty, drag_act) = studio.on_mouse_move(cx + cw * 0.9, py + 180.0);
        assert!(dirty);
        assert!(matches!(drag_act, CustomizeAction::SetDockOpacity(v) if v > 0.85));
        studio.on_mouse_up();
        assert!(!studio.dragging_opacity);
    }
}
