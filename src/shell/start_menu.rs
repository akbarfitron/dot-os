//! Nothing Start Menu (Category View — Redesign of Windows 11 Start Menu with 100% authentic Nothing SVGs).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_SANS};
use crate::motion::Spring1D;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartMenuAction {
    None,
    Launch(String),
    OpenCustomize,
    LockScreen,
    OpenSpotlight,
}

#[derive(Debug, Clone)]
pub struct StartMenuOverlay {
    pub open: bool,
    pub anim: Spring1D,
    screen_w: u32,
    screen_h: u32,
}

const PINNED: [(&str, &str, &str); 8] = [
    ("files", "Explorer", "explorer.exe"),
    ("settings", "Setelan", "ms-settings:"),
    ("browser", "Browser", "brave.exe"),
    ("calculator", "Kalkulator", "calc.exe"),
    ("clock", "Jam", "ms-clock:"),
    ("notes", "Notepad", "notepad.exe"),
    ("gallery", "Galeri", "ms-photos:"),
    ("terminal", "Terminal", "wt.exe"),
];

const CATEGORIES: [(&str, [(&str, &str); 4]); 8] = [
    ("Produktivitas", [("browser", "brave.exe"), ("files", "explorer.exe"), ("notes", "notepad.exe"), ("calendar", "outlookcal:")]),
    ("Kreatif", [("photoshop", "Photoshop.exe"), ("premiere", "Adobe Premiere Pro.exe"), ("after_effects", "AfterFX.exe"), ("blender", "blender.exe")]),
    ("Utilitas", [("calculator", "calc.exe"), ("settings", "ms-settings:"), ("snipping_tool", "ms-screenclip:"), ("archive_7zip", "7zFM.exe")]),
    ("Developer", [("terminal", "wt.exe"), ("git", "git-bash.exe"), ("chatgpt", "https://chatgpt.com"), ("powershell", "powershell.exe")]),
    ("Komunikasi", [("whatsapp", "whatsapp:"), ("discord", "discord:"), ("linkedin", "https://linkedin.com"), ("teamviewer", "TeamViewer.exe")]),
    ("Hiburan", [("music", "spotify:"), ("vlc_media", "vlc.exe"), ("gallery", "ms-photos:"), ("recorder", "ms-callrecording:")]),
    ("Game", [("steam", "steam://open/main"), ("valorant", "riotclient:"), ("rockstar", "Rockstar Games Launcher"), ("xbox", "xbox:")]),
    ("Sistem", [("monitor", "taskmgr.exe"), ("nvidia", "NVIDIA App"), ("tailscale", "tailscale-ipn.exe"), ("lock", "lock")]),
];

impl StartMenuOverlay {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            screen_w,
            screen_h,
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
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 780.0_f32.min((self.screen_w as f32 - 40.0).max(560.0));
        let h = 680.0_f32.min((self.screen_h as f32 - 120.0).max(520.0));
        let x = ((self.screen_w as f32) - w) * 0.5;
        let y = ((self.screen_h as f32) - h) * 0.45;
        (x, y.max(54.0), w, h)
    }

    pub fn hit_test_click(&self, x: f32, y: f32) -> StartMenuAction {
        if !self.open {
            return StartMenuAction::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return StartMenuAction::None;
        }
        // Search bar click -> Open Spotlight
        if y >= py + 18.0 && y <= py + 64.0 {
            return StartMenuAction::OpenSpotlight;
        }
        // Footer buttons (Customize Nothing & Lock)
        if y >= py + ph - 64.0 {
            if x >= px + pw - 68.0 {
                return StartMenuAction::LockScreen;
            }
            if x >= px + pw - 238.0 {
                return StartMenuAction::OpenCustomize;
            }
            return StartMenuAction::None;
        }
        // Pinned 8 icons row
        if y >= py + 92.0 && y <= py + 178.0 {
            let col_w = (pw - 48.0) / 8.0;
            let idx = ((x - (px + 24.0)) / col_w) as isize;
            if (0..8).contains(&idx) {
                return StartMenuAction::Launch(PINNED[idx as usize].2.to_string());
            }
        }
        // Category 4x2 grid
        if y >= py + 214.0 && y <= py + ph - 76.0 {
            let cell_w = (pw - 48.0) / 4.0;
            let cell_h = (ph - 300.0) / 2.0;
            let col = ((x - (px + 24.0)) / cell_w) as isize;
            let row = ((y - (py + 214.0)) / cell_h) as isize;
            if (0..4).contains(&col) && (0..2).contains(&row) {
                let ci = (row * 4 + col) as usize;
                return StartMenuAction::Launch(CATEGORIES[ci].1[0].1.to_string());
            }
        }
        StartMenuAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 18.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x0A0A0D, 0.94 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x141418, alpha), None) else { return };
            let Ok(circ) = dc.CreateSolidColorBrush(&hex_color(0x1E1E24, alpha), None) else { return };
            let Ok(foot_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E12, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            // Outer Panel
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Search Pill
            let sr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 24.0, top: py + 20.0, right: px + pw - 24.0, bottom: py + 62.0 },
                radiusX: 21.0,
                radiusY: 21.0,
            };
            dc.FillRoundedRectangle(&sr, &card);
            dc.DrawRoundedRectangle(&sr, &border, 1.0, None);
            if let Ok(sfmt) = fonts.format(FONT_SANS, 12.5, false, false) {
                let q: Vec<u16> = "●   Cari aplikasi, pengaturan, dan dokumen...   (Klik atau Alt+Space)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &q, &sfmt, &D2D_RECT_F { left: px + 44.0, top: py + 32.0, right: px + pw - 44.0, bottom: py + 54.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Pinned Row
            if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let h: Vec<u16> = "TERSEMAT  (PINNED)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 28.0, top: py + 76.0, right: px + 300.0, bottom: py + 92.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let h2: Vec<u16> = "SEMUA APLIKASI  ·  TAMPILAN: KATEGORI".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h2, &hfmt, &D2D_RECT_F { left: px + 28.0, top: py + 190.0, right: px + 460.0, bottom: py + 208.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            let col_w = (pw - 48.0) / 8.0;
            let lbl_fmt = fonts.format(FONT_SANS, 10.0, false, true).ok();
            for (i, (svg_nm, lbl, _)) in PINNED.iter().enumerate() {
                let cx = px + 24.0 + col_w * (i as f32 + 0.5);
                let cy = py + 126.0;
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 24.0, radiusY: 24.0 }, &circ);
                dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 24.0, radiusY: 24.0 }, &border, 1.0, None);
                svgs.draw_icon(dc, svg_nm, cx - 12.0, cy - 12.0, 24.0, "#FFFFFF");
                if let Some(ref fmt) = lbl_fmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &D2D_RECT_F { left: cx - 42.0, top: cy + 28.0, right: cx + 42.0, bottom: cy + 46.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // 4x2 Category Folders
            let gap = 14.0;
            let fw = (pw - 48.0 - gap * 3.0) / 4.0;
            let fh = (ph - 304.0 - gap) / 2.0;
            for (ci, (cname, cicons)) in CATEGORIES.iter().enumerate() {
                let col = (ci % 4) as f32;
                let row = (ci / 4) as f32;
                let fx = px + 24.0 + col * (fw + gap);
                let fy = py + 214.0 + row * (fh + gap);
                let box_h = fh - 22.0;
                let cr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: fx, top: fy, right: fx + fw, bottom: fy + box_h },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&cr, &card);
                dc.DrawRoundedRectangle(&cr, &border, 1.0, None);

                for (si, (svg_nm, _)) in cicons.iter().enumerate() {
                    let sc = (si % 2) as f32;
                    let sr = (si / 2) as f32;
                    let icx = fx + fw * (0.29 + sc * 0.42);
                    let icy = fy + box_h * (0.29 + sr * 0.42);
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 21.0, radiusY: 21.0 }, &circ);
                    svgs.draw_icon(dc, svg_nm, icx - 10.5, icy - 10.5, 21.0, "#FFFFFF");
                }
                if let Some(ref fmt) = lbl_fmt {
                    let cu: Vec<u16> = cname.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &cu, fmt, &D2D_RECT_F { left: fx, top: fy + box_h + 4.0, right: fx + fw, bottom: fy + fh }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Bottom Footer (Akbar Fitroni + Customize Nothing + Lock)
            let fr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 1.0, top: py + ph - 64.0, right: px + pw - 1.0, bottom: py + ph - 1.0 },
                radiusX: 24.0,
                radiusY: 24.0,
            };
            dc.FillRoundedRectangle(&fr, &foot_bg);
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 44.0, y: py + ph - 32.0 }, radiusX: 16.0, radiusY: 16.0 }, &white);
            if let Ok(afmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let af: Vec<u16> = "AF".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &af, &afmt, &D2D_RECT_F { left: px + 28.0, top: py + ph - 48.0, right: px + 60.0, bottom: py + ph - 16.0 }, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(nfmt) = fonts.format(FONT_SANS, 12.5, true, false) {
                let nm: Vec<u16> = "Akbar Fitroni".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &nm, &nfmt, &D2D_RECT_F { left: px + 70.0, top: py + ph - 42.0, right: px + 240.0, bottom: py + ph - 20.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Customize Nothing pill button
            let cbtn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 236.0, top: py + ph - 48.0, right: px + pw - 78.0, bottom: py + ph - 16.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&cbtn, &circ);
            dc.DrawRoundedRectangle(&cbtn, &border, 1.0, None);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let bt: Vec<u16> = "CUSTOMIZE NOTHING".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &bt, &bfmt, &cbtn.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Red Lock circle button
            let lcx = px + pw - 42.0;
            let lcy = py + ph - 32.0;
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: lcx, y: lcy }, radiusX: 17.0, radiusY: 17.0 }, &red);
            svgs.draw_icon(dc, "lock", lcx - 9.0, lcy - 9.0, 18.0, "#FFFFFF");
        }
    }
}
