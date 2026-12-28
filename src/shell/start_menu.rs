//! Nothing Start Menu (Category View — Redesign of Windows 11 Start Menu with 100% authentic Nothing SVGs).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};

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
    pub hovered_pinned: Option<usize>,
    pub hovered_cat_sub: Option<(usize, usize)>,
    pub hovered_search: bool,
    pub hovered_customize: bool,
    pub hovered_lock: bool,
    user_name: String,
    user_initials: String,
    screen_w: u32,
    screen_h: u32,
}

const PINNED: [(&str, &str, &str); 8] = [
    ("files", "Explorer", "explorer.exe"),
    ("settings", "Setelan", "ms-settings:"),
    ("browser", "Browser", "https://www.google.com"),
    ("calculator", "Kalkulator", "calc.exe"),
    ("clock", "Jam", "ms-clock:"),
    ("notes", "Notepad", "notepad.exe"),
    ("gallery", "Galeri", "ms-photos:"),
    ("terminal", "Terminal", "wt.exe"),
];

const CATEGORIES: [(&str, [(&str, &str, &str); 4]); 8] = [
    (
        "Produktivitas",
        [
            ("browser", "Browser", "https://www.google.com"),
            ("files", "Files", "explorer.exe"),
            ("notes", "Catatan", "notepad.exe"),
            ("calendar", "Kalender", "outlookcal:"),
        ],
    ),
    (
        "Kreatif",
        [
            ("photoshop", "Photoshop", "Photoshop.exe"),
            ("premiere", "Premiere Pro", "Adobe Premiere Pro.exe"),
            ("after_effects", "After Effects", "AfterFX.exe"),
            ("blender", "Blender", "blender.exe"),
        ],
    ),
    (
        "Utilitas",
        [
            ("calculator", "Kalkulator", "calc.exe"),
            ("settings", "Setelan", "ms-settings:"),
            ("snipping_tool", "Snipping Tool", "SnippingTool.exe"),
            ("archive_7zip", "7-Zip", "7zFM.exe"),
        ],
    ),
    (
        "Developer",
        [
            ("terminal", "Terminal", "wt.exe"),
            ("git", "Git Bash", "git-bash.exe"),
            ("chatgpt", "ChatGPT", "https://chatgpt.com"),
            ("powershell", "PowerShell", "powershell.exe"),
        ],
    ),
    (
        "Komunikasi",
        [
            ("whatsapp", "WhatsApp", "whatsapp:"),
            ("discord", "Discord", "discord:"),
            ("linkedin", "LinkedIn", "https://linkedin.com"),
            ("teamviewer", "TeamViewer", "TeamViewer.exe"),
        ],
    ),
    (
        "Hiburan",
        [
            ("music", "Musik", "mswindowsmusic:"),
            ("vlc_media", "VLC Media", "vlc.exe"),
            ("gallery", "Galeri", "ms-photos:"),
            ("recorder", "Rekam Suara", "ms-callrecording:"),
        ],
    ),
    (
        "Game",
        [
            ("steam", "Steam", "steam://open/main"),
            ("valorant", "Riot Client", "riotclient:"),
            ("rockstar", "Xbox Gaming", "ms-settings:gaming-gamebar"),
            ("xbox", "Xbox", "xbox:"),
        ],
    ),
    (
        "Sistem",
        [
            ("monitor", "Task Manager", "taskmgr.exe"),
            ("nvidia", "Display Settings", "ms-settings:display"),
            ("tailscale", "Network", "ms-settings:network"),
            ("lock", "Kunci Layar", "lock"),
        ],
    ),
];

fn detect_user_identity() -> (String, String) {
    let raw = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Nothing User".to_string());
    let mut chars = Vec::new();
    for word in raw.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if let Some(ch) = word.chars().next() {
            chars.push(ch.to_ascii_uppercase());
            if chars.len() == 2 {
                break;
            }
        }
    }
    if chars.len() < 2 {
        for ch in raw.chars().filter(|c| c.is_alphanumeric()).skip(chars.len()) {
            chars.push(ch.to_ascii_uppercase());
            if chars.len() == 2 {
                break;
            }
        }
    }
    let initials: String = if chars.is_empty() {
        "NU".to_string()
    } else {
        chars.into_iter().collect()
    };
    (raw, initials)
}

impl StartMenuOverlay {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let (user_name, user_initials) = detect_user_identity();
        Self {
            open: false,
            anim: Spring1D::new(0.0),
            hovered_pinned: None,
            hovered_cat_sub: None,
            hovered_search: false,
            hovered_customize: false,
            hovered_lock: false,
            user_name,
            user_initials,
            screen_w,
            screen_h,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.clear_hover();
        }
        self.anim.set_target(if self.open { 1.0 } else { 0.0 });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_hover();
        self.anim.set_target(0.0);
    }

    fn clear_hover(&mut self) {
        self.hovered_pinned = None;
        self.hovered_cat_sub = None;
        self.hovered_search = false;
        self.hovered_customize = false;
        self.hovered_lock = false;
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 780.0_f32.min((self.screen_w as f32 - 40.0).max(560.0));
        let h = 680.0_f32.min((self.screen_h as f32 - 120.0).max(520.0));
        let x = ((self.screen_w as f32) - w) * 0.5;
        let y = ((self.screen_h as f32) - h) * 0.45;
        (x, y.max(54.0), w, h)
    }

    /// Computes exact `(ci, si)` category card & 2x2 sub-icon quadrant for `(x, y)`.
    fn hit_test_category_sub(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let (px, py, pw, ph) = self.panel_rect();
        let gap = 14.0;
        let fw = (pw - 48.0 - gap * 3.0) / 4.0;
        let fh = (ph - 304.0 - gap) / 2.0;
        let box_h = fh - 22.0;

        for ci in 0..CATEGORIES.len() {
            let col = (ci % 4) as f32;
            let row = (ci / 4) as f32;
            let fx = px + 24.0 + col * (fw + gap);
            let fy = py + 214.0 + row * (fh + gap);
            if x >= fx && x <= fx + fw && y >= fy && y <= fy + box_h {
                let sc = if x < fx + fw * 0.5 { 0usize } else { 1usize };
                let sr = if y < fy + box_h * 0.5 { 0usize } else { 1usize };
                return Some((ci, sr * 2 + sc));
            }
        }
        None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let mut next_pinned = None;
        let mut next_cat_sub = None;
        let mut next_search = false;
        let mut next_customize = false;
        let mut next_lock = false;

        if self.open {
            let (px, py, pw, ph) = self.panel_rect();
            if x >= px && x <= px + pw && y >= py && y <= py + ph {
                if x >= px + 24.0 && x <= px + pw - 24.0 && y >= py + 20.0 && y <= py + 62.0 {
                    next_search = true;
                } else if y >= py + ph - 64.0 {
                    let lcx = px + pw - 42.0;
                    let lcy = py + ph - 32.0;
                    if (x - lcx).hypot(y - lcy) <= 20.0 {
                        next_lock = true;
                    } else if x >= px + pw - 236.0
                        && x <= px + pw - 78.0
                        && y >= py + ph - 48.0
                        && y <= py + ph - 16.0
                    {
                        next_customize = true;
                    }
                } else if y >= py + 92.0 && y <= py + 178.0 && x >= px + 24.0 && x <= px + pw - 24.0
                {
                    let col_w = (pw - 48.0) / 8.0;
                    let idx = ((x - (px + 24.0)) / col_w) as isize;
                    if (0..8).contains(&idx) {
                        next_pinned = Some(idx as usize);
                    }
                } else {
                    next_cat_sub = self.hit_test_category_sub(x, y);
                }
            }
        }

        if next_pinned != self.hovered_pinned
            || next_cat_sub != self.hovered_cat_sub
            || next_search != self.hovered_search
            || next_customize != self.hovered_customize
            || next_lock != self.hovered_lock
        {
            self.hovered_pinned = next_pinned;
            self.hovered_cat_sub = next_cat_sub;
            self.hovered_search = next_search;
            self.hovered_customize = next_customize;
            self.hovered_lock = next_lock;
            true
        } else {
            false
        }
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
        if y >= py + 92.0 && y <= py + 178.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
            let col_w = (pw - 48.0) / 8.0;
            let idx = ((x - (px + 24.0)) / col_w) as isize;
            if (0..8).contains(&idx) {
                return StartMenuAction::Launch(PINNED[idx as usize].2.to_string());
            }
        }
        // Category 4x2 grid -> exact 2x2 sub-quadrant hit-test
        if let Some((ci, si)) = self.hit_test_category_sub(x, y) {
            let target = CATEGORIES[ci].1[si].2;
            if target == "lock" {
                return StartMenuAction::LockScreen;
            }
            return StartMenuAction::Launch(target.to_string());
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
            let Ok(hover_border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.50 * alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x141418, alpha), None) else { return };
            let Ok(card_hover) = dc.CreateSolidColorBrush(&hex_color(0x1B1B22, alpha), None) else { return };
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
            dc.FillRoundedRectangle(&sr, if self.hovered_search { &card_hover } else { &card });
            dc.DrawRoundedRectangle(&sr, if self.hovered_search { &hover_border } else { &border }, if self.hovered_search { 1.3 } else { 1.0 }, None);
            if let Ok(sfmt) = fonts.format(FONT_SANS, 12.5, false, false) {
                let _ = sfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let q: Vec<u16> = "●   Cari aplikasi, pengaturan, dan dokumen...   (Klik atau Alt+Space)".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &q, &sfmt, &D2D_RECT_F { left: px + 44.0, top: py + 20.0, right: px + pw - 44.0, bottom: py + 62.0 }, if self.hovered_search { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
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
                let hovered = self.hovered_pinned == Some(i);
                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 24.0, radiusY: 24.0 }, if hovered { &white } else { &circ });
                dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 24.0, radiusY: 24.0 }, if hovered { &red } else { &border }, if hovered { 1.6 } else { 1.0 }, None);
                svgs.draw_icon_alpha(dc, svg_nm, cx - 12.0, cy - 12.0, 24.0, if hovered { "#000000" } else { "#FFFFFF" }, alpha);
                if let Some(ref fmt) = lbl_fmt {
                    let lu: Vec<u16> = lbl.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &D2D_RECT_F { left: cx - 42.0, top: cy + 28.0, right: cx + 42.0, bottom: cy + 46.0 }, if hovered { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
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
                let cat_hovered = self.hovered_cat_sub.map(|(hc, _)| hc == ci).unwrap_or(false);
                let cr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: fx, top: fy, right: fx + fw, bottom: fy + box_h },
                    radiusX: 20.0,
                    radiusY: 20.0,
                };
                dc.FillRoundedRectangle(&cr, if cat_hovered { &card_hover } else { &card });
                dc.DrawRoundedRectangle(&cr, if cat_hovered { &hover_border } else { &border }, 1.0, None);

                let mut active_label = *cname;
                for (si, (svg_nm, app_lbl, _)) in cicons.iter().enumerate() {
                    let sc = (si % 2) as f32;
                    let sr = (si / 2) as f32;
                    let icx = fx + fw * (0.29 + sc * 0.42);
                    let icy = fy + box_h * (0.29 + sr * 0.42);
                    let sub_hovered = self.hovered_cat_sub == Some((ci, si));
                    if sub_hovered {
                        active_label = app_lbl;
                    }
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 21.0, radiusY: 21.0 }, if sub_hovered { &white } else { &circ });
                    if sub_hovered {
                        dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 21.0, radiusY: 21.0 }, &red, 1.6, None);
                    }
                    svgs.draw_icon_alpha(dc, svg_nm, icx - 10.5, icy - 10.5, 21.0, if sub_hovered { "#000000" } else { "#FFFFFF" }, alpha);
                }
                if let Some(ref fmt) = lbl_fmt {
                    let cu: Vec<u16> = active_label.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &cu, fmt, &D2D_RECT_F { left: fx, top: fy + box_h + 4.0, right: fx + fw, bottom: fy + fh }, if cat_hovered { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Bottom Footer (Dynamic OS User + Customize Nothing + Lock)
            let fr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 1.0, top: py + ph - 64.0, right: px + pw - 1.0, bottom: py + ph - 1.0 },
                radiusX: 24.0,
                radiusY: 24.0,
            };
            dc.FillRoundedRectangle(&fr, &foot_bg);
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 44.0, y: py + ph - 32.0 }, radiusX: 16.0, radiusY: 16.0 }, &white);
            if let Ok(afmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let af: Vec<u16> = self.user_initials.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &af, &afmt, &D2D_RECT_F { left: px + 28.0, top: py + ph - 48.0, right: px + 60.0, bottom: py + ph - 16.0 }, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(nfmt) = fonts.format(FONT_SANS, 12.5, true, false) {
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let nm: Vec<u16> = self.user_name.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &nm, &nfmt, &D2D_RECT_F { left: px + 70.0, top: py + ph - 48.0, right: px + 280.0, bottom: py + ph - 16.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Customize Nothing pill button
            let cbtn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 236.0, top: py + ph - 48.0, right: px + pw - 78.0, bottom: py + ph - 16.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&cbtn, if self.hovered_customize { &white } else { &circ });
            dc.DrawRoundedRectangle(&cbtn, if self.hovered_customize { &red } else { &border }, if self.hovered_customize { 1.4 } else { 1.0 }, None);
            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let bt: Vec<u16> = "CUSTOMIZE NOTHING".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &bt, &bfmt, &cbtn.rect, if self.hovered_customize { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Red Lock circle button
            let lcx = px + pw - 42.0;
            let lcy = py + ph - 32.0;
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: lcx, y: lcy }, radiusX: 17.0, radiusY: 17.0 }, if self.hovered_lock { &white } else { &red });
            if self.hovered_lock {
                dc.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: lcx, y: lcy }, radiusX: 17.0, radiusY: 17.0 }, &red, 1.8, None);
            }
            svgs.draw_icon_alpha(dc, "lock", lcx - 9.0, lcy - 9.0, 18.0, if self.hovered_lock { "#000000" } else { "#FFFFFF" }, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_category_quadrants_launch_distinct_targets_and_lock() {
        let mut sm = StartMenuOverlay::new(1920, 1080);
        sm.open = true;
        let (px, py, pw, ph) = sm.panel_rect();
        let gap = 14.0;
        let fw = (pw - 48.0 - gap * 3.0) / 4.0;
        let fh = (ph - 304.0 - gap) / 2.0;
        let box_h = fh - 22.0;

        // Category 0 ("Produktivitas"): all 4 quadrants return their own distinct targets
        let fx0 = px + 24.0;
        let fy0 = py + 214.0;
        let q0 = sm.hit_test_click(fx0 + fw * 0.25, fy0 + box_h * 0.25);
        let q1 = sm.hit_test_click(fx0 + fw * 0.75, fy0 + box_h * 0.25);
        let q2 = sm.hit_test_click(fx0 + fw * 0.25, fy0 + box_h * 0.75);
        let q3 = sm.hit_test_click(fx0 + fw * 0.75, fy0 + box_h * 0.75);
        assert_eq!(q0, StartMenuAction::Launch("https://www.google.com".into()));
        assert_eq!(q1, StartMenuAction::Launch("explorer.exe".into()));
        assert_eq!(q2, StartMenuAction::Launch("notepad.exe".into()));
        assert_eq!(q3, StartMenuAction::Launch("outlookcal:".into()));

        // Category 7 ("Sistem"), quadrant 3 ("lock") -> StartMenuAction::LockScreen
        let fx7 = px + 24.0 + 3.0 * (fw + gap);
        let fy7 = py + 214.0 + (fh + gap);
        assert_eq!(
            sm.hit_test_click(fx7 + fw * 0.75, fy7 + box_h * 0.75),
            StartMenuAction::LockScreen
        );
    }
}
