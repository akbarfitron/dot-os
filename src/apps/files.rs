//! Nothing File Manager — Native True-Black Replacement for Windows File Explorer.

use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::config::COLOR_NOTHING_RED;
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileManagerAction {
    None,
    OpenExternal(String),
}

#[derive(Debug, Clone)]
pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct NothingFileManager {
    pub open: bool,
    pub current_dir: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub scroll_offset: usize,
    pub selected_idx: Option<usize>,
    pub anim: Spring1D,
    screen_w: u32,
    screen_h: u32,
}

impl NothingFileManager {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let home = user_profile_dir();
        let mut fm = Self {
            open: false,
            current_dir: home,
            entries: Vec::new(),
            scroll_offset: 0,
            selected_idx: None,
            anim: Spring1D::new(0.0),
            screen_w,
            screen_h,
        };
        fm.reload();
        fm
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.reload();
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn navigate_to(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.current_dir = dir;
            self.scroll_offset = 0;
            self.selected_idx = None;
            self.reload();
        }
    }

    pub fn navigate_up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.navigate_to(parent.to_path_buf());
        }
    }

    pub fn scroll(&mut self, delta_rows: isize) {
        let max_off = self.entries.len().saturating_sub(10);
        if delta_rows < 0 {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta_rows) as usize);
        } else {
            self.scroll_offset = (self.scroll_offset + delta_rows as usize).min(max_off);
        }
    }

    pub fn reload(&mut self) {
        self.entries = read_dir_sorted(&self.current_dir);
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 980.0_f32.min((self.screen_w as f32 - 48.0).max(640.0));
        let h = 640.0_f32.min((self.screen_h as f32 - 96.0).max(460.0));
        let x = (self.screen_w as f32 - w) * 0.5;
        let y = (self.screen_h as f32 - h) * 0.5;
        (x, y.max(24.0), w, h)
    }

    fn sidebar_places() -> Vec<(&'static str, PathBuf)> {
        let home = user_profile_dir();
        let mut places = vec![
            ("Desktop", home.join("Desktop")),
            ("Downloads", home.join("Downloads")),
            ("Documents", home.join("Documents")),
            ("Pictures", home.join("Pictures")),
            ("Drive C:", PathBuf::from(r"C:\")),
        ];
        if Path::new(r"F:\").exists() {
            places.push(("Drive F:", PathBuf::from(r"F:\")));
        } else if Path::new(r"D:\").exists() {
            places.push(("Drive D:", PathBuf::from(r"D:\")));
        }
        places
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> FileManagerAction {
        if !self.open {
            return FileManagerAction::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return FileManagerAction::None;
        }
        // Close button top-right
        if x >= px + pw - 46.0 && y <= py + 44.0 {
            self.close();
            return FileManagerAction::None;
        }
        // "Buka di Explorer" button in header
        if x >= px + pw - 196.0 && x < px + pw - 52.0 && y >= py + 12.0 && y <= py + 38.0 {
            return FileManagerAction::OpenExternal(self.current_dir.to_string_lossy().into_owned());
        }
        // Up button (left of path bar)
        if x >= px + 206.0 && x <= px + 266.0 && y >= py + 54.0 && y <= py + 86.0 {
            self.navigate_up();
            return FileManagerAction::None;
        }
        // Sidebar quick places
        if x >= px + 14.0 && x <= px + 186.0 && y >= py + 104.0 {
            let idx = ((y - (py + 104.0)) / 38.0) as usize;
            let places = Self::sidebar_places();
            if let Some((_, target)) = places.get(idx) {
                self.navigate_to(target.clone());
            }
            return FileManagerAction::None;
        }
        // Scroll buttons at bottom-right
        if y >= py + ph - 40.0 && x >= px + pw - 140.0 {
            if x < px + pw - 78.0 {
                self.scroll(-5);
            } else {
                self.scroll(5);
            }
            return FileManagerAction::None;
        }
        // File/Folder list rows (starting at py + 104.0, row height 44px)
        if x >= px + 206.0 && x <= px + pw - 20.0 && y >= py + 104.0 && y <= py + ph - 46.0 {
            let row = ((y - (py + 104.0)) / 44.0) as usize;
            let idx = self.scroll_offset + row;
            if let Some(entry) = self.entries.get(idx).cloned() {
                if entry.is_dir {
                    self.navigate_to(entry.path);
                } else {
                    self.selected_idx = Some(idx);
                    return FileManagerAction::OpenExternal(
                        entry.path.to_string_lossy().into_owned(),
                    );
                }
            }
        }
        FileManagerAction::None
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py + (1.0 - alpha) * 14.0;

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(sb_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E13, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Sidebar
            let sbr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 1.0, top: py + 46.0, right: px + 194.0, bottom: py + ph - 1.0 },
                radiusX: 22.0,
                radiusY: 22.0,
            };
            dc.FillRoundedRectangle(&sbr, &sb_bg);

            // Top bar
            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 26.0, y: py + 24.0 }, radiusX: 4.0, radiusY: 4.0 }, &red);
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 12.5, true, false) {
                let h: Vec<u16> = "NOTHING FILES  ·  FILE MANAGER".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &h, &nfmt, &D2D_RECT_F { left: px + 38.0, top: py + 14.0, right: px + 380.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let ext_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 194.0, top: py + 12.0, right: px + pw - 54.0, bottom: py + 36.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&ext_btn, &card);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let et: Vec<u16> = "EXPLORER WIN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &et, &mfmt, &ext_btn.rect, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let cl: Vec<u16> = "×".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &cl, &mfmt, &D2D_RECT_F { left: px + pw - 42.0, top: py + 12.0, right: px + pw - 14.0, bottom: py + 36.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Sidebar Title + Places
            if let Ok(sfmt) = fonts.format(FONT_SERIF, 22.0, false, false) {
                let t: Vec<u16> = "Berkas".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &t, &sfmt, &D2D_RECT_F { left: px + 20.0, top: py + 58.0, right: px + 180.0, bottom: py + 92.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            let pfmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
            for (i, (label, path)) in Self::sidebar_places().iter().enumerate() {
                let ry = py + 104.0 + i as f32 * 38.0;
                let active = self.current_dir == *path;
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + 14.0, top: ry, right: px + 182.0, bottom: ry + 32.0 },
                    radiusX: 16.0,
                    radiusY: 16.0,
                };
                if active {
                    dc.FillRoundedRectangle(&pr, &white);
                }
                if let Some(ref fmt) = pfmt {
                    let lu: Vec<u16> = label.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &lu, fmt, &D2D_RECT_F { left: px + 28.0, top: ry + 7.0, right: px + 174.0, bottom: ry + 27.0 }, if active { &black } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Path Bar + Up Button
            let up_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 208.0, top: py + 54.0, right: px + 266.0, bottom: py + 86.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&up_rr, &card);
            dc.DrawRoundedRectangle(&up_rr, &border, 1.0, None);
            let path_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 276.0, top: py + 54.0, right: px + pw - 22.0, bottom: py + 86.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&path_rr, &card);
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let up: Vec<u16> = "↑ ATAS".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &up, &mfmt, &up_rr.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(mfmt) = fonts.format(FONT_MONO, 11.0, false, false) {
                let pstr = self.current_dir.to_string_lossy();
                let pu: Vec<u16> = pstr.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &pu, &mfmt, &D2D_RECT_F { left: px + 292.0, top: py + 62.0, right: px + pw - 34.0, bottom: py + 82.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Entries List
            let max_rows = (((ph - 152.0) / 44.0).floor() as usize).max(1);
            let sz_fmt = fonts.format(FONT_MONO, 10.0, false, false).ok();
            for (slot, entry) in self.entries.iter().skip(self.scroll_offset).take(max_rows).enumerate() {
                let ry = py + 104.0 + slot as f32 * 44.0;
                let row_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + 208.0, top: ry, right: px + pw - 22.0, bottom: ry + 38.0 },
                    radiusX: 12.0,
                    radiusY: 12.0,
                };
                let is_sel = self.selected_idx == Some(self.scroll_offset + slot);
                dc.FillRoundedRectangle(&row_rr, if is_sel { &white } else { &card });
                let ico = if entry.is_dir { "files" } else { "notes" };
                svgs.draw_icon(dc, ico, px + 220.0, ry + 10.0, 18.0, if is_sel { "#000000" } else { "#FFFFFF" });
                if let Some(ref fmt) = pfmt {
                    let nu: Vec<u16> = entry.name.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: px + 248.0, top: ry + 10.0, right: px + pw - 140.0, bottom: ry + 30.0 }, if is_sel { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                if let Some(ref fmt) = sz_fmt {
                    let meta = if entry.is_dir {
                        "FOLDER".to_string()
                    } else {
                        format_size(entry.size_bytes)
                    };
                    let mu: Vec<u16> = meta.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(dc, &mu, fmt, &D2D_RECT_F { left: px + pw - 130.0, top: ry + 12.0, right: px + pw - 32.0, bottom: ry + 30.0 }, if is_sel { &black } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            // Footer status + pagination buttons
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                let st: Vec<u16> = format!("{} ITEM  ·  KLIK FOLDER/FILE UNTUK BUKA  ·  ESC TUTUP", self.entries.len()).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &st, &mfmt, &D2D_RECT_F { left: px + 210.0, top: py + ph - 34.0, right: px + pw - 150.0, bottom: py + ph - 14.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                let pg: Vec<u16> = "▲ NAIK   ▼ TURUN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &pg, &mfmt, &D2D_RECT_F { left: px + pw - 142.0, top: py + ph - 34.0, right: px + pw - 22.0, bottom: py + ph - 14.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

fn user_profile_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

pub fn read_dir_sorted(dir: &Path) -> Vec<DirEntryItem> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten().take(300) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('$') {
            continue;
        }
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        out.push(DirEntryItem {
            name,
            path,
            is_dir,
            size_bytes,
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_file_sizes_human_readably() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }
}
