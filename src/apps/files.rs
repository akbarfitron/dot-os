//! Nothing File Manager — Native True-Black Replacement for Windows File Explorer.
//! Supports 3 switchable view modes (List, Grid 4-Col, Columns + Inspector Preview)
//! and dynamic Windows logical drive detection (`GetLogicalDrives`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{FILETIME, HWND, SIZE, SYSTEMTIME};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F,
    D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};

use crate::config::{FontMode, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

const LIST_HEADER_TOP: f32 = 92.0;
const LIST_TOP_OFFSET: f32 = 114.0;
const CONTENT_TOP_OFFSET: f32 = 96.0;
const FOOTER_HEIGHT: f32 = 48.0;
const ROW_PITCH: f32 = 42.0;
const ROW_HEIGHT: f32 = 36.0;
const COL_ROW_PITCH: f32 = 38.0;
const COL_ROW_HEIGHT: f32 = 32.0;
const GRID_COLS: usize = 4;
const GRID_GAP: f32 = 12.0;
const GRID_CARD_H: f32 = 128.0;
const GRID_ROW_PITCH: f32 = GRID_CARD_H + GRID_GAP;
const SIDEBAR_TOP: f32 = 96.0;
const SIDEBAR_PITCH: f32 = 32.0;
const SIDEBAR_PILL_H: f32 = 27.0;
const MAX_SEARCH_CHARS: usize = 64;

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lp_directory_name: PCWSTR,
        lp_free_bytes_available_to_caller: *mut u64,
        lp_total_number_of_bytes: *mut u64,
        lp_total_number_of_free_bytes: *mut u64,
    ) -> i32;
    fn GetLogicalDrives() -> u32;
    fn FileTimeToLocalFileTime(
        lp_file_time: *const FILETIME,
        lp_local_file_time: *mut FILETIME,
    ) -> i32;
    fn FileTimeToSystemTime(
        lp_file_time: *const FILETIME,
        lp_system_time: *mut SYSTEMTIME,
    ) -> i32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileViewMode {
    #[default]
    List,
    Grid,
    Columns,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileManagerAction {
    None,
    OpenExternal(String),
    CopyPath(String),
}

#[derive(Debug, Clone)]
pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_display: String,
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
    ViewMode(FileViewMode),
    Back,
    Forward,
    Up,
    ClearSearch,
    Sidebar(usize),
    Item(usize),
    InspectorOpen,
    InspectorCopy,
    PageUp,
    PageDown,
}

pub struct NothingFileManager {
    pub open: bool,
    pub view_mode: FileViewMode,
    pub current_dir: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub scroll_offset: usize,
    pub selected_idx: Option<usize>,
    pub anim: Spring1D,
    pub search_query: String,
    sidebar_places: Vec<(String, PathBuf)>,
    back_stack: Vec<PathBuf>,
    forward_stack: Vec<PathBuf>,
    font_mode: FontMode,
    hover: FilesHover,
    disk_telemetry: Option<DiskTelemetry>,
    thumbnails: FileThumbnailCache,
    screen_w: u32,
    screen_h: u32,
}

impl NothingFileManager {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let home = user_profile_dir();
        let mut fm = Self {
            open: false,
            view_mode: FileViewMode::List,
            current_dir: home,
            entries: Vec::new(),
            scroll_offset: 0,
            selected_idx: None,
            anim: Spring1D::new(0.0),
            search_query: String::new(),
            sidebar_places: build_sidebar_places(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            font_mode: FontMode::default(),
            hover: FilesHover::None,
            disk_telemetry: None,
            thumbnails: FileThumbnailCache::new(),
            screen_w,
            screen_h,
        };
        fm.reload();
        fm
    }

    /// Drains newly decoded background file/folder thumbnails without blocking.
    /// Returns `true` when at least one new preview arrived and needs a repaint.
    pub fn poll_thumbnails(&self) -> bool {
        self.thumbnails.poll_ready()
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.hover = FilesHover::None;
        self.sidebar_places = build_sidebar_places();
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

    pub fn set_screen_size(&mut self, w: u32, h: u32) {
        self.screen_w = w;
        self.screen_h = h;
        self.clamp_scroll();
    }

    pub fn set_font_mode(&mut self, mode: FontMode) {
        self.font_mode = mode;
    }

    pub fn set_view_mode(&mut self, mode: FileViewMode) {
        if self.view_mode == mode {
            return;
        }
        self.view_mode = mode;
        self.hover = FilesHover::None;
        if mode == FileViewMode::Grid {
            self.scroll_offset = (self.scroll_offset / GRID_COLS) * GRID_COLS;
        }
        self.clamp_scroll();
        self.ensure_selection_visible();
    }

    pub fn sidebar_entries(&self) -> &[(String, PathBuf)] {
        &self.sidebar_places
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
        match self.view_mode {
            FileViewMode::List => {
                let avail = (ph - LIST_TOP_OFFSET - FOOTER_HEIGHT).max(ROW_PITCH);
                ((avail / ROW_PITCH).floor() as usize).max(1)
            }
            FileViewMode::Grid => {
                let avail = (ph - CONTENT_TOP_OFFSET - FOOTER_HEIGHT).max(GRID_ROW_PITCH);
                ((avail / GRID_ROW_PITCH).floor() as usize).max(1)
            }
            FileViewMode::Columns => {
                let avail = (ph - CONTENT_TOP_OFFSET - FOOTER_HEIGHT - 24.0).max(COL_ROW_PITCH);
                ((avail / COL_ROW_PITCH).floor() as usize).max(1)
            }
        }
    }

    fn visible_capacity(&self) -> usize {
        match self.view_mode {
            FileViewMode::Grid => self.visible_rows() * GRID_COLS,
            FileViewMode::List | FileViewMode::Columns => self.visible_rows(),
        }
    }

    fn max_scroll_offset(&self, total: usize) -> usize {
        match self.view_mode {
            FileViewMode::Grid => {
                let total_rows = total.div_ceil(GRID_COLS);
                let vis_rows = self.visible_rows();
                total_rows.saturating_sub(vis_rows) * GRID_COLS
            }
            FileViewMode::List | FileViewMode::Columns => total.saturating_sub(self.visible_rows()),
        }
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

    fn inspector_item<'a>(&self, filtered: &'a [&DirEntryItem]) -> Option<&'a DirEntryItem> {
        if let Some(idx) = self.selected_idx {
            if let Some(item) = filtered.get(idx) {
                return Some(*item);
            }
        }
        filtered
            .get(self.scroll_offset)
            .or_else(|| filtered.first())
            .copied()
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
        match self.view_mode {
            FileViewMode::Grid => {
                let row = idx / GRID_COLS;
                let vis_rows = self.visible_rows();
                let top_row = self.scroll_offset / GRID_COLS;
                if row < top_row {
                    self.scroll_offset = row * GRID_COLS;
                } else if row >= top_row + vis_rows {
                    self.scroll_offset = (row + 1 - vis_rows) * GRID_COLS;
                }
            }
            FileViewMode::List | FileViewMode::Columns => {
                let vis = self.visible_rows();
                if idx < self.scroll_offset {
                    self.scroll_offset = idx;
                } else if idx >= self.scroll_offset + vis {
                    self.scroll_offset = idx + 1 - vis;
                }
            }
        }
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let total = self.filtered_entries().len();
        let max_off = self.max_scroll_offset(total);
        if self.view_mode == FileViewMode::Grid {
            self.scroll_offset = (self.scroll_offset / GRID_COLS) * GRID_COLS;
        }
        if self.scroll_offset > max_off {
            self.scroll_offset = max_off;
        }
    }

    pub fn scroll(&mut self, delta_rows: isize) {
        let total = self.filtered_entries().len();
        let max_off = self.max_scroll_offset(total);
        let stride = if self.view_mode == FileViewMode::Grid {
            GRID_COLS
        } else {
            1
        };
        if delta_rows < 0 {
            let dec = (-delta_rows) as usize * stride;
            self.scroll_offset = self.scroll_offset.saturating_sub(dec);
        } else {
            let inc = delta_rows as usize * stride;
            self.scroll_offset = (self.scroll_offset + inc).min(max_off);
        }
    }

    pub fn reload(&mut self) {
        self.sidebar_places = build_sidebar_places();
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

    fn search_pill_width(pw: f32) -> f32 {
        (pw * 0.22).clamp(150.0, 208.0)
    }

    fn explorer_btn_rect(px: f32, py: f32, pw: f32) -> D2D_RECT_F {
        D2D_RECT_F {
            left: px + pw - 294.0,
            top: py + 11.0,
            right: px + pw - 176.0,
            bottom: py + 35.0,
        }
    }

    fn view_switcher_rect(px: f32, py: f32, pw: f32) -> D2D_RECT_F {
        D2D_RECT_F {
            left: px + pw - 166.0,
            top: py + 10.0,
            right: px + pw - 52.0,
            bottom: py + 36.0,
        }
    }

    fn view_segment_rect(px: f32, py: f32, pw: f32, idx: usize) -> D2D_RECT_F {
        let sw = Self::view_switcher_rect(px, py, pw);
        let seg_w = (sw.right - sw.left - 6.0) / 3.0;
        let l = sw.left + 3.0 + idx as f32 * seg_w;
        D2D_RECT_F {
            left: l,
            top: sw.top + 3.0,
            right: l + seg_w,
            bottom: sw.bottom - 3.0,
        }
    }

    fn sidebar_max_items(ph: f32) -> usize {
        let storage_top = ph - 102.0;
        let avail = (storage_top - SIDEBAR_TOP - 8.0).max(SIDEBAR_PITCH);
        ((avail / SIDEBAR_PITCH).floor() as usize).max(1)
    }

    fn columns_rects(px: f32, py: f32, pw: f32, ph: f32) -> (D2D_RECT_F, D2D_RECT_F) {
        let total_w = pw - 226.0;
        let left_w = ((total_w - 12.0) * 0.50).floor().max(200.0);
        let top = py + CONTENT_TOP_OFFSET;
        let bottom = py + ph - FOOTER_HEIGHT - 4.0;
        let col_left = D2D_RECT_F {
            left: px + 206.0,
            top,
            right: px + 206.0 + left_w,
            bottom,
        };
        let col_right = D2D_RECT_F {
            left: col_left.right + 12.0,
            top,
            right: px + pw - 20.0,
            bottom,
        };
        (col_left, col_right)
    }

    fn inspector_action_rects(insp: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F) {
        let copy_btn = D2D_RECT_F {
            left: insp.left + 16.0,
            top: insp.bottom - 48.0,
            right: insp.right - 16.0,
            bottom: insp.bottom - 16.0,
        };
        let open_btn = D2D_RECT_F {
            left: insp.left + 16.0,
            top: copy_btn.top - 40.0,
            right: insp.right - 16.0,
            bottom: copy_btn.top - 8.0,
        };
        (open_btn, copy_btn)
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

        // 3-Mode View Switcher pill (List / Grid / Columns)
        for (i, mode) in [FileViewMode::List, FileViewMode::Grid, FileViewMode::Columns]
            .into_iter()
            .enumerate()
        {
            let seg = Self::view_segment_rect(px, py, pw, i);
            if in_d2d_rect(x, y, seg) {
                return FilesHover::ViewMode(mode);
            }
        }

        // "EXPLORER WIN" pill in header
        if in_d2d_rect(x, y, Self::explorer_btn_rect(px, py, pw)) {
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

        // Sidebar quick places & auto-detected drives
        let max_sb = Self::sidebar_max_items(ph).min(self.sidebar_places.len());
        if x >= px + 16.0 && x <= px + 186.0 && y >= py + SIDEBAR_TOP {
            let rel = y - (py + SIDEBAR_TOP);
            let idx = (rel / SIDEBAR_PITCH) as usize;
            let in_pill = (rel % SIDEBAR_PITCH) <= SIDEBAR_PILL_H;
            if in_pill && idx < max_sb {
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

        // Content area hit-testing by active ViewMode
        let filtered_len = self.filtered_entries().len();
        match self.view_mode {
            FileViewMode::List => {
                let list_top = py + LIST_TOP_OFFSET;
                let vis = self.visible_rows();
                let list_end = list_top + vis as f32 * ROW_PITCH;
                if x >= px + 206.0 && x <= px + pw - 34.0 && y >= list_top && y < list_end {
                    let rel = y - list_top;
                    let slot = (rel / ROW_PITCH) as usize;
                    let within_pill = (rel - slot as f32 * ROW_PITCH) <= ROW_HEIGHT;
                    if slot < vis && within_pill && self.scroll_offset + slot < filtered_len {
                        return FilesHover::Item(slot);
                    }
                }
            }
            FileViewMode::Grid => {
                let grid_left = px + 206.0;
                let grid_right = px + pw - 34.0;
                let grid_top = py + CONTENT_TOP_OFFSET;
                let vis_rows = self.visible_rows();
                let grid_end = grid_top + vis_rows as f32 * GRID_ROW_PITCH;
                if x >= grid_left && x <= grid_right && y >= grid_top && y < grid_end {
                    let card_w = (grid_right - grid_left - GRID_GAP * (GRID_COLS as f32 - 1.0))
                        / GRID_COLS as f32;
                    let col_pitch = card_w + GRID_GAP;
                    let rel_x = x - grid_left;
                    let rel_y = y - grid_top;
                    let col = (rel_x / col_pitch) as usize;
                    let row = (rel_y / GRID_ROW_PITCH) as usize;
                    let in_x = (rel_x - col as f32 * col_pitch) <= card_w;
                    let in_y = (rel_y - row as f32 * GRID_ROW_PITCH) <= GRID_CARD_H;
                    if col < GRID_COLS && row < vis_rows && in_x && in_y {
                        let slot = row * GRID_COLS + col;
                        if self.scroll_offset + slot < filtered_len {
                            return FilesHover::Item(slot);
                        }
                    }
                }
            }
            FileViewMode::Columns => {
                let (col_left, col_right) = Self::columns_rects(px, py, pw, ph);
                let list_top = col_left.top + 10.0;
                let vis = self.visible_rows();
                let list_end = list_top + vis as f32 * COL_ROW_PITCH;
                if x >= col_left.left + 10.0
                    && x <= col_left.right - 16.0
                    && y >= list_top
                    && y < list_end
                {
                    let rel = y - list_top;
                    let slot = (rel / COL_ROW_PITCH) as usize;
                    let within_pill = (rel - slot as f32 * COL_ROW_PITCH) <= COL_ROW_HEIGHT;
                    if slot < vis && within_pill && self.scroll_offset + slot < filtered_len {
                        return FilesHover::Item(slot);
                    }
                }
                if filtered_len > 0 {
                    let (open_btn, copy_btn) = Self::inspector_action_rects(col_right);
                    if in_d2d_rect(x, y, open_btn) {
                        return FilesHover::InspectorOpen;
                    }
                    if in_d2d_rect(x, y, copy_btn) {
                        return FilesHover::InspectorCopy;
                    }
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
            FilesHover::ViewMode(mode) => {
                self.set_view_mode(mode);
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
                if let Some((_, dir)) = self.sidebar_places.get(idx).cloned() {
                    self.navigate_to(dir);
                }
                FileManagerAction::None
            }
            FilesHover::PageUp => {
                let step = (self.visible_rows() / 2).max(1) as isize;
                self.scroll(-step);
                FileManagerAction::None
            }
            FilesHover::PageDown => {
                let step = (self.visible_rows() / 2).max(1) as isize;
                self.scroll(step);
                FileManagerAction::None
            }
            FilesHover::InspectorOpen => {
                let target_entry = {
                    let filtered = self.filtered_entries();
                    self.inspector_item(&filtered).cloned()
                };
                if let Some(entry) = target_entry {
                    if entry.is_dir {
                        self.navigate_to(entry.path);
                    } else {
                        return FileManagerAction::OpenExternal(
                            entry.path.to_string_lossy().into_owned(),
                        );
                    }
                }
                FileManagerAction::None
            }
            FilesHover::InspectorCopy => {
                let target_entry = {
                    let filtered = self.filtered_entries();
                    self.inspector_item(&filtered).cloned()
                };
                if let Some(entry) = target_entry {
                    return FileManagerAction::CopyPath(entry.path.to_string_lossy().into_owned());
                }
                FileManagerAction::None
            }
            FilesHover::Item(slot) => {
                let idx = self.scroll_offset + slot;
                let clicked = self.filtered_entries().get(idx).map(|e| (*e).clone());
                if let Some(entry) = clicked {
                    if entry.is_dir {
                        self.navigate_to(entry.path);
                    } else if self.view_mode == FileViewMode::Columns
                        && self.selected_idx != Some(idx)
                    {
                        // First click in Columns view inspects the file in the right preview card;
                        // clicking again (or clicking BUKA BERKAS / pressing Enter) opens it.
                        self.selected_idx = Some(idx);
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

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(sb_bg) = dc.CreateSolidColorBrush(&hex_color(0x0E0E13, alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(preview_bg) = dc.CreateSolidColorBrush(&hex_color(0x0B0B0F, alpha), None) else { return };
            let Ok(hover_bg) = dc.CreateSolidColorBrush(&hex_color(0x20202A, alpha), None) else { return };
            let Ok(track_bg) = dc.CreateSolidColorBrush(&hex_color(0x23232D, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.16 * alpha), None) else { return };
            let Ok(border_hi) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.36 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(white_hov) = dc.CreateSolidColorBrush(&hex_color(0xE4E4E7, alpha), None) else { return };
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

            // Top bar title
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
                let h: Vec<u16> = "NOTHING FILES".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &nfmt,
                    &D2D_RECT_F { left: px + 38.0, top: py + 8.0, right: px + pw - 304.0, bottom: py + 38.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Explorer Win button
            let ext_hover = self.hover == FilesHover::ExplorerBtn;
            let ext_btn = D2D1_ROUNDED_RECT {
                rect: Self::explorer_btn_rect(px, py, pw),
                radiusX: 12.0,
                radiusY: 12.0,
            };
            dc.FillRoundedRectangle(&ext_btn, if ext_hover { &hover_bg } else { &card });
            dc.DrawRoundedRectangle(&ext_btn, if ext_hover { &border_hi } else { &border }, 0.9, None);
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

            // 3-Mode View Switcher Pill (List / Grid / Columns)
            let sw_rect = Self::view_switcher_rect(px, py, pw);
            let sw_rr = D2D1_ROUNDED_RECT {
                rect: sw_rect,
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillRoundedRectangle(&sw_rr, &card);
            dc.DrawRoundedRectangle(&sw_rr, &border, 0.9, None);
            for (i, (mode, icon_stem)) in [
                (FileViewMode::List, "list"),
                (FileViewMode::Grid, "layout_grid"),
                (FileViewMode::Columns, "columns_3"),
            ]
            .into_iter()
            .enumerate()
            {
                let seg = Self::view_segment_rect(px, py, pw, i);
                let active = self.view_mode == mode;
                let hovered = self.hover == FilesHover::ViewMode(mode);
                if active {
                    let active_rr = D2D1_ROUNDED_RECT {
                        rect: seg,
                        radiusX: 10.0,
                        radiusY: 10.0,
                    };
                    dc.FillRoundedRectangle(&active_rr, &white);
                } else if hovered {
                    let hov_rr = D2D1_ROUNDED_RECT {
                        rect: seg,
                        radiusX: 10.0,
                        radiusY: 10.0,
                    };
                    dc.FillRoundedRectangle(&hov_rr, &hover_bg);
                }
                let ico_sz = 13.5;
                let ix = (seg.left + seg.right - ico_sz) * 0.5;
                let iy = (seg.top + seg.bottom - ico_sz) * 0.5;
                let tint = if active {
                    "#000000"
                } else if hovered {
                    "#FFFFFF"
                } else {
                    "#9CA3AF"
                };
                svgs.draw_icon(dc, icon_stem, ix, iy, ico_sz, tint);
            }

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
                    &D2D_RECT_F { left: px + 22.0, top: py + 54.0, right: px + 182.0, bottom: py + 88.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Sidebar Places + Dynamic Logical Drives
            let pfmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
            if let Some(ref fmt) = pfmt {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            let max_sb = Self::sidebar_max_items(ph).min(self.sidebar_places.len());
            for (i, (label, path)) in self.sidebar_places.iter().take(max_sb).enumerate() {
                let ry = py + SIDEBAR_TOP + i as f32 * SIDEBAR_PITCH;
                let active = paths_equal_ci(&self.current_dir, path);
                let hovered = self.hover == FilesHover::Sidebar(i);
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + 16.0,
                        top: ry,
                        right: px + 186.0,
                        bottom: ry + SIDEBAR_PILL_H,
                    },
                    radiusX: 13.5,
                    radiusY: 13.5,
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
                        &D2D_RECT_F {
                            left: px + 28.0,
                            top: ry,
                            right: px + 178.0,
                            bottom: ry + SIDEBAR_PILL_H,
                        },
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
                    top: py + ph - 100.0,
                    right: px + 186.0,
                    bottom: py + ph - 16.0,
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
                    let used_str = format!(
                        "{} / {}",
                        format_size(telem.used_bytes()),
                        format_size(telem.total_bytes)
                    );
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
                    rect: D2D_RECT_F {
                        left: bar_l,
                        top: bar_y,
                        right: (bar_l + fill_w).min(bar_r),
                        bottom: bar_y + 6.0,
                    },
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
                    &D2D_RECT_F {
                        left: path_rr.rect.left + 14.0,
                        top: path_rr.rect.top,
                        right: path_rr.rect.right - 14.0,
                        bottom: path_rr.rect.bottom,
                    },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                let search_disp = if self.search_query.is_empty() {
                    "Cari berkas..."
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
                    &D2D_RECT_F {
                        left: search_rr.rect.left + 14.0,
                        top: search_rr.rect.top,
                        right: sr_right,
                        bottom: search_rr.rect.bottom,
                    },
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
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx, y: cy },
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        &hover_bg,
                    );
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

            // Main content view (List / Grid / Columns)
            let sz_fmt = fonts.format(FONT_MONO, 10.0, false, false).ok();
            if let Some(ref fmt) = sz_fmt {
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            let type_fmt = fonts.format(FONT_MONO, 9.0, true, false).ok();
            if let Some(ref fmt) = type_fmt {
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
                            top: py + CONTENT_TOP_OFFSET + 48.0,
                            right: px + pw - 34.0,
                            bottom: py + CONTENT_TOP_OFFSET + 92.0,
                        },
                        &muted,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            } else {
                match self.view_mode {
                    FileViewMode::List => {
                        // Column Header Strip
                        if let Some(ref fmt) = type_fmt {
                            let h_name: Vec<u16> = "NAMA BERKAS".encode_utf16().collect();
                            let h_type: Vec<u16> = "TIPE".encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &h_name,
                                fmt,
                                &D2D_RECT_F {
                                    left: px + 218.0,
                                    top: py + LIST_HEADER_TOP,
                                    right: px + pw - 256.0,
                                    bottom: py + LIST_HEADER_TOP + 18.0,
                                },
                                &dim,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &h_type,
                                fmt,
                                &D2D_RECT_F {
                                    left: px + pw - 250.0,
                                    top: py + LIST_HEADER_TOP,
                                    right: px + pw - 134.0,
                                    bottom: py + LIST_HEADER_TOP + 18.0,
                                },
                                &dim,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        if let Some(ref fmt) = sz_fmt {
                            let h_sz: Vec<u16> = "UKURAN".encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(
                                dc,
                                &h_sz,
                                fmt,
                                &D2D_RECT_F {
                                    left: px + pw - 130.0,
                                    top: py + LIST_HEADER_TOP,
                                    right: px + pw - 46.0,
                                    bottom: py + LIST_HEADER_TOP + 18.0,
                                },
                                &dim,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }

                        let list_top = py + LIST_TOP_OFFSET;
                        let vis = self.visible_rows();
                        for (slot, entry) in
                            filtered.iter().skip(self.scroll_offset).take(vis).enumerate()
                        {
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
                            let is_hov = self.hover == FilesHover::Item(slot);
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
                            if is_sel {
                                dc.DrawRoundedRectangle(&row_rr, &red, 1.4, None);
                            } else if is_hov {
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
                                        right: px + pw - 256.0,
                                        bottom: ry + ROW_HEIGHT,
                                    },
                                    if is_sel { &black } else { &white },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if let Some(ref fmt) = type_fmt {
                                let tl: Vec<u16> =
                                    entry_type_label(&entry.name, entry.is_dir).encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &tl,
                                    fmt,
                                    &D2D_RECT_F {
                                        left: px + pw - 250.0,
                                        top: ry,
                                        right: px + pw - 134.0,
                                        bottom: ry + ROW_HEIGHT,
                                    },
                                    if is_sel { &black } else { &muted },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if let Some(ref fmt) = sz_fmt {
                                let meta = if entry.is_dir {
                                    "—".to_string()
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

                        // List scrollbar
                        if filtered.len() > vis {
                            let track_top = list_top;
                            let track_bot =
                                list_top + vis as f32 * ROW_PITCH - (ROW_PITCH - ROW_HEIGHT);
                            draw_scrollbar(
                                dc,
                                px + pw - 26.0,
                                track_top,
                                track_bot,
                                vis,
                                filtered.len(),
                                self.scroll_offset,
                                &track_bg,
                                &muted,
                            );
                        }
                    }

                    FileViewMode::Grid => {
                        let grid_left = px + 206.0;
                        let grid_right = px + pw - 34.0;
                        let grid_top = py + CONTENT_TOP_OFFSET;
                        let vis_rows = self.visible_rows();
                        let vis_cap = self.visible_capacity();
                        let card_w = (grid_right - grid_left - GRID_GAP * (GRID_COLS as f32 - 1.0))
                            / GRID_COLS as f32;
                        let gname_fmt = fonts.format(FONT_SANS, 11.5, true, false).ok();
                        if let Some(ref fmt) = gname_fmt {
                            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        }
                        let gmeta_fmt = fonts.format(FONT_MONO, 9.0, false, false).ok();
                        if let Some(ref fmt) = gmeta_fmt {
                            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        }

                        for (slot, entry) in
                            filtered.iter().skip(self.scroll_offset).take(vis_cap).enumerate()
                        {
                            let col = slot % GRID_COLS;
                            let row = slot / GRID_COLS;
                            let cx = grid_left + col as f32 * (card_w + GRID_GAP);
                            let cy = grid_top + row as f32 * GRID_ROW_PITCH;
                            let card_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: cx,
                                    top: cy,
                                    right: cx + card_w,
                                    bottom: cy + GRID_CARD_H,
                                },
                                radiusX: 16.0,
                                radiusY: 16.0,
                            };
                            let is_sel = self.selected_idx == Some(self.scroll_offset + slot);
                            let is_hov = self.hover == FilesHover::Item(slot);
                            dc.FillRoundedRectangle(
                                &card_rr,
                                if is_sel {
                                    &white
                                } else if is_hov {
                                    &hover_bg
                                } else {
                                    &card
                                },
                            );
                            if is_sel {
                                dc.DrawRoundedRectangle(&card_rr, &red, 1.6, None);
                            } else {
                                dc.DrawRoundedRectangle(
                                    &card_rr,
                                    if is_hov { &border_hi } else { &border },
                                    0.9,
                                    None,
                                );
                            }

                            // Inner dark preview frame: real Windows thumbnail (images/videos/PDF/PSD/folders)
                            // with instant fallback to crisp Nothing monochrome SVG icon.
                            let prev_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: cx + 10.0,
                                    top: cy + 10.0,
                                    right: cx + card_w - 10.0,
                                    bottom: cy + 78.0,
                                },
                                radiusX: 11.0,
                                radiusY: 11.0,
                            };
                            dc.FillRoundedRectangle(&prev_rr, &preview_bg);
                            if !self
                                .thumbnails
                                .draw_thumbnail(dc, &entry.path, prev_rr.rect, alpha)
                            {
                                let ico = icon_for_entry(&entry.name, entry.is_dir);
                                let ico_sz = 28.0;
                                svgs.draw_icon(
                                    dc,
                                    ico,
                                    cx + (card_w - ico_sz) * 0.5,
                                    cy + 10.0 + (68.0 - ico_sz) * 0.5,
                                    ico_sz,
                                    "#FFFFFF",
                                );
                            }

                            if let Some(ref fmt) = gname_fmt {
                                let nu: Vec<u16> = entry.name.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &nu,
                                    fmt,
                                    &D2D_RECT_F {
                                        left: cx + 11.0,
                                        top: cy + 84.0,
                                        right: cx + card_w - 11.0,
                                        bottom: cy + 102.0,
                                    },
                                    if is_sel { &black } else { &white },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if let Some(ref fmt) = gmeta_fmt {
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
                                        left: cx + 11.0,
                                        top: cy + 104.0,
                                        right: cx + card_w - 11.0,
                                        bottom: cy + 120.0,
                                    },
                                    if is_sel { &dim } else { &muted },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }

                        let total_rows = filtered.len().div_ceil(GRID_COLS);
                        if total_rows > vis_rows {
                            let track_top = grid_top;
                            let track_bot = grid_top + vis_rows as f32 * GRID_ROW_PITCH - GRID_GAP;
                            draw_scrollbar(
                                dc,
                                px + pw - 26.0,
                                track_top,
                                track_bot,
                                vis_rows,
                                total_rows,
                                self.scroll_offset / GRID_COLS,
                                &track_bg,
                                &muted,
                            );
                        }
                    }

                    FileViewMode::Columns => {
                        let (col_left, col_right) = Self::columns_rects(px, py, pw, ph);
                        let left_rr = D2D1_ROUNDED_RECT {
                            rect: col_left,
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        let right_rr = D2D1_ROUNDED_RECT {
                            rect: col_right,
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        dc.FillRoundedRectangle(&left_rr, &sb_bg);
                        dc.DrawRoundedRectangle(&left_rr, &border, 0.9, None);
                        dc.FillRoundedRectangle(&right_rr, &sb_bg);
                        dc.DrawRoundedRectangle(&right_rr, &border, 0.9, None);

                        // Left/Middle Column List
                        let list_top = col_left.top + 10.0;
                        let vis = self.visible_rows();
                        let insp_target_idx = self.selected_idx.or(Some(self.scroll_offset));
                        for (slot, entry) in
                            filtered.iter().skip(self.scroll_offset).take(vis).enumerate()
                        {
                            let abs_idx = self.scroll_offset + slot;
                            let ry = list_top + slot as f32 * COL_ROW_PITCH;
                            let row_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: col_left.left + 10.0,
                                    top: ry,
                                    right: col_left.right - 16.0,
                                    bottom: ry + COL_ROW_HEIGHT,
                                },
                                radiusX: 11.0,
                                radiusY: 11.0,
                            };
                            let is_sel = insp_target_idx == Some(abs_idx);
                            let is_hov = self.hover == FilesHover::Item(slot);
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
                            if is_sel {
                                dc.DrawRoundedRectangle(&row_rr, &red, 1.4, None);
                            } else if is_hov {
                                dc.DrawRoundedRectangle(&row_rr, &border, 0.8, None);
                            }

                            let ico = icon_for_entry(&entry.name, entry.is_dir);
                            svgs.draw_icon(
                                dc,
                                ico,
                                row_rr.rect.left + 10.0,
                                ry + (COL_ROW_HEIGHT - 16.0) * 0.5,
                                16.0,
                                if is_sel { "#000000" } else { "#FFFFFF" },
                            );
                            if let Some(ref fmt) = pfmt {
                                let nu: Vec<u16> = entry.name.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &nu,
                                    fmt,
                                    &D2D_RECT_F {
                                        left: row_rr.rect.left + 34.0,
                                        top: ry,
                                        right: row_rr.rect.right - 22.0,
                                        bottom: ry + COL_ROW_HEIGHT,
                                    },
                                    if is_sel { &black } else { &white },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if let Some(ref fmt) = sz_fmt {
                                let chev: Vec<u16> = "›".encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &chev,
                                    fmt,
                                    &D2D_RECT_F {
                                        left: row_rr.rect.right - 22.0,
                                        top: ry,
                                        right: row_rr.rect.right - 10.0,
                                        bottom: ry + COL_ROW_HEIGHT,
                                    },
                                    if is_sel { &red } else { &dim },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }

                        if filtered.len() > vis {
                            let track_top = list_top;
                            let track_bot = list_top + vis as f32 * COL_ROW_PITCH
                                - (COL_ROW_PITCH - COL_ROW_HEIGHT);
                            draw_scrollbar(
                                dc,
                                col_left.right - 10.0,
                                track_top,
                                track_bot,
                                vis,
                                filtered.len(),
                                self.scroll_offset,
                                &track_bg,
                                &muted,
                            );
                        }

                        // Right Inspector Preview Card
                        if let Some(item) = self.inspector_item(&filtered) {
                            let (open_btn, copy_btn) = Self::inspector_action_rects(col_right);
                            let prev_h = ((open_btn.top - col_right.top - 148.0).clamp(86.0, 152.0))
                                .floor();
                            let prev_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: col_right.left + 16.0,
                                    top: col_right.top + 16.0,
                                    right: col_right.right - 16.0,
                                    bottom: col_right.top + 16.0 + prev_h,
                                },
                                radiusX: 14.0,
                                radiusY: 14.0,
                            };
                            dc.FillRoundedRectangle(&prev_rr, &preview_bg);
                            dc.DrawRoundedRectangle(&prev_rr, &border, 0.8, None);

                            if !self
                                .thumbnails
                                .draw_thumbnail(dc, &item.path, prev_rr.rect, alpha)
                            {
                                let ico = icon_for_entry(&item.name, item.is_dir);
                                let ico_sz = 44.0;
                                svgs.draw_icon(
                                    dc,
                                    ico,
                                    (prev_rr.rect.left + prev_rr.rect.right - ico_sz) * 0.5,
                                    (prev_rr.rect.top + prev_rr.rect.bottom - ico_sz) * 0.5,
                                    ico_sz,
                                    "#FFFFFF",
                                );
                            }

                            let text_y = prev_rr.rect.bottom + 14.0;
                            if let Ok(title_fmt) = fonts.format(FONT_SANS, 14.5, true, false) {
                                let _ = title_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                                let nu: Vec<u16> = item.name.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &nu,
                                    &title_fmt,
                                    &D2D_RECT_F {
                                        left: col_right.left + 16.0,
                                        top: text_y,
                                        right: col_right.right - 16.0,
                                        bottom: text_y + 22.0,
                                    },
                                    &white,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            if let Some(ref fmt) = type_fmt {
                                let sub = if item.is_dir {
                                    "FOLDER  ·  DIREKTORI".to_string()
                                } else {
                                    format!(
                                        "{}  ·  {}",
                                        entry_type_label(&item.name, false),
                                        format_size(item.size_bytes)
                                    )
                                };
                                let su: Vec<u16> = sub.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &su,
                                    fmt,
                                    &D2D_RECT_F {
                                        left: col_right.left + 16.0,
                                        top: text_y + 22.0,
                                        right: col_right.right - 16.0,
                                        bottom: text_y + 38.0,
                                    },
                                    &red,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }

                            // Metadata rows: UKURAN, DIUBAH, LOKASI
                            let meta_y = text_y + 48.0;
                            let meta_max_chars = (((col_right.right - col_right.left - 104.0) / 6.0)
                                .floor() as usize)
                                .max(12);
                            let loc_parent = item
                                .path
                                .parent()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_else(|| self.current_dir.to_string_lossy().into_owned());
                            let meta_rows = [
                                (
                                    "UKURAN",
                                    if item.is_dir {
                                        "Folder".to_string()
                                    } else {
                                        format_size(item.size_bytes)
                                    },
                                ),
                                ("DIUBAH", item.modified_display.clone()),
                                ("LOKASI", compact_path_display(&loc_parent, meta_max_chars)),
                            ];
                            if let Ok(mval_fmt) = fonts.format(FONT_MONO, 9.5, false, false) {
                                let _ = mval_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                                for (row_i, (k, v)) in meta_rows.iter().enumerate() {
                                    let ry = meta_y + row_i as f32 * 20.0;
                                    if ry + 16.0 > open_btn.top - 8.0 {
                                        break;
                                    }
                                    let ku: Vec<u16> = k.encode_utf16().collect();
                                    let vu: Vec<u16> = v.encode_utf16().collect();
                                    ID2D1RenderTarget::DrawText(
                                        dc,
                                        &ku,
                                        &mval_fmt,
                                        &D2D_RECT_F {
                                            left: col_right.left + 16.0,
                                            top: ry,
                                            right: col_right.left + 84.0,
                                            bottom: ry + 16.0,
                                        },
                                        &dim,
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                    ID2D1RenderTarget::DrawText(
                                        dc,
                                        &vu,
                                        &mval_fmt,
                                        &D2D_RECT_F {
                                            left: col_right.left + 88.0,
                                            top: ry,
                                            right: col_right.right - 16.0,
                                            bottom: ry + 16.0,
                                        },
                                        &muted,
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }

                            // Action buttons: BUKA BERKAS / SALIN LOKASI PATH
                            let open_hov = self.hover == FilesHover::InspectorOpen;
                            let copy_hov = self.hover == FilesHover::InspectorCopy;
                            let open_rr = D2D1_ROUNDED_RECT {
                                rect: open_btn,
                                radiusX: 16.0,
                                radiusY: 16.0,
                            };
                            let copy_rr = D2D1_ROUNDED_RECT {
                                rect: copy_btn,
                                radiusX: 16.0,
                                radiusY: 16.0,
                            };
                            dc.FillRoundedRectangle(
                                &open_rr,
                                if open_hov { &white_hov } else { &white },
                            );
                            dc.FillRoundedRectangle(
                                &copy_rr,
                                if copy_hov { &hover_bg } else { &card },
                            );
                            dc.DrawRoundedRectangle(
                                &copy_rr,
                                if copy_hov { &border_hi } else { &border },
                                0.9,
                                None,
                            );
                            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                                let open_lbl: Vec<u16> = if item.is_dir {
                                    "BUKA FOLDER"
                                } else {
                                    "BUKA BERKAS"
                                }
                                .encode_utf16()
                                .collect();
                                let copy_lbl: Vec<u16> =
                                    "SALIN LOKASI PATH".encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &open_lbl,
                                    &bfmt,
                                    &open_btn,
                                    &black,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                                ID2D1RenderTarget::DrawText(
                                    dc,
                                    &copy_lbl,
                                    &bfmt,
                                    &copy_btn,
                                    &white,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                        }
                    }
                }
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
                let mode_tag = match self.view_mode {
                    FileViewMode::List => "LIST",
                    FileViewMode::Grid => "GRID",
                    FileViewMode::Columns => "KOLOM",
                };
                let count_label = if self.search_query.is_empty() {
                    format!(
                        "{} ITEM  ·  MODE {}  ·  ↑↓ PILIH  ·  ENTER BUKA",
                        self.entries.len(),
                        mode_tag
                    )
                } else {
                    format!(
                        "{}/{} ITEM COCOK  ·  ESC HAPUS FILTER",
                        filtered.len(),
                        self.entries.len()
                    )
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

const MAX_FILE_THUMB_CACHE: usize = 48;
const FILE_THUMB_SIZE: i32 = 256;

struct RawThumbPixels {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
    has_alpha: bool,
}

struct CachedFileThumb {
    bitmap: ID2D1Bitmap1,
    width: f32,
    height: f32,
}

struct FileThumbState {
    bitmaps: HashMap<PathBuf, CachedFileThumb>,
    lru: VecDeque<PathBuf>,
    pending: HashMap<PathBuf, RawThumbPixels>,
    in_flight: HashSet<PathBuf>,
    no_thumb: HashSet<PathBuf>,
}

/// Async Shell Thumbnail cache using Windows `IShellItemImageFactory::GetImage`
/// (`SIIGBF_THUMBNAILONLY`) on a single idle-sleeping background STA thread.
/// Produces real previews for images, videos, PDFs, PSDs, and folders with zero UI stall.
struct FileThumbnailCache {
    state: RefCell<FileThumbState>,
    req_tx: Option<Sender<PathBuf>>,
    res_rx: Receiver<(PathBuf, Option<RawThumbPixels>)>,
    worker: Option<JoinHandle<()>>,
}

impl FileThumbnailCache {
    fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, Option<RawThumbPixels>)>();

        let worker = thread::Builder::new()
            .name("nothing-os-file-thumb-worker".to_string())
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
                while let Ok(path) = req_rx.recv() {
                    let pixels = extract_shell_thumbnail(&path, FILE_THUMB_SIZE);
                    if res_tx.send((path, pixels)).is_err() {
                        break;
                    }
                }
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok();

        Self {
            state: RefCell::new(FileThumbState {
                bitmaps: HashMap::new(),
                lru: VecDeque::new(),
                pending: HashMap::new(),
                in_flight: HashSet::new(),
                no_thumb: HashSet::new(),
            }),
            req_tx: Some(req_tx),
            res_rx,
            worker,
        }
    }

    fn poll_ready(&self) -> bool {
        let mut got_new = false;
        let mut st = self.state.borrow_mut();
        while let Ok((path, pixels_opt)) = self.res_rx.try_recv() {
            st.in_flight.remove(&path);
            if let Some(raw) = pixels_opt {
                st.pending.insert(path, raw);
                got_new = true;
            } else {
                if st.no_thumb.len() > 512 {
                    st.no_thumb.clear();
                }
                st.no_thumb.insert(path);
            }
        }
        got_new
    }

    fn draw_thumbnail(
        &self,
        dc: &ID2D1DeviceContext5,
        path: &Path,
        bounds: D2D_RECT_F,
        opacity: f32,
    ) -> bool {
        if opacity <= 0.02 || should_skip_thumbnail(path) {
            return false;
        }
        let _ = self.poll_ready();

        // Upload pending CPU pixels to D2D GPU bitmap if ready for this path.
        let pending_raw = self.state.borrow_mut().pending.remove(path);
        if let Some(raw) = pending_raw {
            if let Some(bmp) = create_file_thumb_bitmap(dc, &raw) {
                let mut st = self.state.borrow_mut();
                while st.bitmaps.len() >= MAX_FILE_THUMB_CACHE {
                    if let Some(old) = st.lru.pop_front() {
                        st.bitmaps.remove(&old);
                    } else {
                        break;
                    }
                }
                let key = path.to_path_buf();
                st.lru.push_back(key.clone());
                st.bitmaps.insert(
                    key,
                    CachedFileThumb {
                        bitmap: bmp,
                        width: raw.width as f32,
                        height: raw.height as f32,
                    },
                );
            }
        }

        let cached = {
            let st = self.state.borrow();
            st.bitmaps
                .get(path)
                .map(|c| (c.bitmap.clone(), c.width, c.height))
        };

        if let Some((bmp, w, h)) = cached {
            let dest = fit_rect_preserve_aspect(bounds, w, h, 4.0);
            unsafe {
                ID2D1RenderTarget::DrawBitmap(
                    dc,
                    &bmp,
                    Some(&dest),
                    opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            return true;
        }

        // Enqueue async extraction if not already in flight or known to have no thumbnail.
        let mut st = self.state.borrow_mut();
        if !st.in_flight.contains(path) && !st.no_thumb.contains(path) {
            if let Some(ref tx) = self.req_tx {
                let key = path.to_path_buf();
                if tx.send(key.clone()).is_ok() {
                    st.in_flight.insert(key);
                }
            }
        }
        false
    }
}

impl Drop for FileThumbnailCache {
    fn drop(&mut self) {
        self.req_tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn should_skip_thumbnail(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "dll" | "sys" | "tmp" | "log" | "ini" | "dat" | "bin" | "lock" | "pdb"
    )
}

fn fit_rect_preserve_aspect(bounds: D2D_RECT_F, img_w: f32, img_h: f32, pad: f32) -> D2D_RECT_F {
    let bw = (bounds.right - bounds.left - pad * 2.0).max(1.0);
    let bh = (bounds.bottom - bounds.top - pad * 2.0).max(1.0);
    if img_w <= 0.0 || img_h <= 0.0 {
        return D2D_RECT_F {
            left: bounds.left + pad,
            top: bounds.top + pad,
            right: bounds.right - pad,
            bottom: bounds.bottom - pad,
        };
    }
    let scale = (bw / img_w).min(bh / img_h);
    let dw = (img_w * scale).max(1.0);
    let dh = (img_h * scale).max(1.0);
    let cx = (bounds.left + bounds.right) * 0.5;
    let cy = (bounds.top + bounds.bottom) * 0.5;
    D2D_RECT_F {
        left: cx - dw * 0.5,
        top: cy - dh * 0.5,
        right: cx + dw * 0.5,
        bottom: cy + dh * 0.5,
    }
}

fn extract_shell_thumbnail(path: &Path, max_size: i32) -> Option<RawThumbPixels> {
    if !path.exists() {
        return None;
    }
    unsafe {
        let wide = HSTRING::from(path.as_os_str());
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&wide, None).ok()?;
        let hbmp = factory
            .GetImage(
                SIZE {
                    cx: max_size,
                    cy: max_size,
                },
                SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;

        let mut bm = BITMAP::default();
        let got_obj = GetObjectW(
            hbmp,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut std::ffi::c_void),
        );
        if got_obj == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            let _ = DeleteObject(hbmp);
            return None;
        }
        let w = bm.bmWidth;
        let h = bm.bmHeight;

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down BGRA
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        let hdc = GetDC(HWND::default());
        let lines = if !hdc.is_invalid() {
            let n = GetDIBits(
                hdc,
                hbmp,
                0,
                h as u32,
                Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            let _ = ReleaseDC(HWND::default(), hdc);
            n
        } else {
            0
        };
        let _ = DeleteObject(hbmp);
        if lines == 0 {
            return None;
        }

        // GDI opaque thumbnails (JPEG/video) often leave A=0; transparent PNG/folder thumbs set A>0.
        let mut any_alpha = false;
        let mut needs_premul = false;
        for px in pixels.chunks_exact(4) {
            let a = px[3];
            if a != 0 {
                any_alpha = true;
                if px[0] > a || px[1] > a || px[2] > a {
                    needs_premul = true;
                }
            }
        }
        if any_alpha && needs_premul {
            for px in pixels.chunks_exact_mut(4) {
                let a = px[3] as u16;
                px[0] = ((px[0] as u16 * a) / 255) as u8;
                px[1] = ((px[1] as u16 * a) / 255) as u8;
                px[2] = ((px[2] as u16 * a) / 255) as u8;
            }
        }

        Some(RawThumbPixels {
            width: w,
            height: h,
            pixels,
            has_alpha: any_alpha,
        })
    }
}

fn create_file_thumb_bitmap(
    dc: &ID2D1DeviceContext5,
    raw: &RawThumbPixels,
) -> Option<ID2D1Bitmap1> {
    if raw.width <= 0 || raw.height <= 0 {
        return None;
    }
    let alpha_mode = if raw.has_alpha {
        D2D1_ALPHA_MODE_PREMULTIPLIED
    } else {
        D2D1_ALPHA_MODE_IGNORE
    };
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: alpha_mode,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: raw.width as u32,
                height: raw.height as u32,
            },
            Some(raw.pixels.as_ptr() as *const std::ffi::c_void),
            (raw.width * 4) as u32,
            &props,
        )
        .ok()
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_scrollbar(
    dc: &ID2D1DeviceContext5,
    x: f32,
    track_top: f32,
    track_bot: f32,
    visible_units: usize,
    total_units: usize,
    offset_units: usize,
    track_brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    thumb_brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    let track_h = (track_bot - track_top).max(24.0);
    let track_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: x, top: track_top, right: x + 5.0, bottom: track_bot },
        radiusX: 2.5,
        radiusY: 2.5,
    };
    dc.FillRoundedRectangle(&track_rr, track_brush);

    let thumb_h = ((visible_units as f32 / total_units.max(1) as f32) * track_h).clamp(24.0, track_h);
    let max_off = total_units.saturating_sub(visible_units).max(1) as f32;
    let progress = (offset_units as f32 / max_off).clamp(0.0, 1.0);
    let thumb_top = track_top + progress * (track_h - thumb_h);
    let thumb_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: thumb_top,
            right: x + 5.0,
            bottom: thumb_top + thumb_h,
        },
        radiusX: 2.5,
        radiusY: 2.5,
    };
    dc.FillRoundedRectangle(&thumb_rr, thumb_brush);
}

fn in_rect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32) -> bool {
    x >= l && x <= r && y >= t && y <= b
}

fn in_d2d_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn paths_equal_ci(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Dynamically detects every mounted Windows logical drive (`A:`..=`Z:`) via `GetLogicalDrives`.
pub fn detect_logical_drives() -> Vec<(String, PathBuf)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for i in 0..26u32 {
        if (mask & (1u32 << i)) != 0 {
            let letter = (b'A' + i as u8) as char;
            let root = PathBuf::from(format!(r"{letter}:\"));
            if root.exists() {
                drives.push((format!("Drive {letter}:"), root));
            }
        }
    }
    if drives.is_empty() {
        drives.push(("Drive C:".to_string(), PathBuf::from(r"C:\")));
    }
    drives
}

fn build_sidebar_places() -> Vec<(String, PathBuf)> {
    let home = user_profile_dir();
    let mut places = vec![
        ("Desktop".to_string(), home.join("Desktop")),
        ("Downloads".to_string(), home.join("Downloads")),
        ("Documents".to_string(), home.join("Documents")),
        ("Pictures".to_string(), home.join("Pictures")),
    ];
    places.extend(detect_logical_drives());
    places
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

pub fn entry_type_label(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "FOLDER".to_string();
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "psd" | "heic" => {
            format!("GAMBAR {}", ext.to_ascii_uppercase())
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" => {
            format!("AUDIO {}", ext.to_ascii_uppercase())
        }
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" => {
            format!("VIDEO {}", ext.to_ascii_uppercase())
        }
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" => {
            format!("ARSIP {}", ext.to_ascii_uppercase())
        }
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "ps1"
        | "bat" | "cmd" | "sh" | "c" | "cpp" | "h" | "cs" | "go" | "java" | "html" | "css"
        | "sql" => "SKRIP / KODE".to_string(),
        "exe" | "msi" | "lnk" => "APLIKASI".to_string(),
        "" => "BERKAS".to_string(),
        _ => format!("DOKUMEN {}", ext.to_ascii_uppercase()),
    }
}

fn format_windows_filetime(ft_u64: u64) -> String {
    if ft_u64 == 0 {
        return "—".to_string();
    }
    let ft = FILETIME {
        dwLowDateTime: ft_u64 as u32,
        dwHighDateTime: (ft_u64 >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        if FileTimeToLocalFileTime(&ft, &mut local) == 0 {
            return "—".to_string();
        }
        if FileTimeToSystemTime(&local, &mut st) == 0 {
            return "—".to_string();
        }
    }
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MEI", "JUN", "JUL", "AGU", "SEP", "OKT", "NOV", "DES",
    ];
    let mon = MONTHS
        .get(st.wMonth.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("???");
    format!(
        "{:02} {} {} · {:02}:{:02}",
        st.wDay, mon, st.wYear, st.wHour, st.wMinute
    )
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
        let modified_display = meta
            .as_ref()
            .map(|m| format_windows_filetime(m.last_write_time()))
            .unwrap_or_else(|| "—".to_string());
        out.push(DirEntryItem {
            name,
            path,
            is_dir,
            size_bytes,
            modified_display,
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
                modified_display: "27 DES 2026 · 18:10".to_string(),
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
    fn detects_all_mounted_windows_drives_dynamically() {
        let drives = detect_logical_drives();
        assert!(!drives.is_empty());
        assert!(drives.iter().any(|(lbl, _)| lbl == "Drive C:"));
        // Verify every existing letter drive A..Z is included without hardcoding C/F only
        for letter in 'C'..='Z' {
            let root = PathBuf::from(format!(r"{letter}:\"));
            if root.exists() {
                assert!(
                    drives.iter().any(|(_, p)| paths_equal_ci(p, &root)),
                    "Missing mounted drive {letter}:\\"
                );
            }
        }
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
    fn view_switcher_cycles_list_grid_and_columns_via_header_clicks() {
        let mut fm = NothingFileManager::new(1920, 1080);
        fm.open = true;
        fm.entries = sample_entries(24);
        let (px, py, pw, _) = fm.panel_rect();
        assert_eq!(fm.view_mode, FileViewMode::List);

        let grid_seg = NothingFileManager::view_segment_rect(px, py, pw, 1);
        fm.hit_test_click(
            (grid_seg.left + grid_seg.right) * 0.5,
            (grid_seg.top + grid_seg.bottom) * 0.5,
        );
        assert_eq!(fm.view_mode, FileViewMode::Grid);
        assert!(fm.visible_capacity() >= GRID_COLS);

        // Scroll in grid mode steps by full 4-column rows
        fm.scroll(1);
        assert_eq!(fm.scroll_offset, GRID_COLS);

        let col_seg = NothingFileManager::view_segment_rect(px, py, pw, 2);
        fm.hit_test_click(
            (col_seg.left + col_seg.right) * 0.5,
            (col_seg.top + col_seg.bottom) * 0.5,
        );
        assert_eq!(fm.view_mode, FileViewMode::Columns);
    }

    #[test]
    fn columns_mode_inspects_on_first_click_and_supports_open_and_copy_path() {
        let mut fm = NothingFileManager::new(1920, 1080);
        fm.open = true;
        fm.entries = sample_entries(6);
        fm.set_view_mode(FileViewMode::Columns);
        let (px, py, pw, ph) = fm.panel_rect();
        let (col_left, col_right) = NothingFileManager::columns_rects(px, py, pw, ph);

        // First click on row 1 selects it for Inspector without launching externally
        let r1_y = col_left.top + 10.0 + COL_ROW_PITCH + 12.0;
        let first = fm.hit_test_click(col_left.left + 60.0, r1_y);
        assert_eq!(first, FileManagerAction::None);
        assert_eq!(fm.selected_idx, Some(1));

        // Clicking SALIN LOKASI PATH returns CopyPath for selected file
        let (open_btn, copy_btn) = NothingFileManager::inspector_action_rects(col_right);
        let copied = fm.hit_test_click(
            (copy_btn.left + copy_btn.right) * 0.5,
            (copy_btn.top + copy_btn.bottom) * 0.5,
        );
        assert_eq!(
            copied,
            FileManagerAction::CopyPath(r"C:\dummy\file_01.txt".into())
        );

        // Clicking BUKA BERKAS returns OpenExternal for selected file
        let opened = fm.hit_test_click(
            (open_btn.left + open_btn.right) * 0.5,
            (open_btn.top + open_btn.bottom) * 0.5,
        );
        assert_eq!(
            opened,
            FileManagerAction::OpenExternal(r"C:\dummy\file_01.txt".into())
        );
    }

    #[test]
    fn search_filter_keyboard_nav_and_escape_work_cleanly() {
        let mut fm = NothingFileManager::new(1920, 1080);
        fm.open = true;
        fm.entries = vec![
            DirEntryItem {
                name: "Alpha.rs".into(),
                path: PathBuf::from(r"C:\Alpha.rs"),
                is_dir: false,
                size_bytes: 10,
                modified_display: "—".into(),
            },
            DirEntryItem {
                name: "Beta.png".into(),
                path: PathBuf::from(r"C:\Beta.png"),
                is_dir: false,
                size_bytes: 20,
                modified_display: "—".into(),
            },
            DirEntryItem {
                name: "Gamma.rs".into(),
                path: PathBuf::from(r"C:\Gamma.rs"),
                is_dir: false,
                size_bytes: 30,
                modified_display: "—".into(),
            },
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
    fn fit_rect_preserves_aspect_ratio_for_portrait_and_landscape() {
        let bounds = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: 200.0,
            bottom: 100.0,
        };
        // Wide 16:9 image fits height (92px) and stays centered horizontally
        let wide = fit_rect_preserve_aspect(bounds, 1600.0, 900.0, 4.0);
        let wide_ratio = (wide.right - wide.left) / (wide.bottom - wide.top);
        assert!((wide_ratio - (16.0 / 9.0)).abs() < 0.02);

        // Tall portrait poster fits height (92px) without stretching horizontally
        let tall = fit_rect_preserve_aspect(bounds, 600.0, 1200.0, 4.0);
        let tall_ratio = (tall.right - tall.left) / (tall.bottom - tall.top);
        assert!((tall_ratio - 0.5).abs() < 0.02);
        assert!(tall.left > 50.0 && tall.right < 150.0);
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
