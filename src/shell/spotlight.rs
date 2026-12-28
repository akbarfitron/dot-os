//! Spotlight instant search (`Alt+Space`), instant math calculator, and 4x3 Nothing App Library (`Win`).

use std::collections::HashSet;
use std::path::Path;

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};

use crate::config::{AppConfig, PinnedApp, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;

const MAX_INDEXED_APPS: usize = 200;
const MAX_QUERY_CHARS: usize = 128;
const MAX_SCAN_DEPTH: usize = 5;

/// Evaluates a basic arithmetic expression (`+`, `-`, `*`, `/`, `×`, `÷`, unary `+/-`, parentheses, decimals).
/// Returns `None` on empty input, non-math text, syntax errors, division by zero, or non-finite results.
pub fn eval_math_expr(input: &str) -> Option<f64> {
    let chars: Vec<char> = input.chars().collect();
    let mut parser = MathParser { chars, pos: 0 };
    parser.skip_ws();
    if parser.pos >= parser.chars.len() {
        return None;
    }
    let val = parser.parse_expr()?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() || !val.is_finite() {
        return None;
    }
    Some(if val == 0.0 { 0.0 } else { val })
}

struct MathParser {
    chars: Vec<char>,
    pos: usize,
}

impl MathParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    let rhs = self.parse_term()?;
                    lhs += rhs;
                }
                Some('-') => {
                    self.pos += 1;
                    let rhs = self.parse_term()?;
                    lhs -= rhs;
                }
                _ => break,
            }
            if !lhs.is_finite() {
                return None;
            }
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('*') | Some('×') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    lhs *= rhs;
                }
                Some('/') | Some('÷') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    lhs /= rhs;
                }
                _ => break,
            }
            if !lhs.is_finite() {
                return None;
            }
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.peek() {
            Some('+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some('-') => {
                self.pos += 1;
                let v = self.parse_unary()?;
                Some(-v)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.peek() {
            Some('(') => {
                self.pos += 1;
                let val = self.parse_expr()?;
                self.skip_ws();
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                Some(val)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        let mut seen_dot = false;
        let mut seen_digit = false;

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                seen_digit = true;
                self.pos += 1;
            } else if c == '.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }

        if !seen_digit {
            return None;
        }
        // Reject malformed adjacent dot like `1.2.3`.
        if self.peek() == Some('.') {
            return None;
        }

        let s: String = self.chars[start..self.pos].iter().collect();
        let v: f64 = s.parse().ok()?;
        v.is_finite().then_some(v)
    }
}

fn format_math_value(val: f64) -> String {
    if (val - val.round()).abs() < 1e-9 && val.abs() < 1e15 {
        format!("{:.0}", val.round())
    } else {
        let s = format!("{:.6}", val);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotlightAction {
    None,
    KeepOpen,
    Launch(String),
    CopyMath(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotlightResult {
    pub label: String,
    pub subtitle: String,
    pub icon_svg: String,
    pub target: String,
}

#[derive(Debug, Clone)]
pub struct SpotlightOverlay {
    pub open: bool,
    pub show_library: bool,
    pub query: String,
    pub all_selected: bool,
    pub anim: Spring1D,
    pub indexed_apps: Vec<PinnedApp>,
    pub selected_idx: usize,
    pub scroll_offset: usize,
    pub hovered_row: Option<usize>,
    pub hovered_math: bool,
    pub hovered_lib_idx: Option<usize>,
}

impl SpotlightOverlay {
    pub fn new(cfg: &AppConfig) -> Self {
        let mut indexed_apps: Vec<PinnedApp> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        // 1) Built-in Nothing OS native apps + essential Windows 11 UWP/System apps
        //    (so Snipping Tool, Calculator, Calendar, Notes, Store, Photos, Settings, etc. are ALWAYS searchable!)
        let builtins: &[(&str, &str, &str, &str)] = &[
            ("windows-explorer", "File Explorer", "files.svg", "explorer.exe"),
            ("nothing-calc", "Calculator · Kalkulator (N-Calc)", "calculator.svg", "calc.exe"),
            ("nothing-notes", "Notepad · Notes (Nothing Notes)", "notes.svg", "notepad.exe"),
            ("nothing-calendar", "Calendar · Kalender Nothing", "calendar.svg", "nothing:calendar"),
            ("nothing-customize", "Customize Nothing · Tema", "settings.svg", "nothing:customize"),
            ("snipping-tool", "Snipping Tool · Screenshot", "snipping_tool.svg", "ms-screenclip:"),
            ("windows-settings", "Windows Settings · Pengaturan", "settings.svg", "ms-settings:"),
            ("microsoft-store", "Microsoft Store", "microsoft_store.svg", "ms-windows-store:"),
            ("photos", "Photos · Galeri Foto", "gallery.svg", "ms-photos:"),
            ("clock", "Windows Clock · Jam & Alarm", "clock.svg", "ms-clock:"),
            ("terminal", "Windows Terminal", "terminal.svg", "wt.exe"),
            ("powershell", "PowerShell", "powershell.svg", "powershell.exe"),
            ("cmd", "Command Prompt (CMD)", "terminal.svg", "cmd.exe"),
            ("taskmgr", "Task Manager · Monitor Sistem", "task_manager.svg", "taskmgr.exe"),
            ("control-panel", "Control Panel · Panel Kontrol", "control_panel.svg", "control.exe"),
            ("windows-security", "Windows Security · Defender", "windows_security.svg", "windowsdefender:"),
            ("regedit", "Registry Editor · Regedit", "registry_editor.svg", "regedit.exe"),
            ("disk-cleanup", "Disk Cleanup · Bersihkan Disk", "disk_cleanup.svg", "cleanmgr.exe"),
            ("event-viewer", "Event Viewer", "event_viewer.svg", "eventvwr.msc"),
            ("services", "Services · Layanan Windows", "services.svg", "services.msc"),
            ("remote-desktop", "Remote Desktop Connection", "remote_desktop.svg", "mstsc.exe"),
            ("magnifier", "Magnifier · Kaca Pembesar", "magnifier.svg", "magnify.exe"),
            ("osk", "On-Screen Keyboard (OSK)", "keyboard_osk.svg", "osk.exe"),
            ("live-captions", "Live Captions", "live_captions.svg", "livecaptions.exe"),
            ("game-bar", "Xbox Game Bar", "game_bar.svg", "ms-gamebar:"),
            ("windows-backup", "Windows Backup", "backup.svg", "ms-settings:backup"),
            ("print-mgmt", "Print Management", "print_mgmt.svg", "printmanagement.msc"),
            ("paint", "Paint", "gallery.svg", "mspaint.exe"),
            ("sound-recorder", "Sound Recorder · Perekam Suara", "recorder.svg", "ms-callrecording:"),
            ("whatsapp", "WhatsApp", "whatsapp.svg", "whatsapp:"),
            ("discord", "Discord", "discord.svg", "discord:"),
            ("spotify", "Spotify · Music", "music.svg", "spotify:"),
            ("steam", "Steam", "steam.svg", "steam://open/main"),
        ];
        for (id, label, icon_svg, target) in builtins {
            if seen.insert(label.to_lowercase()) {
                indexed_apps.push(PinnedApp {
                    id: (*id).to_string(),
                    label: (*label).to_string(),
                    icon_svg: (*icon_svg).to_string(),
                    target: (*target).to_string(),
                });
            }
        }

        for app in &cfg.pinned_apps {
            if seen.insert(app.label.to_lowercase()) {
                indexed_apps.push(app.clone());
            }
        }

        for env_var in ["ProgramData", "APPDATA"] {
            if indexed_apps.len() >= MAX_INDEXED_APPS {
                break;
            }
            if let Some(base) = std::env::var_os(env_var) {
                let start_menu = Path::new(&base)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs");
                scan_start_menu_dir(&start_menu, 0, &mut indexed_apps, &mut seen);
            }
        }

        Self {
            open: false,
            show_library: false,
            query: String::new(),
            all_selected: false,
            anim: Spring1D::new(0.0),
            indexed_apps,
            selected_idx: 0,
            scroll_offset: 0,
            hovered_row: None,
            hovered_math: false,
            hovered_lib_idx: None,
        }
    }

    pub fn open_search(&mut self) {
        self.open = true;
        self.show_library = false;
        self.query.clear();
        self.all_selected = false;
        self.selected_idx = 0;
        self.scroll_offset = 0;
        self.hovered_row = None;
        self.hovered_math = false;
        self.hovered_lib_idx = None;
        self.anim.set_target(1.0);
    }

    pub fn open_with_library(&mut self) {
        self.open = true;
        self.show_library = true;
        self.query.clear();
        self.all_selected = false;
        self.selected_idx = 0;
        self.scroll_offset = 0;
        self.hovered_row = None;
        self.hovered_math = false;
        self.hovered_lib_idx = None;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.all_selected = false;
        self.hovered_row = None;
        self.hovered_math = false;
        self.hovered_lib_idx = None;
        self.anim.set_target(0.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 280.0, 26.0);
    }

    pub fn select_all(&mut self) {
        if !self.query.is_empty() {
            self.all_selected = true;
        }
    }

    pub fn copy_value(&self) -> Option<String> {
        if let Some(val) = self.math_result() {
            return Some(format_math_value(val));
        }
        if !self.query.is_empty() {
            return Some(self.query.clone());
        }
        None
    }

    pub fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.all_selected {
            self.query.clear();
            self.all_selected = false;
        }
        if self.query.chars().count() < MAX_QUERY_CHARS {
            self.query.push(ch);
            self.selected_idx = 0;
            self.scroll_offset = 0;
        }
    }

    pub fn backspace(&mut self) {
        if self.all_selected {
            self.query.clear();
            self.all_selected = false;
        } else {
            self.query.pop();
        }
        self.selected_idx = 0;
        self.scroll_offset = 0;
    }

    pub fn delete(&mut self) {
        if self.all_selected {
            self.query.clear();
            self.all_selected = false;
            self.selected_idx = 0;
            self.scroll_offset = 0;
        }
    }

    pub fn max_visible_rows(&self, screen_w: u32, screen_h: u32) -> usize {
        let (_, my, _, modal_h) = self.modal_rect(screen_w, screen_h);
        let mut content_y = my + 84.0;
        if self.math_result().is_some() {
            content_y += 84.0;
        }
        let row_h = 48.0;
        (((my + modal_h - 16.0) - content_y) / row_h)
            .floor()
            .max(1.0) as usize
    }

    fn ensure_selection_visible(&mut self, max_rows: usize) {
        let max_rows = max_rows.max(1);
        if self.selected_idx < self.scroll_offset {
            self.scroll_offset = self.selected_idx;
        } else if self.selected_idx >= self.scroll_offset + max_rows {
            self.scroll_offset = self.selected_idx + 1 - max_rows;
        }
    }

    pub fn select_prev(&mut self) {
        self.selected_idx = self.selected_idx.saturating_sub(1);
        let max_rows = if self.math_result().is_some() { 4 } else { 6 };
        self.ensure_selection_visible(max_rows);
    }

    pub fn select_next(&mut self) {
        let len = self.filtered_apps().len();
        if len == 0 {
            self.selected_idx = 0;
            self.scroll_offset = 0;
        } else {
            self.selected_idx = (self.selected_idx + 1).min(len - 1);
            let max_rows = if self.math_result().is_some() { 4 } else { 6 };
            self.ensure_selection_visible(max_rows);
        }
    }

    pub fn scroll(&mut self, delta_rows: isize, screen_w: u32, screen_h: u32) -> bool {
        if !self.open || (self.show_library && self.query.is_empty()) {
            return false;
        }
        let total = self.filtered_apps().len();
        let max_rows = self.max_visible_rows(screen_w, screen_h);
        let max_scroll = total.saturating_sub(max_rows);
        let next = if delta_rows < 0 {
            self.scroll_offset.saturating_sub((-delta_rows) as usize)
        } else {
            (self.scroll_offset + delta_rows as usize).min(max_scroll)
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            true
        } else {
            false
        }
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, screen_w: u32, screen_h: u32) -> bool {
        let mut next_row = None;
        let mut next_math = false;
        let mut next_lib = None;

        if self.open {
            let (mx, my, modal_w, modal_h) = self.modal_rect(screen_w, screen_h);
            if x >= mx && x <= mx + modal_w && y >= my && y <= my + modal_h {
                let mut content_y = my + 84.0;
                if self.math_result().is_some() {
                    if x >= mx + 20.0
                        && x <= mx + modal_w - 20.0
                        && y >= content_y
                        && y <= content_y + 70.0
                    {
                        next_math = true;
                    }
                    content_y += 84.0;
                }

                let library_mode = self.show_library && self.query.is_empty();
                if library_mode {
                    let cols = 4usize;
                    let rows = 3usize;
                    let grid_x = mx + 28.0;
                    let grid_w = modal_w - 56.0;
                    let cell_w = grid_w / cols as f32;
                    let cell_h = 112.0;
                    if x >= grid_x && x <= grid_x + grid_w && y >= content_y {
                        let col = ((x - grid_x) / cell_w) as isize;
                        let row = ((y - content_y) / cell_h) as isize;
                        if (0..cols as isize).contains(&col) && (0..rows as isize).contains(&row) {
                            let idx = (row as usize) * cols + (col as usize);
                            if idx < self.indexed_apps.len() {
                                next_lib = Some(idx);
                            }
                        }
                    }
                } else {
                    let max_rows = self.max_visible_rows(screen_w, screen_h);
                    let row_h = 48.0;
                    if x >= mx + 20.0 && x <= mx + modal_w - 20.0 && y >= content_y {
                        let vis_idx = ((y - content_y) / row_h) as usize;
                        if vis_idx < max_rows {
                            let real_idx = self.scroll_offset + vis_idx;
                            if real_idx < self.filtered_apps().len() {
                                next_row = Some(real_idx);
                            }
                        }
                    }
                }
            }
        }

        if next_row != self.hovered_row
            || next_math != self.hovered_math
            || next_lib != self.hovered_lib_idx
        {
            self.hovered_row = next_row;
            self.hovered_math = next_math;
            self.hovered_lib_idx = next_lib;
            true
        } else {
            false
        }
    }

    pub fn hit_test_click(
        &mut self,
        x: f32,
        y: f32,
        screen_w: u32,
        screen_h: u32,
    ) -> SpotlightAction {
        if !self.open {
            return SpotlightAction::None;
        }
        let (mx, my, modal_w, modal_h) = self.modal_rect(screen_w, screen_h);
        if x < mx || x > mx + modal_w || y < my || y > my + modal_h {
            return SpotlightAction::None;
        }

        // Top search bar pill -> keep Spotlight open for typing.
        if y >= my + 16.0 && y <= my + 74.0 {
            self.all_selected = false;
            return SpotlightAction::KeepOpen;
        }

        let mut content_y = my + 84.0;
        if let Some(val) = self.math_result() {
            if x >= mx + 20.0
                && x <= mx + modal_w - 20.0
                && y >= content_y
                && y <= content_y + 70.0
            {
                return SpotlightAction::CopyMath(format_math_value(val));
            }
            content_y += 84.0;
        }

        let library_mode = self.show_library && self.query.is_empty();
        if library_mode {
            let cols = 4usize;
            let rows = 3usize;
            let grid_x = mx + 28.0;
            let grid_w = modal_w - 56.0;
            let cell_w = grid_w / cols as f32;
            let cell_h = 112.0;
            if x >= grid_x && x <= grid_x + grid_w && y >= content_y {
                let col = ((x - grid_x) / cell_w) as isize;
                let row = ((y - content_y) / cell_h) as isize;
                if (0..cols as isize).contains(&col) && (0..rows as isize).contains(&row) {
                    let idx = (row as usize) * cols + (col as usize);
                    if let Some(app) = self.indexed_apps.get(idx) {
                        return SpotlightAction::Launch(app.target.clone());
                    }
                }
            }
            return SpotlightAction::KeepOpen;
        }

        let max_rows = self.max_visible_rows(screen_w, screen_h);
        let row_h = 48.0;
        if x >= mx + 20.0 && x <= mx + modal_w - 20.0 && y >= content_y {
            let vis_idx = ((y - content_y) / row_h) as usize;
            if vis_idx < max_rows {
                let real_idx = self.scroll_offset + vis_idx;
                let target = self
                    .filtered_apps()
                    .get(real_idx)
                    .map(|app| app.target.clone());
                if let Some(target) = target {
                    self.selected_idx = real_idx;
                    return SpotlightAction::Launch(target);
                }
            }
        }

        SpotlightAction::KeepOpen
    }

    pub fn modal_rect(&self, screen_w: u32, screen_h: u32) -> (f32, f32, f32, f32) {
        let sw = screen_w as f32;
        let sh = screen_h as f32;
        let modal_w = 640.0_f32.min((sw - 40.0).max(320.0));
        let library_mode = self.show_library && self.query.is_empty();
        let modal_h = if library_mode { 460.0 } else { 420.0 };
        let mx = (sw - modal_w) * 0.5;
        let my = ((sh - modal_h) * 0.40).max(48.0);
        (mx, my, modal_w, modal_h)
    }

    pub fn math_result(&self) -> Option<f64> {
        eval_math_expr(&self.query)
    }

    pub fn filtered_apps(&self) -> Vec<&PinnedApp> {
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return self.indexed_apps.iter().collect();
        }
        self.indexed_apps
            .iter()
            .filter(|app| {
                app.label.to_lowercase().contains(&q) || app.id.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn render(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        screen_w: u32,
        screen_h: u32,
    ) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if !self.open && alpha <= 0.005 {
            return;
        }
        let a = if self.open { alpha.max(0.05) } else { alpha };

        let library_mode = self.show_library && self.query.is_empty();
        let (mx, my, modal_w, modal_h) = self.modal_rect(screen_w, screen_h);

        let modal_bg = rgba_f(9, 9, 13, (0xE8 as f32 / 255.0) * a);
        let modal_rim = rgba_f(255, 255, 255, (0x28 as f32 / 255.0) * a);
        let pill_bg = rgba_f(22, 22, 27, 0.92 * a);
        let pill_rim = rgba_f(255, 255, 255, 0.14 * a);
        let row_sel_bg = rgba_f(255, 255, 255, 0.12 * a);
        let row_hover_bg = rgba_f(255, 255, 255, 0.06 * a);
        let badge_bg = rgba_f(20, 20, 24, 0.96 * a);
        let badge_hover_bg = rgba_f(34, 34, 42, 0.98 * a);
        let white = hex_color(0xFFFFFF, a);
        let muted = hex_color(0xFFFFFF, 0.58 * a);
        let black = hex_color(0x000000, a);
        let red = hex_color(COLOR_NOTHING_RED, a);

        unsafe {
            let Ok(modal_brush) = dc.CreateSolidColorBrush(&modal_bg, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&modal_rim, None) else {
                return;
            };
            let Ok(pill_brush) = dc.CreateSolidColorBrush(&pill_bg, None) else {
                return;
            };
            let Ok(pill_rim_brush) = dc.CreateSolidColorBrush(&pill_rim, None) else {
                return;
            };
            let Ok(sel_brush) = dc.CreateSolidColorBrush(&row_sel_bg, None) else {
                return;
            };
            let Ok(hover_brush) = dc.CreateSolidColorBrush(&row_hover_bg, None) else {
                return;
            };
            let Ok(badge_brush) = dc.CreateSolidColorBrush(&badge_bg, None) else {
                return;
            };
            let Ok(badge_hover_brush) = dc.CreateSolidColorBrush(&badge_hover_bg, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted, None) else {
                return;
            };
            let Ok(black_brush) = dc.CreateSolidColorBrush(&black, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red, None) else {
                return;
            };

            let Ok(query_fmt) = fonts.format(FONT_SANS, 16.0, false, false) else {
                return;
            };
            let _ = query_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(title_fmt) = fonts.format(FONT_SANS, 14.0, true, false) else {
                return;
            };
            let _ = title_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(sub_fmt) = fonts.format(FONT_MONO, 11.0, false, false) else {
                return;
            };
            let _ = sub_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(label_center_fmt) = fonts.format(FONT_SANS, 11.5, false, true) else {
                return;
            };
            let Ok(calc_tag_fmt) = fonts.format(FONT_MONO, 10.5, true, false) else {
                return;
            };
            let _ = calc_tag_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(ndot_fmt) = fonts.format(FONT_NDOT, 28.0, false, false) else {
                return;
            };
            let _ = ndot_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            // Centered Dark Transparent Glass modal (#09090DE8, r=28px, 1px #FFFFFF28 rim)
            let modal_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: mx,
                    top: my,
                    right: mx + modal_w,
                    bottom: my + modal_h,
                },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&modal_rr, &modal_brush);
            dc.DrawRoundedRectangle(&modal_rr, &rim_brush, 1.0, None);

            // Top search bar pill
            let pill_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: mx + 20.0,
                    top: my + 20.0,
                    right: mx + modal_w - 20.0,
                    bottom: my + 68.0,
                },
                radiusX: 24.0,
                radiusY: 24.0,
            };
            dc.FillRoundedRectangle(&pill_rr, &pill_brush);
            dc.DrawRoundedRectangle(
                &pill_rr,
                if self.all_selected { &red_brush } else { &pill_rim_brush },
                if self.all_selected { 1.4 } else { 1.0 },
                None,
            );

            if self.all_selected && !self.query.is_empty() {
                let sel_fill = rgba_f(215, 25, 33, 0.32 * a);
                if let Ok(sel_hi) = dc.CreateSolidColorBrush(&sel_fill, None) {
                    let hi_w = (self.query.chars().count() as f32 * 9.8 + 16.0)
                        .min((pill_rr.rect.right - pill_rr.rect.left) - 40.0)
                        .max(24.0);
                    let hi_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_rr.rect.left + 16.0,
                            top: pill_rr.rect.top + 8.0,
                            right: pill_rr.rect.left + 16.0 + hi_w,
                            bottom: pill_rr.rect.bottom - 8.0,
                        },
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    dc.FillRoundedRectangle(&hi_rr, &sel_hi);
                }
            }

            let search_text = if self.query.is_empty() {
                "Search apps or calculate..."
            } else {
                &self.query
            };
            let search_brush = if self.query.is_empty() {
                &muted_brush
            } else {
                &white_brush
            };
            draw_text(
                dc,
                search_text,
                &query_fmt,
                search_brush,
                pill_rr.rect.left + 20.0,
                pill_rr.rect.top,
                pill_rr.rect.right - 20.0,
                pill_rr.rect.bottom,
            );

            let mut content_y = my + 84.0;

            // Signature inverted pure-white strip when instant math evaluates
            if let Some(val) = self.math_result() {
                let calc_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: mx + 20.0,
                        top: content_y,
                        right: mx + modal_w - 20.0,
                        bottom: content_y + 70.0,
                    },
                    radiusX: 18.0,
                    radiusY: 18.0,
                };
                dc.FillRoundedRectangle(&calc_rr, &white_brush);
                if self.hovered_math {
                    dc.DrawRoundedRectangle(&calc_rr, &red_brush, 2.0, None);
                }
                draw_text(
                    dc,
                    if self.hovered_math {
                        "KALKULATOR INSTAN  ·  KLIK UNTUK SALIN"
                    } else {
                        "KALKULATOR INSTAN"
                    },
                    &calc_tag_fmt,
                    &red_brush,
                    calc_rr.rect.left + 18.0,
                    calc_rr.rect.top + 8.0,
                    calc_rr.rect.right - 18.0,
                    calc_rr.rect.top + 26.0,
                );
                let formatted = format!("= {}", format_math_value(val));
                draw_text(
                    dc,
                    &formatted,
                    &ndot_fmt,
                    &black_brush,
                    calc_rr.rect.left + 18.0,
                    calc_rr.rect.top + 26.0,
                    calc_rr.rect.right - 18.0,
                    calc_rr.rect.bottom - 6.0,
                );
                content_y += 84.0;
            }

            if library_mode {
                // 4x3 circular Nothing App Library grid
                let cols = 4usize;
                let rows = 3usize;
                let grid_x = mx + 28.0;
                let grid_w = modal_w - 56.0;
                let cell_w = grid_w / cols as f32;
                let cell_h = 112.0;

                for (idx, app) in self.indexed_apps.iter().take(cols * rows).enumerate() {
                    let col = idx % cols;
                    let row = idx / cols;
                    let cx = grid_x + cell_w * (col as f32 + 0.5);
                    let cy = content_y + cell_h * (row as f32) + 42.0;

                    let hovered = self.hovered_lib_idx == Some(idx);
                    let ell = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 30.0,
                        radiusY: 30.0,
                    };
                    dc.FillEllipse(
                        &ell,
                        if hovered {
                            &white_brush
                        } else {
                            &badge_brush
                        },
                    );
                    dc.DrawEllipse(
                        &ell,
                        if hovered {
                            &red_brush
                        } else {
                            &pill_rim_brush
                        },
                        if hovered { 1.6 } else { 1.0 },
                        None,
                    );

                    let stem = icon_stem(&app.icon_svg);
                    let icon_sz = 30.0;
                    let _ = svgs.draw_icon_alpha(
                        dc,
                        stem,
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        icon_sz,
                        if hovered { "#000000" } else { "#FFFFFF" },
                        a,
                    );

                    draw_text(
                        dc,
                        &app.label,
                        &label_center_fmt,
                        &white_brush,
                        cx - cell_w * 0.48,
                        cy + 34.0,
                        cx + cell_w * 0.48,
                        cy + 58.0,
                    );
                }
            } else {
                // Filtered app match list with circular Nothing SVG icons & viewport scrolling
                let matches = self.filtered_apps();
                let total = matches.len();
                let row_h = 48.0;
                let max_rows = self.max_visible_rows(screen_w, screen_h);
                let start = self.scroll_offset.min(total.saturating_sub(max_rows));

                for (vis_idx, app) in matches.into_iter().skip(start).take(max_rows).enumerate() {
                    let real_idx = start + vis_idx;
                    let ry = content_y + vis_idx as f32 * row_h;
                    let is_selected = real_idx == self.selected_idx;
                    let is_hovered = self.hovered_row == Some(real_idx);

                    if is_selected || is_hovered {
                        let sel_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: mx + 20.0,
                                top: ry + 2.0,
                                right: mx + modal_w - 26.0,
                                bottom: ry + row_h - 2.0,
                            },
                            radiusX: 14.0,
                            radiusY: 14.0,
                        };
                        dc.FillRoundedRectangle(
                            &sel_rr,
                            if is_selected { &sel_brush } else { &hover_brush },
                        );
                        if is_selected {
                            dc.DrawRoundedRectangle(&sel_rr, &red_brush, 1.0, None);
                        }
                    }

                    let cx = mx + 46.0;
                    let cy = ry + row_h * 0.5;
                    let ell = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillEllipse(
                        &ell,
                        if is_hovered {
                            &badge_hover_brush
                        } else {
                            &badge_brush
                        },
                    );
                    dc.DrawEllipse(&ell, &pill_rim_brush, 1.0, None);

                    let stem = icon_stem(&app.icon_svg);
                    let icon_sz = 18.0;
                    let _ = svgs.draw_icon_alpha(
                        dc,
                        stem,
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        icon_sz,
                        "#FFFFFF",
                        a,
                    );

                    draw_text(
                        dc,
                        &app.label,
                        &title_fmt,
                        &white_brush,
                        mx + 74.0,
                        ry + 4.0,
                        mx + modal_w - 164.0,
                        ry + row_h - 4.0,
                    );
                    draw_text(
                        dc,
                        &app.target,
                        &sub_fmt,
                        &muted_brush,
                        mx + modal_w - 160.0,
                        ry + 4.0,
                        mx + modal_w - 34.0,
                        ry + row_h - 4.0,
                    );
                }

                // Sleek scrollbar indicator when results exceed viewport
                if total > max_rows {
                    let track_top = content_y + 4.0;
                    let track_h = (max_rows as f32 * row_h - 8.0).max(24.0);
                    let thumb_h = (track_h * (max_rows as f32 / total as f32)).clamp(20.0, track_h);
                    let max_scroll = (total - max_rows).max(1) as f32;
                    let ratio = (start as f32 / max_scroll).clamp(0.0, 1.0);
                    let thumb_y = track_top + (track_h - thumb_h) * ratio;
                    let sb_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: mx + modal_w - 14.0,
                            top: thumb_y,
                            right: mx + modal_w - 10.0,
                            bottom: thumb_y + thumb_h,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    dc.FillRoundedRectangle(&sb_rr, &rim_brush);
                }
            }
        }
    }
}

fn icon_stem(icon_svg: &str) -> &str {
    icon_svg.strip_suffix(".svg").unwrap_or(icon_svg)
}

fn guess_svg_for_name(lower_name: &str) -> &'static str {
    crate::shell::dock::map_shortcut_name_to_svg(lower_name)
}

fn scan_start_menu_dir(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PinnedApp>,
    seen: &mut HashSet<String>,
) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_INDEXED_APPS {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_INDEXED_APPS {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            scan_start_menu_dir(&path, depth + 1, out, seen);
            continue;
        }
        let is_lnk = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false);
        if !is_lnk {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = stem.to_lowercase();
        if !seen.insert(lower.clone()) {
            continue;
        }
        let id: String = lower
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        out.push(PinnedApp {
            id,
            label: stem.to_string(),
            icon_svg: guess_svg_for_name(&lower).to_string(),
            target: path.to_string_lossy().into_owned(),
        });
    }
}

unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    format: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let rect = D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    };
    ID2D1RenderTarget::DrawText(
        dc,
        &wide,
        format,
        &rect,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_math_handles_valid_and_invalid_inputs() {
        assert_eq!(eval_math_expr("1920 * 1.25"), Some(2400.0));
        assert_eq!(eval_math_expr("(10 + 5) * 2"), Some(30.0));
        assert_eq!(eval_math_expr("10 / 0"), None);
        assert_eq!(eval_math_expr("(10 + 5"), None);
        assert_eq!(eval_math_expr("hello"), None);
        assert_eq!(eval_math_expr("-5 + 12"), Some(7.0));
        // Extra coverage for Unicode aliases and edge cases
        assert_eq!(eval_math_expr("20 × 3 ÷ 2"), Some(30.0));
        assert_eq!(eval_math_expr(""), None);
    }

    #[test]
    fn spotlight_filters_apps_and_switches_library_mode() {
        let cfg = AppConfig::default();
        let mut spot = SpotlightOverlay::new(&cfg);
        assert!(!spot.open);

        spot.open_with_library();
        assert!(spot.open);
        assert!(spot.show_library);
        assert!(spot.query.is_empty());
        assert_eq!(spot.anim.target, 1.0);

        spot.open_search();
        assert!(spot.open);
        assert!(!spot.show_library);

        for ch in "term".chars() {
            spot.type_char(ch);
        }
        let filtered = spot.filtered_apps();
        assert!(
            filtered.iter().any(|a| a.id == "terminal"),
            "expected 'terminal' in filtered results"
        );
        assert!(
            filtered.iter().all(|a| {
                a.label.to_lowercase().contains("term") || a.id.to_lowercase().contains("term")
            })
        );

        spot.backspace();
        assert_eq!(spot.query, "ter");

        spot.close();
        assert!(!spot.open);
        assert_eq!(spot.anim.target, 0.0);
    }

    #[test]
    fn spotlight_selection_clamps_within_filtered_bounds() {
        let cfg = AppConfig::default();
        let mut spot = SpotlightOverlay::new(&cfg);
        spot.open_search();
        assert_eq!(spot.selected_idx, 0);

        // Prev at 0 stays at 0.
        spot.select_prev();
        assert_eq!(spot.selected_idx, 0);

        // Next clamps at len - 1.
        let count = spot.filtered_apps().len();
        assert!(count > 1);
        for _ in 0..(count + 5) {
            spot.select_next();
        }
        assert_eq!(spot.selected_idx, count - 1);

        spot.select_prev();
        assert_eq!(spot.selected_idx, count - 2);

        // Empty filter result resets & clamps cleanly to 0.
        for ch in "zzzz_nonexistent_app_xyz".chars() {
            spot.type_char(ch);
        }
        assert!(spot.filtered_apps().is_empty());
        spot.select_next();
        assert_eq!(spot.selected_idx, 0);
        spot.select_prev();
        assert_eq!(spot.selected_idx, 0);
    }

    #[test]
    fn spotlight_ctrl_a_select_all_and_replace() {
        let cfg = AppConfig::default();
        let mut spot = SpotlightOverlay::new(&cfg);
        spot.open_search();
        for ch in "12 + 34".chars() {
            spot.type_char(ch);
        }
        assert!(!spot.all_selected);
        spot.select_all();
        assert!(spot.all_selected);
        assert_eq!(spot.copy_value(), Some("46".to_string()));

        // Typing replaces entire selected query.
        spot.type_char('9');
        assert!(!spot.all_selected);
        assert_eq!(spot.query, "9");

        // Select all + Delete clears query cleanly.
        spot.select_all();
        assert!(spot.all_selected);
        spot.delete();
        assert!(!spot.all_selected);
        assert!(spot.query.is_empty());
    }

    #[test]
    fn spotlight_hit_tests_search_math_rows_and_scrolls_viewport() {
        let cfg = AppConfig::default();
        let mut spot = SpotlightOverlay::new(&cfg);
        spot.open_search();
        let (mx, my, mw, _) = spot.modal_rect(1920, 1080);

        // Clicking search bar keeps Spotlight open without launching row 0.
        assert_eq!(
            spot.hit_test_click(mx + mw * 0.5, my + 42.0, 1920, 1080),
            SpotlightAction::KeepOpen
        );

        // Clicking row 3 launches row 3's actual target (not row 0).
        let expected_row3 = spot.filtered_apps()[3].target.clone();
        assert_eq!(
            spot.hit_test_click(mx + 120.0, my + 84.0 + 3.0 * 48.0 + 24.0, 1920, 1080),
            SpotlightAction::Launch(expected_row3)
        );

        // Typing math expression -> clicking math card returns CopyMath.
        for ch in "25 * 4".chars() {
            spot.type_char(ch);
        }
        assert_eq!(
            spot.hit_test_click(mx + 120.0, my + 84.0 + 30.0, 1920, 1080),
            SpotlightAction::CopyMath("100".to_string())
        );

        // Scrolling down shifts visible rows cleanly.
        spot.open_search();
        for _ in 0..8 {
            spot.select_next();
        }
        assert!(spot.scroll_offset > 0);
        assert!(spot.selected_idx >= spot.scroll_offset);
        assert!(spot.selected_idx < spot.scroll_offset + spot.max_visible_rows(1920, 1080));

        // Library mode clicks the exact 4x3 cell.
        spot.open_with_library();
        let expected_cell5 = spot.indexed_apps[5].target.clone();
        let (lmx, lmy, lmw, _) = spot.modal_rect(1920, 1080);
        let cell_w = (lmw - 56.0) / 4.0;
        let cx = lmx + 28.0 + cell_w * 1.5; // col 1
        let cy = lmy + 84.0 + 112.0 + 50.0; // row 1 -> idx 5
        assert_eq!(
            spot.hit_test_click(cx, cy, 1920, 1080),
            SpotlightAction::Launch(expected_cell5)
        );
    }

    #[test]
    fn spotlight_icon_mapper_uses_full_53_svg_catalog() {
        assert_eq!(guess_svg_for_name("adobe photoshop 2027"), "photoshop.svg");
        assert_eq!(guess_svg_for_name("valorant"), "valorant.svg");
        assert_eq!(guess_svg_for_name("blender"), "blender.svg");
        assert_eq!(guess_svg_for_name("vlc media player"), "vlc_media.svg");
        assert_eq!(guess_svg_for_name("7-zip file manager"), "archive_7zip.svg");
        assert_eq!(guess_svg_for_name("git bash"), "git.svg");
        assert_eq!(guess_svg_for_name("python 3.12"), "python.svg");
        assert_eq!(guess_svg_for_name("google chrome"), "chrome.svg");
        assert_eq!(guess_svg_for_name("mozilla firefox"), "firefox.svg");
        assert_eq!(guess_svg_for_name("snipping tool"), "snipping_tool.svg");
        assert_eq!(guess_svg_for_name("microsoft store"), "microsoft_store.svg");
    }
}
