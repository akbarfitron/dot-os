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
}

impl SpotlightOverlay {
    pub fn new(cfg: &AppConfig) -> Self {
        let mut indexed_apps = cfg.pinned_apps.clone();
        let mut seen: HashSet<String> = indexed_apps
            .iter()
            .map(|a| a.label.to_lowercase())
            .collect();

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
        }
    }

    pub fn open_search(&mut self) {
        self.open = true;
        self.show_library = false;
        self.query.clear();
        self.all_selected = false;
        self.selected_idx = 0;
        self.anim.set_target(1.0);
    }

    pub fn open_with_library(&mut self) {
        self.open = true;
        self.show_library = true;
        self.query.clear();
        self.all_selected = false;
        self.selected_idx = 0;
        self.anim.set_target(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.all_selected = false;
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
    }

    pub fn delete(&mut self) {
        if self.all_selected {
            self.query.clear();
            self.all_selected = false;
            self.selected_idx = 0;
        }
    }

    pub fn select_prev(&mut self) {
        self.selected_idx = self.selected_idx.saturating_sub(1);
    }

    pub fn select_next(&mut self) {
        let len = self.filtered_apps().len();
        if len == 0 {
            self.selected_idx = 0;
        } else {
            self.selected_idx = (self.selected_idx + 1).min(len - 1);
        }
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
        let row_sel_bg = rgba_f(255, 255, 255, 0.10 * a);
        let badge_bg = rgba_f(20, 20, 24, 0.96 * a);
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
            let Ok(badge_brush) = dc.CreateSolidColorBrush(&badge_bg, None) else {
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
                draw_text(
                    dc,
                    "KALKULATOR INSTAN",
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

                    let ell = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 30.0,
                        radiusY: 30.0,
                    };
                    dc.FillEllipse(&ell, &badge_brush);
                    dc.DrawEllipse(&ell, &pill_rim_brush, 1.0, None);

                    let stem = icon_stem(&app.icon_svg);
                    let icon_sz = 30.0;
                    let _ = svgs.draw_icon(
                        dc,
                        stem,
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        icon_sz,
                        "#FFFFFF",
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
                // Filtered app match list with circular Nothing SVG icons
                let matches = self.filtered_apps();
                let row_h = 48.0;
                let max_rows = (((my + modal_h - 16.0) - content_y) / row_h)
                    .floor()
                    .max(0.0) as usize;

                for (idx, app) in matches.into_iter().take(max_rows).enumerate() {
                    let ry = content_y + idx as f32 * row_h;
                    if idx == self.selected_idx {
                        let sel_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: mx + 20.0,
                                top: ry + 2.0,
                                right: mx + modal_w - 20.0,
                                bottom: ry + row_h - 2.0,
                            },
                            radiusX: 14.0,
                            radiusY: 14.0,
                        };
                        dc.FillRoundedRectangle(&sel_rr, &sel_brush);
                    }

                    let cx = mx + 46.0;
                    let cy = ry + row_h * 0.5;
                    let ell = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillEllipse(&ell, &badge_brush);
                    dc.DrawEllipse(&ell, &pill_rim_brush, 1.0, None);

                    let stem = icon_stem(&app.icon_svg);
                    let icon_sz = 18.0;
                    let _ = svgs.draw_icon(
                        dc,
                        stem,
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        icon_sz,
                        "#FFFFFF",
                    );

                    draw_text(
                        dc,
                        &app.label,
                        &title_fmt,
                        &white_brush,
                        mx + 74.0,
                        ry + 4.0,
                        mx + modal_w - 160.0,
                        ry + row_h - 4.0,
                    );
                    draw_text(
                        dc,
                        &app.target,
                        &sub_fmt,
                        &muted_brush,
                        mx + modal_w - 156.0,
                        ry + 4.0,
                        mx + modal_w - 30.0,
                        ry + row_h - 4.0,
                    );
                }
            }
        }
    }
}

fn icon_stem(icon_svg: &str) -> &str {
    icon_svg.strip_suffix(".svg").unwrap_or(icon_svg)
}

fn guess_svg_for_name(lower_name: &str) -> &'static str {
    if lower_name.contains("edge") || lower_name.contains("chrome") || lower_name.contains("firefox")
    {
        "browser.svg"
    } else if lower_name.contains("calc") {
        "calculator.svg"
    } else if lower_name.contains("calendar") {
        "calendar.svg"
    } else if lower_name.contains("clock") {
        "clock.svg"
    } else if lower_name.contains("discord") {
        "discord.svg"
    } else if lower_name.contains("figma") {
        "figma.svg"
    } else if lower_name.contains("photo") || lower_name.contains("gallery") {
        "gallery.svg"
    } else if lower_name.contains("music") || lower_name.contains("spotify") {
        "music.svg"
    } else if lower_name.contains("note") {
        "notes.svg"
    } else if lower_name.contains("setting") {
        "settings.svg"
    } else if lower_name.contains("steam") {
        "steam.svg"
    } else if lower_name.contains("terminal")
        || lower_name.contains("powershell")
        || lower_name.contains("cmd")
    {
        "terminal.svg"
    } else if lower_name.contains("weather") {
        "weather.svg"
    } else if lower_name.contains("whatsapp") {
        "whatsapp.svg"
    } else {
        "files.svg"
    }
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
}
