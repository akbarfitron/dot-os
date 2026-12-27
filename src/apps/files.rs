//! Nothing File Manager — Native True-Black Replacement for Windows File Explorer.

use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::config::{FontMode, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

const LIST_TOP_OFFSET: f32 = 98.0;
const FOOTER_HEIGHT: f32 = 48.0;
const ROW_PITCH: f32 = 42.0;
const ROW_HEIGHT: f32 = 36.0;
const MAX_SEARCH_CHARS: usize = 64;

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lp_directory_name: PCWSTR,
        lp_free_bytes_available_to_caller: *mut u64,
        lp_total_number_of_bytes: *mut u64,
        lp_total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskTelemetry {
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl DiskTelemetry {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }

    pub fn used_ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes() as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FilesHover {
    #[default]
    None,
    Close,
    ExplorerBtn,
    Back,
    Forward,
    Up,
    ClearSearch,
    Sidebar(usize),
    Row(usize),
    PageUp,
    PageDown,
}

#[derive(Debug, Clone)]
pub struct NothingFileManager {
    pub open: bool,
    pub current_dir: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub scroll_offset: usize,
    pub selected_idx: Option<usize>,
    pub anim: Spring1D,
    pub search_query: String,
    back_stack: Vec<PathBuf>,
    forward_stack: Vec<PathBuf>,
    font_mode: FontMode,
    hover: FilesHover,
    disk_telemetry: Option<DiskTelemetry>,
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
            search_query: String::new(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            font_mode: FontMode::default(),
            hover: FilesHover::None,
            disk_telemetry: None,
            screen_w,
            screen_h,
        };
        fm.reload();
        fm
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.hover = FilesHover::None;
        self.reload();
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hover = FilesHover::None;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn set_font_mode(&mut self, mode: FontMode) {
        self.font_mode = mode;
    }

    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }

    pub fn navigate_to(&mut self, dir: PathBuf) {
        if !dir.is_dir() {
            return;
        }
        if dir != self.current_dir {
            self.back_stack.push(self.current_dir.clone());
            if self.back_stack.len() > 64 {
                self.back_stack.remove(0);
            }
            self.forward_stack.clear();
        }
        self.current_dir = dir;
        self.search_query.clear();
        self.scroll_offset = 0;
        self.selected_idx = None;
        self.reload();
    }

    pub fn navigate_up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.navigate_to(parent.to_path_buf());
        }
    }

    pub fn navigate_back(&mut self) {
        if let Some(prev) = self.back_stack.pop() {
            if prev.is_dir() {
                self.forward_stack.push(self.current_dir.clone());
                self.current_dir = prev;
                self.search_query.clear();
                self.scroll_offset = 0;
                self.selected_idx = None;
                self.reload();
            }
        }
    }

    pub fn navigate_forward(&mut self) {
        if let Some(next) = self.forward_stack.pop() {
            if next.is_dir() {
                self.back_stack.push(self.current_dir.clone());
                self.current_dir = next;
                self.search_query.clear();
                self.scroll_offset = 0;
                self.selected_idx = None;
                self.reload();
            }
        }
    }

    pub fn visible_rows(&self) -> usize {
        let (_, _, _, ph) = self.panel_rect();
        let avail = (ph - LIST_TOP_OFFSET - FOOTER_HEIGHT).max(ROW_PITCH);
        ((avail / ROW_PITCH).floor() as usize).max(1)
    }

    pub fn filtered_entries(&self) -> Vec<&DirEntryItem> {
        let q = self.search_query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|e| e.name.to_lowercase().contains(&q))
            .collect()
    }

    pub fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.search_query.chars().count() < MAX_SEARCH_CHARS {
            self.search_query.push(ch);
            self.scroll_offset = 0;
            let count = self.filtered_entries().len();
            self.selected_idx = if count > 0 { Some(0) } else { None };
        }
    }

    pub fn backspace(&mut self) {
        if self.search_query.pop().is_some() {
            self.scroll_offset = 0;
            let count = self.filtered_entries().len();
            if let Some(idx) = self.selected_idx {
                if count == 0 {
                    self.selected_idx = None;
                } else if idx >= count {
                    self.selected_idx = Some(count - 1);
                }
            }
        } else {
            self.navigate_up();
        }
    }

    pub fn handle_escape(&mut self) {
        if !self.search_query.is_empty() {
            self.search_query.clear();
            self.scroll_offset = 0;
            self.selected_idx = None;
        } else {
            self.close();
        }
    }

    pub fn select_prev(&mut self) {
        let total = self.filtered_entries().len();
        if total == 0 {
            self.selected_idx = None;
            return;
        }
        let next = match self.selected_idx {
            Some(idx) => idx.saturating_sub(1),
            None => 0,
        };
        self.selected_idx = Some(next);
        self.ensure_selection_visible();
    }

    pub fn select_next(&mut self) {
        let total = self.filtered_entries().len();
        if total == 0 {
            self.selected_idx = None;
            return;
        }
        let next = match self.selected_idx {
            Some(idx) => (idx + 1).min(total - 1),
            None => 0,
        };
        self.selected_idx = Some(next);
        self.ensure_selection_visible();
    }

    pub fn activate_selected(&mut self) -> FileManagerAction {
        let Some(idx) = self.selected_idx else {
            return FileManagerAction::None;
        };
        let target = self.filtered_entries().get(idx).map(|e| (*e).clone());
        if let Some(entry) = target {
            if entry.is_dir {
                self.navigate_to(entry.path);
            } else {
                return FileManagerAction::OpenExternal(entry.path.to_string_lossy().into_owned());
            }
        }
        FileManagerAction::None
    }

    fn ensure_selection_visible(&mut self) {
        let Some(idx) = self.selected_idx else {
            return;
        };
        let vis = self.visible_rows();
        if idx < self.scroll_offset {
            self.scroll_offset = idx;
        } else if idx >= self.scroll_offset + vis {
            self.scroll_offset = idx + 1 - vis;
        }
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let total = self.filtered_entries().len();
        let vis = self.visible_rows();
        let max_off = total.saturating_sub(vis);
        if self.scroll_offset > max_off {
            self.scroll_offset = max_off;
        }
    }

    pub fn scroll(&mut self, delta_rows: isize) {
        let total = self.filtered_entries().len();
        let vis = self.visible_rows();
        let max_off = total.saturating_sub(vis);
        if delta_rows < 0 {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta_rows) as usize);
        } else {
            self.scroll_offset = (self.scroll_offset + delta_rows as usize).min(max_off);
        }
    }

    pub fn reload(&mut self) {
        self.entries = read_dir_sorted(&self.current_dir);
        self.disk_telemetry = query_disk_telemetry(&self.current_dir);
        self.clamp_scroll();
        let count = self.filtered_entries().len();
        if let Some(idx) = self.selected_idx {
            if count == 0 {
                self.selected_idx = None;
            } else if idx >= count {
                self.selected_idx = Some(count - 1);
            }
        }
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

    fn search_pill_width(pw: f32) -> f32 {
        (pw * 0.22).clamp(150.0, 208.0)
    }

    fn hit_target(&self, x: f32, y: f32) -> FilesHover {
        if !self.open {
            return FilesHover::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return FilesHover::None;
        }

        // Circular Close button (top-right)
        let close_cx = px + pw - 28.0;
        let close_cy = py + 23.0;
        if (x - close_cx).hypot(y - close_cy) <= 15.0 {
            return FilesHover::Close;
        }

        // "EXPLORER WIN" pill in header
        if in_rect(x, y, px + pw - 196.0, py + 11.0, px + pw - 56.0, py + 35.0) {
            return FilesHover::ExplorerBtn;
        }

        // Navigation toolbar: Back, Forward, Up, Clear Search
        let search_w = Self::search_pill_width(pw);
        if in_rect(x, y, px + 206.0, py + 52.0, px + 238.0, py + 84.0) {
            return FilesHover::Back;
        }
        if in_rect(x, y, px + 244.0, py + 52.0, px + 276.0, py + 84.0) {
            return FilesHover::Forward;
        }
        if in_rect(x, y, px + 282.0, py + 52.0, px + 344.0, py + 84.0) {
            return FilesHover::Up;
        }
        if !self.search_query.is_empty()
            && in_rect(
                x,
                y,
                px + pw - 20.0 - 28.0,
                py + 52.0,
                px + pw - 20.0,
                py + 84.0,
            )
            && search_w > 0.0
        {
            return FilesHover::ClearSearch;
        }

        // Sidebar quick places
        let places = Self::sidebar_places();
        if x >= px + 16.0 && x <= px + 186.0 && y >= py + 98.0 {
            let rel = y - (py + 98.0);
            let idx = (rel / 36.0) as usize;
            let in_pill = (rel % 36.0) <= 30.0;
            if in_pill && idx < places.len() {
                return FilesHover::Sidebar(idx);
            }
        }

        // Footer pagination buttons
        if in_rect(
            x,
            y,
            px + pw - 156.0,
            py + ph - 38.0,
            px + pw - 90.0,
            py + ph - 14.0,
        ) {
            return FilesHover::PageUp;
        }
        if in_rect(
            x,
            y,
            px + pw - 84.0,
            py + ph - 38.0,
            px + pw - 20.0,
            py + ph - 14.0,
        ) {
            return FilesHover::PageDown;
        }

        // File/Folder list rows (strictly bounded to visible_rows and exact 36px pill height)
        let list_top = py + LIST_TOP_OFFSET;
        let vis = self.visible_rows();
        let list_end = list_top + vis as f32 * ROW_PITCH;
        if x >= px + 206.0 && x <= px + pw - 34.0 && y >= list_top && y < list_end {
            let rel = y - list_top;
            let slot = (rel / ROW_PITCH) as usize;
            let within_pill = (rel - slot as f32 * ROW_PITCH) <= ROW_HEIGHT;
            if slot < vis && within_pill {
                let idx = self.scroll_offset + slot;
                if idx < self.filtered_entries().len() {
                    return FilesHover::Row(slot);
                }
            }
        }

        FilesHover::None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let next = self.hit_target(x, y);
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> FileManagerAction {
        if !self.open {
            return FileManagerAction::None;
        }
        let target = self.hit_target(x, y);
        match target {
            FilesHover::Close => {
                self.close();
                FileManagerAction::None
            }
            FilesHover::ExplorerBtn => {
                FileManagerAction::OpenExternal(self.current_dir.to_string_lossy().into_owned())
            }
            FilesHover::Back => {
                self.navigate_back();
                FileManagerAction::None
            }
            FilesHover::Forward => {
                self.navigate_forward();
                FileManagerAction::None
            }
            FilesHover::Up => {
                self.navigate_up();
                FileManagerAction::None
            }
            FilesHover::ClearSearch => {
                self.search_query.clear();
                self.scroll_offset = 0;
                self.selected_idx = None;
                FileManagerAction::None
            }
            FilesHover::Sidebar(idx) => {
                let places = Self::sidebar_places();
                if let Some((_, dir)) = places.get(idx) {
                    self.navigate_to(dir.clone());
                }
                FileManagerAction::None
            }
            FilesHover::PageUp => {
                let step = (self.visible_rows() / 2).max(3) as isize;
                self.scroll(-step);
                FileManagerAction::None
            }
            FilesHover::PageDown => {
                let step = (self.visible_rows() / 2).max(3) as isize;
                self.scroll(step);
                FileManagerAction::None
            }
            FilesHover::Row(slot) => {
                let idx = self.scroll_offset + slot;
                let clicked = self.filtered_entries().get(idx).map(|e| (*e).clone());
                if let Some(entry) = clicked {
                    if entry.is_dir {
                        self.navigate_to(entry.path);
                    } else {
                        self.selected_idx = Some(idx);
                        return FileManagerAction::OpenExternal(
                            entry.path.to_string_lossy().into_owned(),
                        );
                    }
                }
                FileManagerAction::None
            }
            FilesHover::None => FileManagerAction::None,
        }
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, base_py, pw, ph) = self.panel_rect();
        let py = base_py + (1.0 - alpha) * 14.0;
        let filtered = self.filtered_entries();
        let vis = self.visible_rows();

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(sb_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E13, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(hover_bg) = dc.CreateSolidColorBrush(&hex_color(0x20202A, alpha), None) else { return };
            let Ok(track_bg) = dc.CreateSolidColorBrush(&hex_color(0x23232D, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.18 * alpha), None) else { return };
            let Ok(border_hi) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.36 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0x52525B, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };

            // Main container
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Sidebar card
            let sbr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 8.0, top: py + 48.0, right: px + 194.0, bottom: py + ph - 10.0 },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&sbr, &sb_bg);
            dc.DrawRoundedRectangle(&sbr, &border, 0.8, None);

            // Top bar
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px + 26.0, y: py + 23.0 },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &red,
            );
            if let Ok(nfmt) = fonts.format(FONT_NDOT, 12.5, true, false) {
                let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = nfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let h: Vec<u16> = "NOTHING FILES  ·  FILE MANAGER".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &nfmt,
                    &D2D_RECT_F { left: px + 38.0, top: py + 8.0, right: px + pw - 208.0, bottom: py + 38.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Explorer button
            let ext_hover = self.hover == FilesHover::ExplorerBtn;
            let ext_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 196.0, top: py + 11.0, right: px + pw - 56.0, bottom: py + 35.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&ext_btn, if ext_hover { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&ext_btn, if ext_hover { &border_hi } else { &border }, 0.9, None);

            // Circular close button
            let close_hover = self.hover == FilesHover::Close;
            let close_cx = px + pw - 28.0;
            let close_cy = py + 23.0;
            let close_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: close_cx, y: close_cy },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillEllipse(&close_ell, if close_hover { &red } else { &card });
            dc.DrawEllipse(&close_ell, if close_hover { &red } else { &border }, 1.0, None);

            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let et: Vec<u16> = "EXPLORER WIN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &et,
                    &mfmt,
                    &ext_btn.rect,
                    if ext_hover { &white } else { &muted },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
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

            // Sidebar Heading (respects FontMode)
            let heading_family = match self.font_mode {
                FontMode::EditorialSerif => FONT_SERIF,
                FontMode::GeometricSans => FONT_SANS,
            };
            let heading_bold = matches!(self.font_mode, FontMode::GeometricSans);
            if let Ok(sfmt) = fonts.format(heading_family, 22.0, heading_bold, false) {
                let _ = sfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let t: Vec<u16> = "Berkas".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &t,
                    &sfmt,
                    &D2D_RECT_F { left: px + 22.0, top: py + 56.0, right: px + 182.0, bottom: py + 90.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Sidebar Places
            let pfmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
            if let Some(ref fmt) = pfmt {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            for (i, (label, path)) in Self::sidebar_places().iter().enumerate() {
                let ry = py + 98.0 + i as f32 * 36.0;
                let active = self.current_dir == *path;
                let hovered = self.hover == FilesHover::Sidebar(i);
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + 16.0, top: ry, right: px + 186.0, bottom: ry + 30.0 },
                    radiusX: 15.0,
                    radiusY: 15.0,
                };
                if active {
                    dc.FillRoundedRectangle(&pr, &white);
                } else if hovered {
                    dc.FillRoundedRectangle(&pr, &hover_bg);
                }
                if let Some(ref fmt) = pfmt {
                    let lu: Vec<u16> = label.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &lu,
                        fmt,
                        &D2D_RECT_F { left: px + 28.0, top: ry, right: px + 178.0, bottom: ry + 30.0 },
                        if active {
                            &black
                        } else if hovered {
                            &white
                        } else {
                            &muted
                        },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Storage Telemetry Card (bottom of sidebar)
            let st_card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 16.0,
                    top: py + ph - 102.0,
                    right: px + 186.0,
                    bottom: py + ph - 18.0,
                },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            dc.FillRoundedRectangle(&st_card, &card);
            dc.DrawRoundedRectangle(&st_card, &border, 0.9, None);
            let drive_tag = drive_root_label(&self.current_dir);
            if let Ok(tfmt) = fonts.format(FONT_MONO, 9.0, true, false) {
                let _ = tfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let hdr: Vec<u16> = format!("STORAGE · {drive_tag}").encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &hdr,
                    &tfmt,
                    &D2D_RECT_F {
                        left: st_card.rect.left + 12.0,
                        top: st_card.rect.top + 10.0,
                        right: st_card.rect.right - 12.0,
                        bottom: st_card.rect.top + 24.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Some(telem) = self.disk_telemetry {
                let ratio = telem.used_ratio();
                let pct = (ratio * 100.0).round() as u32;
                if let Ok(vfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                    let _ = vfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let used_str = format!("{} / {}", format_size(telem.used_bytes()), format_size(telem.total_bytes));
                    let vu: Vec<u16> = used_str.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &vu,
                        &vfmt,
                        &D2D_RECT_F {
                            left: st_card.rect.left + 12.0,
                            top: st_card.rect.top + 26.0,
                            right: st_card.rect.right - 12.0,
                            bottom: st_card.rect.top + 42.0,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                let bar_l = st_card.rect.left + 12.0;
                let bar_r = st_card.rect.right - 12.0;
                let bar_y = st_card.rect.top + 48.0;
                let track = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: bar_l, top: bar_y, right: bar_r, bottom: bar_y + 6.0 },
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                dc.FillRoundedRectangle(&track, &track_bg);
                let fill_w = ((bar_r - bar_l) * ratio).max(4.0);
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: bar_l, top: bar_y, right: (bar_l + fill_w).min(bar_r), bottom: bar_y + 6.0 },
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                dc.FillRoundedRectangle(&fill_rr, &red);
                if let Ok(ffmt) = fonts.format(FONT_MONO, 9.0, false, false) {
                    let _ = ffmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let free_str = format!("{} bebas · {}%", format_size(telem.free_bytes), pct);
                    let fu: Vec<u16> = free_str.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &fu,
                        &ffmt,
                        &D2D_RECT_F {
                            left: st_card.rect.left + 12.0,
                            top: bar_y + 12.0,
                            right: st_card.rect.right - 12.0,
                            bottom: st_card.rect.bottom - 8.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Navigation Toolbar: Back, Forward, Up, Path, Search/Filter
            let back_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 206.0, top: py + 52.0, right: px + 238.0, bottom: py + 84.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let fwd_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 244.0, top: py + 52.0, right: px + 276.0, bottom: py + 84.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let up_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 282.0, top: py + 52.0, right: px + 344.0, bottom: py + 84.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let search_w = Self::search_pill_width(pw);
            let search_l = px + pw - 20.0 - search_w;
            let path_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 352.0, top: py + 52.0, right: search_l - 8.0, bottom: py + 84.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };
            let search_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: search_l, top: py + 52.0, right: px + pw - 20.0, bottom: py + 84.0 },
                radiusX: 16.0,
                radiusY: 16.0,
            };

            let back_hov = self.hover == FilesHover::Back && self.can_go_back();
            let fwd_hov = self.hover == FilesHover::Forward && self.can_go_forward();
            let up_hov = self.hover == FilesHover::Up;

            dc.FillRoundedRectangle(&back_rr, if back_hov { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&back_rr, if back_hov { &border_hi } else { &border }, 1.0, None);
            dc.FillRoundedRectangle(&fwd_rr, if fwd_hov { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&fwd_rr, if fwd_hov { &border_hi } else { &border }, 1.0, None);
            dc.FillRoundedRectangle(&up_rr, if up_hov { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&up_rr, if up_hov { &border_hi } else { &border }, 1.0, None);

            dc.FillRoundedRectangle(&path_rr, &card);
            dc.DrawRoundedRectangle(&path_rr, &border, 0.9, None);
            dc.FillRoundedRectangle(&search_rr, &card);
            dc.DrawRoundedRectangle(
                &search_rr,
                if !self.search_query.is_empty() { &red } else { &border },
                if !self.search_query.is_empty() { 1.2 } else { 0.9 },
                None,
            );

            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let bk: Vec<u16> = "←".encode_utf16().collect();
                let fw: Vec<u16> = "→".encode_utf16().collect();
                let up: Vec<u16> = "↑ ATAS".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &bk, &mfmt, &back_rr.rect, if self.can_go_back() { &white } else { &dim }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &fw, &mfmt, &fwd_rr.rect, if self.can_go_forward() { &white } else { &dim }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &up, &mfmt, &up_rr.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, false, false) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let path_max_chars =
                    (((path_rr.rect.right - path_rr.rect.left - 28.0) / 6.6).floor() as usize)
                        .max(10);
                let pstr = compact_path_display(&self.current_dir.to_string_lossy(), path_max_chars);
                let pu: Vec<u16> = pstr.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &pu,
                    &mfmt,
                    &D2D_RECT_F { left: path_rr.rect.left + 14.0, top: path_rr.rect.top, right: path_rr.rect.right - 14.0, bottom: path_rr.rect.bottom },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                let search_disp = if self.search_query.is_empty() {
                    "Ketik untuk filter..."
                } else {
                    &self.search_query
                };
                let su: Vec<u16> = search_disp.encode_utf16().collect();
                let sr_right = if self.search_query.is_empty() {
                    search_rr.rect.right - 12.0
                } else {
                    search_rr.rect.right - 30.0
                };
                ID2D1RenderTarget::DrawText(
                    dc,
                    &su,
                    &mfmt,
                    &D2D_RECT_F { left: search_rr.rect.left + 14.0, top: search_rr.rect.top, right: sr_right, bottom: search_rr.rect.bottom },
                    if self.search_query.is_empty() { &muted } else { &white },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Clear search [×] button when query non-empty
            if !self.search_query.is_empty() {
                let clr_hov = self.hover == FilesHover::ClearSearch;
                let cx = search_rr.rect.right - 16.0;
                let cy = (search_rr.rect.top + search_rr.rect.bottom) * 0.5;
                if clr_hov {
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 10.0, radiusY: 10.0 }, &hover_bg);
                }
                if let Ok(cfmt) = fonts.format(FONT_SANS, 12.0, true, true) {
                    let xch: Vec<u16> = "×".encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &xch,
                        &cfmt,
                        &D2D_RECT_F { left: cx - 10.0, top: cy - 10.0, right: cx + 10.0, bottom: cy + 10.0 },
                        if clr_hov { &white } else { &muted },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Entries List
            let list_top = py + LIST_TOP_OFFSET;
            let sz_fmt = fonts.format(FONT_MONO, 10.0, false, false).ok();
            if let Some(ref fmt) = sz_fmt {
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }

            if filtered.is_empty() {
                if let Ok(efmt) = fonts.format(FONT_MONO, 11.5, false, true) {
                    let msg = if self.search_query.is_empty() {
                        "Folder kosong"
                    } else {
                        "Tidak ada berkas cocok dengan filter"
                    };
                    let mu: Vec<u16> = msg.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &mu,
                        &efmt,
                        &D2D_RECT_F {
                            left: px + 206.0,
                            top: list_top + 40.0,
                            right: px + pw - 34.0,
                            bottom: list_top + 84.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                for (slot, entry) in filtered.iter().skip(self.scroll_offset).take(vis).enumerate() {
                    let ry = list_top + slot as f32 * ROW_PITCH;
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: px + 206.0,
                            top: ry,
                            right: px + pw - 34.0,
                            bottom: ry + ROW_HEIGHT,
                        },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    let is_sel = self.selected_idx == Some(self.scroll_offset + slot);
                    let is_hov = self.hover == FilesHover::Row(slot);
                    dc.FillRoundedRectangle(
                        &row_rr,
                        if is_sel {
                            &white
                        } else if is_hov {
                            &hover_bg
                        } else {
                            &card
                        },
                    );
                    if is_hov && !is_sel {
                        dc.DrawRoundedRectangle(&row_rr, &border, 0.9, None);
                    }
                    let ico = icon_for_entry(&entry.name, entry.is_dir);
                    svgs.draw_icon(
                        dc,
                        ico,
                        px + 218.0,
                        ry + (ROW_HEIGHT - 18.0) * 0.5,
                        18.0,
                        if is_sel { "#000000" } else { "#FFFFFF" },
                    );
                    if let Some(ref fmt) = pfmt {
                        let nu: Vec<u16> = entry.name.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &nu,
                            fmt,
                            &D2D_RECT_F {
                                left: px + 246.0,
                                top: ry,
                                right: px + pw - 134.0,
                                bottom: ry + ROW_HEIGHT,
                            },
                            if is_sel { &black } else { &white },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    if let Some(ref fmt) = sz_fmt {
                        let meta = if entry.is_dir {
                            "FOLDER".to_string()
                        } else {
                            format_size(entry.size_bytes)
                        };
                        let mu: Vec<u16> = meta.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(
                            dc,
                            &mu,
                            fmt,
                            &D2D_RECT_F {
                                left: px + pw - 130.0,
                                top: ry,
                                right: px + pw - 46.0,
                                bottom: ry + ROW_HEIGHT,
                            },
                            if is_sel { &black } else { &muted },
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }

            // Proportional scrollbar thumb when content exceeds visible rows
            if filtered.len() > vis {
                let track_top = list_top;
                let track_bot = list_top + vis as f32 * ROW_PITCH - (ROW_PITCH - ROW_HEIGHT);
                let track_h = (track_bot - track_top).max(24.0);
                let track_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + pw - 26.0,
                        top: track_top,
                        right: px + pw - 21.0,
                        bottom: track_bot,
                    },
                    radiusX: 2.5,
                    radiusY: 2.5,
                };
                dc.FillRoundedRectangle(&track_rr, &track_bg);

                let thumb_h = ((vis as f32 / filtered.len() as f32) * track_h).clamp(24.0, track_h);
                let max_off = (filtered.len() - vis).max(1) as f32;
                let progress = (self.scroll_offset as f32 / max_off).clamp(0.0, 1.0);
                let thumb_top = track_top + progress * (track_h - thumb_h);
                let thumb_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + pw - 26.0,
                        top: thumb_top,
                        right: px + pw - 21.0,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 2.5,
                    radiusY: 2.5,
                };
                dc.FillRoundedRectangle(&thumb_rr, &muted);
            }

            // Footer status + pagination pills
            let pg_up_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 156.0, top: py + ph - 38.0, right: px + pw - 90.0, bottom: py + ph - 14.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            let pg_dn_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 84.0, top: py + ph - 38.0, right: px + pw - 20.0, bottom: py + ph - 14.0 },
                radiusX: 12.0,
                radiusY: 12.0,
            };
            let up_p_hov = self.hover == FilesHover::PageUp;
            let dn_p_hov = self.hover == FilesHover::PageDown;
            dc.FillRoundedRectangle(&pg_up_rr, if up_p_hov { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&pg_up_rr, if up_p_hov { &border_hi } else { &border }, 0.8, None);
            dc.FillRoundedRectangle(&pg_dn_rr, if dn_p_hov { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&pg_dn_rr, if dn_p_hov { &border_hi } else { &border }, 0.8, None);

            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let count_label = if self.search_query.is_empty() {
                    format!("{} ITEM  ·  ↑↓ PILIH  ·  ENTER BUKA  ·  ESC TUTUP", self.entries.len())
                } else {
                    format!("{}/{} ITEM COCOK  ·  ESC HAPUS FILTER", filtered.len(), self.entries.len())
                };
                let st: Vec<u16> = count_label.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &st,
                    &mfmt,
                    &D2D_RECT_F {
                        left: px + 208.0,
                        top: py + ph - 38.0,
                        right: px + pw - 166.0,
                        bottom: py + ph - 14.0,
                    },
                    &muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            if let Ok(pbfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                let _ = pbfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let u_lbl: Vec<u16> = "▲ NAIK".encode_utf16().collect();
                let d_lbl: Vec<u16> = "▼ TURUN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &u_lbl, &pbfmt, &pg_up_rr.rect, if up_p_hov { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &d_lbl, &pbfmt, &pg_dn_rr.rect, if dn_p_hov { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

fn in_rect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32) -> bool {
    x >= l && x <= r && y >= t && y <= b
}

/// Maps file extensions to real downloaded SVG stems in `assets/icons/`.
pub fn icon_for_entry(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "files";
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "psd" | "heic" => {
            "gallery"
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" => "music",
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" => "vlc_media",
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" => "archive_7zip",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "ps1"
        | "bat" | "cmd" | "sh" | "c" | "cpp" | "h" | "cs" | "go" | "java" | "html" | "css"
        | "sql" => "terminal",
        _ => "notes",
    }
}

fn compact_path_display(path: &str, max_chars: usize) -> String {
    let total = path.chars().count();
    if total <= max_chars {
        return path.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let tail: String = path.chars().skip(total - keep).collect();
    format!("…{tail}")
}

fn drive_root_label(dir: &Path) -> String {
    let s = dir.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        format!("{}:\\", (bytes[0] as char).to_ascii_uppercase())
    } else {
        "DISK".to_string()
    }
}

pub fn query_disk_telemetry(dir: &Path) -> Option<DiskTelemetry> {
    let wide = HSTRING::from(dir.as_os_str());
    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            &mut avail,
            &mut total,
            &mut free,
        )
    };
    if ok != 0 && total > 0 {
        Some(DiskTelemetry {
            total_bytes: total,
            free_bytes: avail.min(total),
        })
    } else {
        None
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

    fn sample_entries(n: usize) -> Vec<DirEntryItem> {
        (0..n)
            .map(|i| DirEntryItem {
                name: format!("file_{i:02}.txt"),
                path: PathBuf::from(format!(r"C:\dummy\file_{i:02}.txt")),
                is_dir: false,
                size_bytes: (i as u64 + 1) * 1024,
            })
            .collect()
    }

    #[test]
    fn formats_file_sizes_human_readably() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn maps_extensions_to_real_downloaded_svg_stems() {
        assert_eq!(icon_for_entry("Projects", true), "files");
        assert_eq!(icon_for_entry("wallpaper.png", false), "gallery");
        assert_eq!(icon_for_entry("track.flac", false), "music");
        assert_eq!(icon_for_entry("clip.mp4", false), "vlc_media");
        assert_eq!(icon_for_entry("backup.7z", false), "archive_7zip");
        assert_eq!(icon_for_entry("main.rs", false), "terminal");
        assert_eq!(icon_for_entry("readme.txt", false), "notes");
    }

    #[test]
    fn scroll_reaches_last_item_on_small_and_large_screens() {
        let mut fm = NothingFileManager::new(1280, 720);
        fm.entries = sample_entries(30);
        let vis = fm.visible_rows();
        assert!(vis >= 1 && vis < 30);
        fm.scroll(100);
        assert_eq!(fm.scroll_offset, 30 - vis);
        assert_eq!(fm.scroll_offset + vis, 30);
    }

    #[test]
    fn hit_test_never_clicks_unrendered_row_below_visible_rows() {
        let mut fm = NothingFileManager::new(1280, 720);
        fm.open = true;
        fm.entries = sample_entries(30);
        let (px, py, _, _) = fm.panel_rect();
        let vis = fm.visible_rows();
        let unrendered_y = py + LIST_TOP_OFFSET + vis as f32 * ROW_PITCH + 8.0;
        let act = fm.hit_test_click(px + 250.0, unrendered_y);
        assert_eq!(act, FileManagerAction::None);
    }

    #[test]
    fn search_filter_keyboard_nav_and_escape_work_cleanly() {
        let mut fm = NothingFileManager::new(1920, 1080);
        fm.open = true;
        fm.entries = vec![
            DirEntryItem { name: "Alpha.rs".into(), path: PathBuf::from(r"C:\Alpha.rs"), is_dir: false, size_bytes: 10 },
            DirEntryItem { name: "Beta.png".into(), path: PathBuf::from(r"C:\Beta.png"), is_dir: false, size_bytes: 20 },
            DirEntryItem { name: "Gamma.rs".into(), path: PathBuf::from(r"C:\Gamma.rs"), is_dir: false, size_bytes: 30 },
        ];
        fm.type_char('.');
        fm.type_char('r');
        fm.type_char('s');
        assert_eq!(fm.filtered_entries().len(), 2);
        assert_eq!(fm.selected_idx, Some(0));
        fm.select_next();
        assert_eq!(fm.selected_idx, Some(1));
        assert_eq!(
            fm.activate_selected(),
            FileManagerAction::OpenExternal(r"C:\Gamma.rs".into())
        );

        // First Escape clears filter while keeping panel open
        fm.handle_escape();
        assert!(fm.open);
        assert!(fm.search_query.is_empty());
        assert_eq!(fm.filtered_entries().len(), 3);

        // Second Escape closes panel
        fm.handle_escape();
        assert!(!fm.open);
    }

    #[test]
    fn back_and_forward_navigation_history_works() {
        let mut fm = NothingFileManager::new(1920, 1080);
        let start = PathBuf::from(r"C:\");
        let win = PathBuf::from(r"C:\Windows");
        if start.is_dir() && win.is_dir() {
            fm.current_dir = start.clone();
            fm.back_stack.clear();
            fm.forward_stack.clear();
            fm.navigate_to(win.clone());
            assert_eq!(fm.current_dir, win);
            assert!(fm.can_go_back());
            assert!(!fm.can_go_forward());

            fm.navigate_back();
            assert_eq!(fm.current_dir, start);
            assert!(fm.can_go_forward());

            fm.navigate_forward();
            assert_eq!(fm.current_dir, win);
        }
    }

    #[test]
    fn hover_change_detection_returns_true_only_on_transition() {
        let mut fm = NothingFileManager::new(1920, 1080);
        fm.open = true;
        let (px, py, pw, _) = fm.panel_rect();
        assert!(fm.on_mouse_move(px + pw - 28.0, py + 23.0));
        assert!(!fm.on_mouse_move(px + pw - 28.0, py + 23.0));
        assert!(fm.on_mouse_move(px + 5.0, py + 5.0));
    }

    #[test]
    fn backspace_pops_search_then_navigates_up_when_empty() {
        let win = PathBuf::from(r"C:\Windows");
        let root = PathBuf::from(r"C:\");
        if win.is_dir() && root.is_dir() {
            let mut fm = NothingFileManager::new(1920, 1080);
            fm.current_dir = win.clone();
            fm.type_char('a');
            assert_eq!(fm.search_query, "a");
            fm.backspace();
            assert!(fm.search_query.is_empty());
            assert_eq!(fm.current_dir, win);

            // Second backspace with empty filter navigates to parent folder
            fm.backspace();
            assert_eq!(fm.current_dir, root);
        }
    }
}
