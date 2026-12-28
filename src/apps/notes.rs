//! Nothing Notes — Editorial True-Black Replacement for Windows Notepad (atomic debounced auto-save).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::apps::copy_to_windows_clipboard;
use crate::config::{default_config_path, FontMode, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, FONT_MONO, FONT_SANS, FONT_SERIF};
use crate::motion::Spring1D;

const TAB_LABELS: [&str; 3] = ["Catatan 1", "Catatan 2", "Catatan 3"];
const MAX_NOTE_BYTES: usize = 32_000;
const MAX_UNDO_HISTORY: usize = 64;
const AUTOSAVE_DEBOUNCE_SECS: f32 = 1.0;
const LINE_HEIGHT: f32 = 22.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum NotesHover {
    #[default]
    None,
    Close,
    Tab(usize),
    Undo,
    Copy,
    Clear,
    Save,
}

#[derive(Debug, Clone)]
pub struct NothingNotes {
    pub open: bool,
    pub content: String,
    pub status: String,
    pub anim: Spring1D,
    pub active_tab: usize,
    pub cursor_idx: usize,
    pub scroll_line: usize,
    tabs_content: [String; 3],
    tabs_paths: [PathBuf; 3],
    undo_stacks: [Vec<(String, usize)>; 3],
    dirty_save: bool,
    autosave_timer: f32,
    copied_timer: f32,
    font_mode: FontMode,
    hover: NotesHover,
    dragging_window: bool,
    window_pos: Option<(f32, f32)>,
    drag_offset: (f32, f32),
    screen_w: u32,
    screen_h: u32,
}

impl NothingNotes {
    pub fn new(screen_w: u32, screen_h: u32) -> Self {
        let base_dir = default_config_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::new_in_dir(screen_w, screen_h, &base_dir)
    }

    pub fn new_in_dir(screen_w: u32, screen_h: u32, base_dir: &Path) -> Self {
        let tabs_paths = [
            base_dir.join("notes.txt"),
            base_dir.join("notes_2.txt"),
            base_dir.join("notes_3.txt"),
        ];
        let default_first =
            "Catatan Nothing OS\n\nMulai mengetik langsung di sini — tersimpan otomatis."
                .to_string();
        let tab0 = fs::read_to_string(&tabs_paths[0]).unwrap_or(default_first);
        let tab1 = fs::read_to_string(&tabs_paths[1]).unwrap_or_default();
        let tab2 = fs::read_to_string(&tabs_paths[2]).unwrap_or_default();
        let cursor_idx = tab0.len();

        Self {
            open: false,
            content: tab0.clone(),
            status: "TERSIMPAN OTOMATIS".to_string(),
            anim: Spring1D::new(0.0),
            active_tab: 0,
            cursor_idx,
            scroll_line: 0,
            tabs_content: [tab0, tab1, tab2],
            tabs_paths,
            undo_stacks: [Vec::new(), Vec::new(), Vec::new()],
            dirty_save: false,
            autosave_timer: 0.0,
            copied_timer: 0.0,
            font_mode: FontMode::default(),
            hover: NotesHover::None,
            dragging_window: false,
            window_pos: None,
            drag_offset: (0.0, 0.0),
            screen_w,
            screen_h,
        }
    }

    pub fn open_panel(&mut self) {
        self.open = true;
        self.hover = NotesHover::None;
        self.clamp_cursor();
        self.ensure_caret_visible();
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.save();
        self.open = false;
        self.dragging_window = false;
        self.hover = NotesHover::None;
        self.anim.set_target(0.0);
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_window = false;
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging_window
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
        let dt_clamped = dt.clamp(0.0, 0.05);
        if self.copied_timer > 0.0 {
            self.copied_timer = (self.copied_timer - dt_clamped).max(0.0);
        }
        if self.dirty_save {
            self.autosave_timer -= dt_clamped;
            if self.autosave_timer <= 0.0 {
                self.save();
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        !self.anim.is_settled() || self.copied_timer > 0.0 || self.dirty_save
    }

    pub fn set_screen_size(&mut self, screen_w: u32, screen_h: u32) {
        self.screen_w = screen_w;
        self.screen_h = screen_h;
        if let Some((x, y)) = self.window_pos {
            self.window_pos = Some(self.clamp_pos(x, y));
        }
    }

    pub fn set_font_mode(&mut self, mode: FontMode) {
        self.font_mode = mode;
    }

    fn clamp_cursor(&mut self) {
        if self.cursor_idx > self.content.len() {
            self.cursor_idx = self.content.len();
        }
        while self.cursor_idx > 0 && !self.content.is_char_boundary(self.cursor_idx) {
            self.cursor_idx -= 1;
        }
    }

    fn push_undo_snapshot(&mut self) {
        let stack = &mut self.undo_stacks[self.active_tab];
        if let Some((last_text, _)) = stack.last() {
            if *last_text == self.content {
                return;
            }
        }
        stack.push((self.content.clone(), self.cursor_idx));
        if stack.len() > MAX_UNDO_HISTORY {
            stack.remove(0);
        }
    }

    fn mark_dirty(&mut self) {
        self.tabs_content[self.active_tab] = self.content.clone();
        self.dirty_save = true;
        self.autosave_timer = AUTOSAVE_DEBOUNCE_SECS;
        self.status = "BELUM DISIMPAN".to_string();
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx >= 3 || idx == self.active_tab {
            return;
        }
        if self.dirty_save {
            self.save();
        } else {
            self.tabs_content[self.active_tab] = self.content.clone();
        }
        self.active_tab = idx;
        self.content = self.tabs_content[idx].clone();
        self.cursor_idx = self.content.len();
        self.scroll_line = 0;
        self.ensure_caret_visible();
        self.status = "TERSIMPAN OTOMATIS".to_string();
    }

    pub fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        self.clamp_cursor();
        if self.content.len() + ch.len_utf8() <= MAX_NOTE_BYTES {
            if ch.is_whitespace() || self.undo_stacks[self.active_tab].is_empty() {
                self.push_undo_snapshot();
            }
            self.content.insert(self.cursor_idx, ch);
            self.cursor_idx += ch.len_utf8();
            self.mark_dirty();
            self.ensure_caret_visible();
        }
    }

    pub fn newline(&mut self) {
        self.clamp_cursor();
        if self.content.len() < MAX_NOTE_BYTES {
            self.push_undo_snapshot();
            self.content.insert(self.cursor_idx, '\n');
            self.cursor_idx += 1;
            self.mark_dirty();
            self.ensure_caret_visible();
        }
    }

    pub fn backspace(&mut self) {
        self.clamp_cursor();
        if self.cursor_idx == 0 {
            return;
        }
        self.push_undo_snapshot();
        let prev = prev_char_boundary(&self.content, self.cursor_idx);
        self.content.drain(prev..self.cursor_idx);
        self.cursor_idx = prev;
        self.mark_dirty();
        self.ensure_caret_visible();
    }

    pub fn delete_forward(&mut self) {
        self.clamp_cursor();
        if self.cursor_idx >= self.content.len() {
            return;
        }
        self.push_undo_snapshot();
        let next = next_char_boundary(&self.content, self.cursor_idx);
        self.content.drain(self.cursor_idx..next);
        self.mark_dirty();
        self.ensure_caret_visible();
    }

    pub fn move_left(&mut self) {
        self.clamp_cursor();
        if self.cursor_idx > 0 {
            self.cursor_idx = prev_char_boundary(&self.content, self.cursor_idx);
            self.ensure_caret_visible();
        }
    }

    pub fn move_right(&mut self) {
        self.clamp_cursor();
        if self.cursor_idx < self.content.len() {
            self.cursor_idx = next_char_boundary(&self.content, self.cursor_idx);
            self.ensure_caret_visible();
        }
    }

    pub fn move_home(&mut self) {
        self.clamp_cursor();
        let line_start = self.content[..self.cursor_idx]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        self.cursor_idx = line_start;
        self.ensure_caret_visible();
    }

    pub fn move_end(&mut self) {
        self.clamp_cursor();
        let line_end = self.content[self.cursor_idx..]
            .find('\n')
            .map(|rel| self.cursor_idx + rel)
            .unwrap_or(self.content.len());
        self.cursor_idx = line_end;
        self.ensure_caret_visible();
    }

    pub fn copy_all(&mut self) -> String {
        self.copied_timer = 1.4;
        self.content.clone()
    }

    pub fn paste_text(&mut self, text: &str) {
        let normalized: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
            .collect();
        if normalized.is_empty() {
            return;
        }
        self.clamp_cursor();
        self.push_undo_snapshot();
        let remaining = MAX_NOTE_BYTES.saturating_sub(self.content.len());
        if remaining == 0 {
            return;
        }
        let mut insert_slice = normalized.as_str();
        if insert_slice.len() > remaining {
            let mut end = remaining;
            while end > 0 && !insert_slice.is_char_boundary(end) {
                end -= 1;
            }
            insert_slice = &insert_slice[..end];
        }
        self.content.insert_str(self.cursor_idx, insert_slice);
        self.cursor_idx += insert_slice.len();
        self.mark_dirty();
        self.ensure_caret_visible();
    }

    pub fn undo(&mut self) {
        if let Some((prev_text, prev_cursor)) = self.undo_stacks[self.active_tab].pop() {
            self.content = prev_text;
            self.cursor_idx = prev_cursor;
            self.clamp_cursor();
            self.mark_dirty();
            self.status = "DIBATALKAN (UNDO)".to_string();
            self.ensure_caret_visible();
        }
    }

    pub fn clear(&mut self) {
        if !self.content.is_empty() {
            self.push_undo_snapshot();
        }
        self.content.clear();
        self.cursor_idx = 0;
        self.scroll_line = 0;
        self.save();
        self.status = "DIBERSIHKAN · CTRL+Z BATAL".to_string();
    }

    pub fn save_shortcut(&mut self) {
        self.save();
    }

    pub fn save(&mut self) {
        self.tabs_content[self.active_tab] = self.content.clone();
        let path = &self.tabs_paths[self.active_tab];
        if atomic_write_text(path, &self.content).is_ok() {
            self.dirty_save = false;
            self.autosave_timer = 0.0;
            self.status = "TERSIMPAN OTOMATIS".to_string();
        }
    }

    fn panel_size(&self) -> (f32, f32) {
        let w = 720.0_f32.min((self.screen_w as f32 - 48.0).max(460.0));
        let h = 540.0_f32.min((self.screen_h as f32 - 96.0).max(380.0));
        (w, h)
    }

    fn clamp_pos(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = self.panel_size();
        let max_x = (self.screen_w as f32 - w - 12.0).max(12.0);
        let max_y = (self.screen_h as f32 - h - 12.0).max(48.0);
        (x.clamp(12.0, max_x), y.clamp(48.0, max_y))
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let (w, h) = self.panel_size();
        let (x, y) = self.window_pos.map(|(px, py)| self.clamp_pos(px, py)).unwrap_or_else(|| {
            let cx = (self.screen_w as f32 - w) * 0.5;
            let cy = ((self.screen_h as f32 - h) * 0.5).max(48.0);
            (cx, cy)
        });
        (x, y, w, h)
    }

    pub fn visible_lines(&self) -> usize {
        let (_, _, _, ph) = self.panel_rect();
        // Editor inner area: top = py + 138.0, bottom = py + ph - 68.0 => height = ph - 206.0
        let avail = (ph - 206.0).max(LINE_HEIGHT * 4.0);
        ((avail / LINE_HEIGHT).floor() as usize).max(4)
    }

    fn max_wrap_cols(&self) -> usize {
        let (_, _, pw, _) = self.panel_rect();
        // Geist Mono 13.0pt (~7.8px/char); conservative 8.2px divisor guarantees
        // 100% uppercase/W lines + `▏` caret never clip horizontally at 460..720px.
        (((pw - 94.0) / 8.2).floor() as usize).clamp(32, 110)
    }

    pub fn scroll(&mut self, delta_lines: isize) {
        let (lines, _, _) = wrap_lines_with_cursor(&self.content, self.cursor_idx, self.max_wrap_cols());
        let vis = self.visible_lines();
        let max_off = lines.len().saturating_sub(vis);
        if delta_lines < 0 {
            self.scroll_line = self.scroll_line.saturating_sub((-delta_lines) as usize);
        } else {
            self.scroll_line = (self.scroll_line + delta_lines as usize).min(max_off);
        }
    }

    fn ensure_caret_visible(&mut self) {
        self.clamp_cursor();
        let (lines, caret_line, _) =
            wrap_lines_with_cursor(&self.content, self.cursor_idx, self.max_wrap_cols());
        let vis = self.visible_lines();
        if caret_line < self.scroll_line {
            self.scroll_line = caret_line;
        } else if caret_line >= self.scroll_line + vis {
            self.scroll_line = caret_line + 1 - vis;
        }
        let max_off = lines.len().saturating_sub(vis);
        if self.scroll_line > max_off {
            self.scroll_line = max_off;
        }
    }

    fn hit_target(&self, x: f32, y: f32) -> NotesHover {
        if !self.open {
            return NotesHover::None;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return NotesHover::None;
        }

        // Circular Close button
        let close_cx = px + pw - 26.0;
        let close_cy = py + 23.0;
        if (x - close_cx).hypot(y - close_cy) <= 15.0 {
            return NotesHover::Close;
        }

        // 3 Note Tab pills (row at py + 88.0 .. py + 116.0, non-overlapping down to pw = 460px)
        for i in 0..3 {
            let tl = px + 24.0 + i as f32 * 88.0;
            let tr = tl + 82.0;
            if in_rect(x, y, tl, py + 88.0, tr, py + 116.0) {
                return NotesHover::Tab(i);
            }
        }

        // Undo & Copy pills at right side of tab row
        if in_rect(x, y, px + pw - 160.0, py + 88.0, px + pw - 98.0, py + 116.0) {
            return NotesHover::Undo;
        }
        if in_rect(x, y, px + pw - 92.0, py + 88.0, px + pw - 24.0, py + 116.0) {
            return NotesHover::Copy;
        }

        // Footer Clear & Save buttons
        if in_rect(x, y, px + pw - 226.0, py + ph - 44.0, px + pw - 134.0, py + ph - 14.0) {
            return NotesHover::Clear;
        }
        if in_rect(x, y, px + pw - 126.0, py + ph - 44.0, px + pw - 24.0, py + ph - 14.0) {
            return NotesHover::Save;
        }

        NotesHover::None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.dragging_window && self.open {
            let next_pos = self.clamp_pos(x - self.drag_offset.0, y - self.drag_offset.1);
            if self.window_pos != Some(next_pos) {
                self.window_pos = Some(next_pos);
                return true;
            }
            return false;
        }
        let next = self.hit_target(x, y);
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        match self.hit_target(x, y) {
            NotesHover::Close => self.close(),
            NotesHover::Tab(idx) => self.switch_tab(idx),
            NotesHover::Undo => self.undo(),
            NotesHover::Copy => {
                let text = self.copy_all();
                copy_to_windows_clipboard(&text);
            }
            NotesHover::Clear => self.clear(),
            NotesHover::Save => self.save(),
            NotesHover::None => {
                if y <= py + 52.0 {
                    self.dragging_window = true;
                    self.drag_offset = (x - px, y - py);
                } else if in_rect(x, y, px + 24.0, py + 126.0, px + pw - 24.0, py + ph - 58.0) {
                    // Click-to-position caret inside editor text area
                    self.place_cursor_from_point(x, y);
                }
            }
        }
        true
    }

    fn place_cursor_from_point(&mut self, x: f32, y: f32) {
        self.clamp_cursor();
        let (px, py, _, _) = self.panel_rect();
        let (wrapped, _, _) =
            wrap_visual_lines(&self.content, self.cursor_idx, self.max_wrap_cols());
        if wrapped.is_empty() {
            self.cursor_idx = 0;
            return;
        }
        let vis_lines = self.visible_lines();
        let scroll_off = self.scroll_line.min(wrapped.len().saturating_sub(vis_lines));
        let rel_row = ((y - (py + 138.0)) / LINE_HEIGHT).floor().max(0.0) as usize;
        let line_idx = (scroll_off + rel_row).min(wrapped.len() - 1);
        let line = &wrapped[line_idx];

        const MONO_ADVANCE_PX: f32 = 7.8;
        let char_col = (((x - (px + 40.0)) / MONO_ADVANCE_PX).round().max(0.0)) as usize;
        let rel_byte = line
            .text
            .char_indices()
            .nth(char_col)
            .map(|(b, _)| b)
            .unwrap_or(line.text.len());
        self.cursor_idx = clamp_boundary(&self.content, line.byte_start + rel_byte);
        self.ensure_caret_visible();
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, base_py, pw, ph) = self.panel_rect();
        let py = base_py + (1.0 - alpha) * 14.0;

        let safe_cursor = clamp_boundary(&self.content, self.cursor_idx);
        let (visual_lines, caret_line, caret_col) =
            wrap_lines_with_cursor(&self.content, safe_cursor, self.max_wrap_cols());
        let vis_lines = self.visible_lines();
        let scroll_off = self.scroll_line.min(visual_lines.len().saturating_sub(vis_lines));

        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x08080B, 0.96 * alpha), None) else { return };
            let Ok(card) = dc.CreateSolidColorBrush(&hex_color(0x121217, alpha), None) else { return };
            let Ok(hover_bg) = dc.CreateSolidColorBrush(&hex_color(0x20202A, alpha), None) else { return };
            let Ok(track_bg) = dc.CreateSolidColorBrush(&hex_color(0x23232D, alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.20 * alpha), None) else { return };
            let Ok(border_hi) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.42 * alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(white_hov) = dc.CreateSolidColorBrush(&hex_color(0xE4E4EA, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0x52525B, alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };
            let Ok(amber) = dc.CreateSolidColorBrush(&hex_color(0xF59E0B, alpha), None) else { return };

            // Main container
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // Header bar
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px + 26.0, y: py + 23.0 },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &red,
            );
            if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let h: Vec<u16> = "NOTHING NOTES  ·  EDITORIAL".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &h,
                    &mfmt,
                    &D2D_RECT_F { left: px + 38.0, top: py + 10.0, right: px + pw - 54.0, bottom: py + 36.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Top-center subtle window drag grip
            let grip = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + pw * 0.5 - 20.0,
                    top: py + 7.0,
                    right: px + pw * 0.5 + 20.0,
                    bottom: py + 10.5,
                },
                radiusX: 1.75,
                radiusY: 1.75,
            };
            dc.FillRoundedRectangle(&grip, if self.dragging_window { &red } else { &border });

            // Centered circular close button
            let close_hov = self.hover == NotesHover::Close;
            let close_cx = px + pw - 26.0;
            let close_cy = py + 23.0;
            let close_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: close_cx, y: close_cy },
                radiusX: 13.0,
                radiusY: 13.0,
            };
            dc.FillEllipse(&close_ell, if close_hov { &red } else { &card });
            dc.DrawEllipse(&close_ell, if close_hov { &red } else { &border }, 1.0, None);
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

            // Editorial Title (respects FontMode)
            let title_family = match self.font_mode {
                FontMode::EditorialSerif => FONT_SERIF,
                FontMode::GeometricSans => FONT_SANS,
            };
            let title_bold = matches!(self.font_mode, FontMode::GeometricSans);
            if let Ok(sfmt) = fonts.format(title_family, 26.0, title_bold, false) {
                let _ = sfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let title: Vec<u16> = "Catatan Cepat".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &title,
                    &sfmt,
                    &D2D_RECT_F { left: px + 26.0, top: py + 44.0, right: px + pw - 26.0, bottom: py + 82.0 },
                    &white,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 3 Quick Note Tabs + Undo / Copy pills
            if let Ok(tfmt) = fonts.format(FONT_MONO, 9.5, true, true) {
                for (i, label) in TAB_LABELS.iter().enumerate() {
                    let tl = px + 24.0 + i as f32 * 88.0;
                    let tr = tl + 82.0;
                    let tab_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: tl, top: py + 88.0, right: tr, bottom: py + 116.0 },
                        radiusX: 14.0,
                        radiusY: 14.0,
                    };
                    let active = i == self.active_tab;
                    let hovered = self.hover == NotesHover::Tab(i);
                    dc.FillRoundedRectangle(
                        &tab_rr,
                        if active {
                            &white
                        } else if hovered {
                            &hover_bg
                        } else {
                            &card
                        },
                    );
                    if !active {
                        dc.DrawRoundedRectangle(&tab_rr, if hovered { &border_hi } else { &border }, 0.9, None);
                    }
                    let tu: Vec<u16> = label.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &tu,
                        &tfmt,
                        &tab_rr.rect,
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

                // Undo pill
                let can_undo = !self.undo_stacks[self.active_tab].is_empty();
                let undo_hov = self.hover == NotesHover::Undo && can_undo;
                let undo_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + pw - 160.0, top: py + 88.0, right: px + pw - 98.0, bottom: py + 116.0 },
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                dc.FillRoundedRectangle(&undo_rr, if undo_hov { &hover_bg } else { &card });
                dc.DrawRoundedRectangle(&undo_rr, if undo_hov { &border_hi } else { &border }, 0.9, None);
                let uu: Vec<u16> = "UNDO".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &uu,
                    &tfmt,
                    &undo_rr.rect,
                    if !can_undo {
                        &dim
                    } else if undo_hov {
                        &white
                    } else {
                        &muted
                    },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                // Copy pill
                let copy_hov = self.hover == NotesHover::Copy;
                let copied = self.copied_timer > 0.0;
                let copy_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: px + pw - 92.0, top: py + 88.0, right: px + pw - 24.0, bottom: py + 116.0 },
                    radiusX: 14.0,
                    radiusY: 14.0,
                };
                dc.FillRoundedRectangle(
                    &copy_rr,
                    if copied {
                        &green
                    } else if copy_hov {
                        &hover_bg
                    } else {
                        &card
                    },
                );
                if !copied {
                    dc.DrawRoundedRectangle(&copy_rr, if copy_hov { &border_hi } else { &border }, 0.9, None);
                }
                let cu: Vec<u16> = (if copied { "DISALIN" } else { "SALIN" }).encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &cu,
                    &tfmt,
                    &copy_rr.rect,
                    if copied {
                        &black
                    } else if copy_hov {
                        &white
                    } else {
                        &muted
                    },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // Editor Card
            let ed = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px + 24.0,
                    top: py + 126.0,
                    right: px + pw - 24.0,
                    bottom: py + ph - 58.0,
                },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&ed, &card);
            dc.DrawRoundedRectangle(&ed, &border, 1.0, None);

            // Visible wrapped lines + exact caret marker (▏) in deterministic Geist Mono 13.0pt
            if let Ok(bfmt) = fonts.format(FONT_MONO, 13.0, false, false) {
                let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = bfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let text_top = py + 138.0;
                for (slot, line_text) in visual_lines.iter().skip(scroll_off).take(vis_lines).enumerate() {
                    let abs_line = scroll_off + slot;
                    let ry = text_top + slot as f32 * LINE_HEIGHT;
                    let rendered = if abs_line == caret_line {
                        insert_caret_marker(line_text, caret_col)
                    } else {
                        line_text.clone()
                    };
                    let lu: Vec<u16> = rendered.encode_utf16().collect();
                    ID2D1RenderTarget::DrawText(
                        dc,
                        &lu,
                        &bfmt,
                        &D2D_RECT_F {
                            left: px + 40.0,
                            top: ry,
                            right: px + pw - 42.0,
                            bottom: ry + LINE_HEIGHT,
                        },
                        &white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // Right-edge scrollbar thumb when note exceeds visible viewport
            if visual_lines.len() > vis_lines {
                let track_top = py + 138.0;
                let track_bot = py + ph - 68.0;
                let track_h = (track_bot - track_top).max(24.0);
                let track_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + pw - 34.0,
                        top: track_top,
                        right: px + pw - 29.0,
                        bottom: track_bot,
                    },
                    radiusX: 2.5,
                    radiusY: 2.5,
                };
                dc.FillRoundedRectangle(&track_rr, &track_bg);

                let thumb_h = ((vis_lines as f32 / visual_lines.len() as f32) * track_h).clamp(24.0, track_h);
                let max_off = (visual_lines.len() - vis_lines).max(1) as f32;
                let progress = (scroll_off as f32 / max_off).clamp(0.0, 1.0);
                let thumb_top = track_top + progress * (track_h - thumb_h);
                let thumb_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: px + pw - 34.0,
                        top: thumb_top,
                        right: px + pw - 29.0,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 2.5,
                    radiusY: 2.5,
                };
                dc.FillRoundedRectangle(&thumb_rr, &muted);
            }

            // Footer telemetry (lines, words, chars) + action buttons
            let logical_lines = self.content.split('\n').count();
            let words = self.content.split_whitespace().count();
            let chars = self.content.chars().count();
            if let Ok(mfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                let _ = mfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let st: Vec<u16> = format!(
                    "● {}  ·  {} BARIS  ·  {} KATA  ·  {} KAR",
                    self.status, logical_lines, words, chars
                )
                .encode_utf16()
                .collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &st,
                    &mfmt,
                    &D2D_RECT_F {
                        left: px + 26.0,
                        top: py + ph - 44.0,
                        right: px + pw - 236.0,
                        bottom: py + ph - 14.0,
                    },
                    if self.dirty_save { &amber } else { &green },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let clr_hov = self.hover == NotesHover::Clear;
            let sav_hov = self.hover == NotesHover::Save;
            let clr_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 226.0, top: py + ph - 44.0, right: px + pw - 134.0, bottom: py + ph - 14.0 },
                radiusX: 15.0,
                radiusY: 15.0,
            };
            dc.FillRoundedRectangle(&clr_btn, if clr_hov { &red } else { &card });
            dc.DrawRoundedRectangle(&clr_btn, if clr_hov { &red } else { &border }, 0.9, None);

            let sav_btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + pw - 126.0, top: py + ph - 44.0, right: px + pw - 24.0, bottom: py + ph - 14.0 },
                radiusX: 15.0,
                radiusY: 15.0,
            };
            dc.FillRoundedRectangle(&sav_btn, if sav_hov { &white_hov } else { &white });

            if let Ok(bfmt) = fonts.format(FONT_MONO, 10.0, true, true) {
                let c: Vec<u16> = "BERSIHKAN".encode_utf16().collect();
                let s: Vec<u16> = "SIMPAN".encode_utf16().collect();
                ID2D1RenderTarget::DrawText(dc, &c, &bfmt, &clr_btn.rect, if clr_hov { &white } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                ID2D1RenderTarget::DrawText(dc, &s, &bfmt, &sav_btn.rect, &black, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}

fn in_rect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32) -> bool {
    x >= l && x <= r && y >= t && y <= b
}

fn clamp_boundary(s: &str, idx: usize) -> usize {
    let mut out = idx.min(s.len());
    while out > 0 && !s.is_char_boundary(out) {
        out -= 1;
    }
    out
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len()).saturating_sub(1);
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    let mut i = idx + 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn insert_caret_marker(line: &str, char_col: usize) -> String {
    let mut out = String::with_capacity(line.len() + 4);
    let mut inserted = false;
    for (i, ch) in line.chars().enumerate() {
        if i == char_col {
            out.push('▏');
            inserted = true;
        }
        out.push(ch);
    }
    if !inserted {
        out.push('▏');
    }
    out
}

#[derive(Debug, Clone)]
struct WrappedLine {
    text: String,
    byte_start: usize,
}

fn wrap_visual_lines(
    content: &str,
    cursor_idx: usize,
    max_cols: usize,
) -> (Vec<WrappedLine>, usize, usize) {
    let cols = max_cols.max(8);
    let target = clamp_boundary(content, cursor_idx);
    let mut lines: Vec<WrappedLine> = Vec::new();
    let mut caret_line = 0usize;
    let mut caret_col = 0usize;
    let mut caret_found = false;

    let mut line_start_byte = 0usize;
    for raw_line in content.split('\n') {
        let raw_end_byte = line_start_byte + raw_line.len();
        if raw_line.is_empty() {
            let line_idx = lines.len();
            lines.push(WrappedLine {
                text: String::new(),
                byte_start: line_start_byte,
            });
            if !caret_found && target >= line_start_byte && target <= raw_end_byte {
                caret_line = line_idx;
                caret_col = 0;
                caret_found = true;
            }
        } else {
            let char_indices: Vec<(usize, char)> = raw_line.char_indices().collect();
            let mut seg_start = 0usize;
            while seg_start < char_indices.len() {
                let mut seg_end = (seg_start + cols).min(char_indices.len());
                if seg_end < char_indices.len() {
                    if let Some(ws) = (seg_start..seg_end)
                        .rev()
                        .find(|&k| char_indices[k].1 == ' ')
                    {
                        if ws > seg_start {
                            seg_end = ws + 1;
                        }
                    }
                }
                let byte_s = line_start_byte + char_indices[seg_start].0;
                let byte_e = if seg_end < char_indices.len() {
                    line_start_byte + char_indices[seg_end].0
                } else {
                    raw_end_byte
                };
                let slice = &content[byte_s..byte_e];
                let line_idx = lines.len();
                lines.push(WrappedLine {
                    text: slice.to_string(),
                    byte_start: byte_s,
                });

                let is_last_seg = seg_end == char_indices.len();
                let in_seg = if is_last_seg {
                    target >= byte_s && target <= byte_e
                } else {
                    target >= byte_s && target < byte_e
                };
                if !caret_found && in_seg {
                    caret_line = line_idx;
                    caret_col = content[byte_s..target].chars().count();
                    caret_found = true;
                }
                seg_start = seg_end;
            }
        }
        line_start_byte = raw_end_byte + 1;
    }

    if lines.is_empty() {
        lines.push(WrappedLine {
            text: String::new(),
            byte_start: 0,
        });
    }
    if !caret_found {
        caret_line = lines.len() - 1;
        caret_col = lines[caret_line].text.chars().count();
    }
    (lines, caret_line, caret_col)
}

/// Wraps `content` into visual lines of at most `max_cols` chars and resolves the exact
/// `(caret_visual_line, caret_char_col)` for byte index `cursor_idx`.
pub fn wrap_lines_with_cursor(
    content: &str,
    cursor_idx: usize,
    max_cols: usize,
) -> (Vec<String>, usize, usize) {
    let (wrapped, caret_line, caret_col) = wrap_visual_lines(content, cursor_idx, max_cols);
    let texts = wrapped.into_iter().map(|l| l.text).collect();
    (texts, caret_line, caret_col)
}

pub fn atomic_write_text(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "notes.txt".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_notes_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("nothing_notes_{tag}_{}_{nanos}", std::process::id()))
    }

    #[test]
    fn notes_types_and_backspaces_cleanly() {
        let dir = temp_notes_dir("basic");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.content.clear();
        n.type_char('A');
        n.type_char('B');
        n.newline();
        n.backspace();
        assert_eq!(n.content, "AB");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_caret_movement_mid_text_edit_and_delete_forward() {
        let dir = temp_notes_dir("caret");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.content.clear();
        n.paste_text("Hello World");
        n.move_home();
        assert_eq!(n.cursor_idx, 0);
        n.move_right();
        n.move_right();
        n.delete_forward();
        assert_eq!(n.content, "Helo World");
        n.type_char('l');
        assert_eq!(n.content, "Hello World");
        n.move_end();
        assert_eq!(n.cursor_idx, n.content.len());
        n.move_left();
        n.backspace();
        assert_eq!(n.content, "Hello Word");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_undo_recovers_after_clear_and_debounced_atomic_save_persists() {
        let dir = temp_notes_dir("undo_save");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.content.clear();
        n.paste_text("Penting: Jangan hilang!");
        n.clear();
        assert!(n.content.is_empty());

        n.undo();
        assert_eq!(n.content, "Penting: Jangan hilang!");
        assert!(n.dirty_save);

        // Step past 1.0s debounce -> triggers atomic save
        for _ in 0..25 {
            n.step(0.05);
        }
        assert!(!n.dirty_save);
        let saved = fs::read_to_string(dir.join("notes.txt")).expect("notes.txt should exist");
        assert_eq!(saved, "Penting: Jangan hilang!");
        assert!(!dir.join("notes.txt.tmp").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_multi_tab_and_vertical_scrolling_keep_caret_visible() {
        let dir = temp_notes_dir("tabs_scroll");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.content.clear();
        let long_text = (1..=30).map(|i| format!("Baris {i}")).collect::<Vec<_>>().join("\n");
        n.paste_text(&long_text);
        let vis = n.visible_lines();
        assert!(n.scroll_line >= 30 - vis);

        n.scroll(-100);
        assert_eq!(n.scroll_line, 0);

        n.switch_tab(1);
        assert_eq!(n.active_tab, 1);
        assert!(n.content.is_empty());
        n.paste_text("Tab kedua");
        n.save_shortcut();

        n.switch_tab(0);
        assert!(n.content.starts_with("Baris 1\n"));
        n.switch_tab(1);
        assert_eq!(n.content, "Tab kedua");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_click_inside_editor_positions_caret_accurately() {
        let dir = temp_notes_dir("click_caret");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.open = true;
        n.content.clear();
        n.paste_text("Pertama\nKedua12345");
        let (px, py, _, _) = n.panel_rect();
        // Click row 1 ("Kedua12345"), col 5 (~5 * 7.8 = 39px from text left)
        let click_x = px + 40.0 + 5.0 * 7.8;
        let click_y = py + 138.0 + LINE_HEIGHT + 10.0;
        assert!(n.hit_test_click(click_x, click_y));
        assert_eq!(n.cursor_idx, "Pertama\nKedua".len());
        n.type_char('_');
        assert_eq!(n.content, "Pertama\nKedua_12345");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_title_bar_drags_window_smoothly() {
        let dir = temp_notes_dir("drag_window");
        let mut n = NothingNotes::new_in_dir(1920, 1080, &dir);
        n.open_panel();
        let (x0, y0, _, _) = n.panel_rect();
        assert!(n.hit_test_click(x0 + 150.0, y0 + 22.0));
        assert!(n.is_dragging());
        assert!(n.on_mouse_move(x0 + 270.0, y0 + 92.0));
        let (x1, y1, _, _) = n.panel_rect();
        assert!((x1 - (x0 + 120.0)).abs() < 1.0);
        assert!((y1 - (y0 + 70.0)).abs() < 1.0);
        n.on_mouse_up();
        assert!(!n.is_dragging());
        let _ = fs::remove_dir_all(&dir);
    }
}
