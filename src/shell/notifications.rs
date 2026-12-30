//! Calm notification engine and Discord-style Gaming WhatsApp top-left overlay.

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
};

use crate::config::{tr, Language, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_MONO, FONT_SANS};
use crate::motion::Spring1D;

static NEXT_TOAST_ID: AtomicU64 = AtomicU64::new(1);

const MAX_VISIBLE_TOASTS: usize = 3;
const MAX_REPLY_CHARS: usize = 240;

const OVERLAY_W: f32 = 420.0;
const OVERLAY_COMPACT_H: f32 = 72.0;
const OVERLAY_EXPANDED_H: f32 = 126.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub app_name: String,
    pub sender: String,
    pub message: String,
    pub icon_svg: String,
    pub ttl_secs: f32,
    pub elapsed_secs: f32,
}

impl Toast {
    pub fn whatsapp(sender: &str, message: &str) -> Self {
        Self {
            id: NEXT_TOAST_ID.fetch_add(1, Ordering::Relaxed),
            app_name: "WhatsApp".to_string(),
            sender: sender.to_string(),
            message: message.to_string(),
            icon_svg: "whatsapp.svg".to_string(),
            ttl_secs: 4.5,
            elapsed_secs: 0.0,
        }
    }

    pub fn system(title: &str, message: &str) -> Self {
        Self {
            id: NEXT_TOAST_ID.fetch_add(1, Ordering::Relaxed),
            app_name: "System".to_string(),
            sender: title.to_string(),
            message: message.to_string(),
            icon_svg: "settings.svg".to_string(),
            ttl_secs: 4.0,
            elapsed_secs: 0.0,
        }
    }

    pub fn incoming(app_name: &str, sender: &str, message: &str, icon_svg: &str) -> Self {
        Self {
            id: NEXT_TOAST_ID.fetch_add(1, Ordering::Relaxed),
            app_name: app_name.to_string(),
            sender: sender.to_string(),
            message: message.to_string(),
            icon_svg: icon_svg.to_string(),
            ttl_secs: 5.0,
            elapsed_secs: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyDispatch {
    pub app_name: String,
    pub sender: String,
    pub reply_text: String,
    pub restore_hwnd: isize,
}

#[derive(Debug, Clone)]
pub struct NotificationEngine {
    whitelist: Vec<String>,
    pub active_toasts: Vec<Toast>,
    pub held_count: usize,
    pub reply_open: bool,
    pub reply_buffer: String,
    reply_restore_hwnd: isize,
    reply_target: Option<(String, String)>,
    pub drawer_open: bool,
    pub drawer_anim: Spring1D,
    pub toast_anim: Spring1D,
    pub reply_anim: Spring1D,
    pub hovered_drawer_clear: bool,
    pub hovered_drawer_close: bool,
    pub hovered_toast_dismiss: Option<usize>,
    pub lang: Language,
}

impl NotificationEngine {
    pub fn new(game_whitelist: Vec<String>) -> Self {
        Self {
            whitelist: game_whitelist,
            active_toasts: Vec::new(),
            held_count: 0,
            reply_open: false,
            reply_buffer: String::new(),
            reply_restore_hwnd: 0,
            reply_target: None,
            drawer_open: false,
            drawer_anim: Spring1D::new(0.0),
            toast_anim: Spring1D::new(0.0),
            reply_anim: Spring1D::new(0.0),
            hovered_drawer_clear: false,
            hovered_drawer_close: false,
            hovered_toast_dismiss: None,
            lang: Language::default(),
        }
    }

    pub fn is_allowed_in_game(&self, app_name: &str) -> bool {
        self.whitelist
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(app_name))
    }

    pub fn push_toast(&mut self, toast: Toast, in_fullscreen_game: bool) {
        if in_fullscreen_game && !self.is_allowed_in_game(&toast.app_name) {
            self.held_count += 1;
            return;
        }
        self.active_toasts.push(toast);
        while self.active_toasts.len() > MAX_VISIBLE_TOASTS {
            self.active_toasts.remove(0);
        }
        self.toast_anim.set_target(1.0);
    }

    /// Returns `true` whenever the inline reply box is closed.
    /// `drawer_open` is hit-tested via `drawer_rect()` so it never traps fullscreen clicks.
    pub fn is_click_through(&self) -> bool {
        !self.reply_open
    }

    pub fn toggle_drawer(&mut self) {
        self.drawer_open = !self.drawer_open;
        if !self.drawer_open {
            self.hovered_drawer_clear = false;
            self.hovered_drawer_close = false;
            self.hovered_toast_dismiss = None;
        }
        self.drawer_anim.set_target(if self.drawer_open { 1.0 } else { 0.0 });
    }

    pub fn close_drawer(&mut self) {
        self.drawer_open = false;
        self.hovered_drawer_clear = false;
        self.hovered_drawer_close = false;
        self.hovered_toast_dismiss = None;
        self.drawer_anim.set_target(0.0);
    }

    pub fn is_animating(&self) -> bool {
        !self.drawer_anim.is_settled()
            || !self.toast_anim.is_settled()
            || !self.reply_anim.is_settled()
    }

    /// Compact top-right notification summary card rect `(x, y, w, h)`.
    pub fn drawer_rect(&self, screen_w: u32) -> (f32, f32, f32, f32) {
        let w = 340.0_f32.min((screen_w as f32 - 32.0).max(240.0));
        let x = (screen_w as f32 - w - 16.0).max(16.0);
        let y = 52.0;
        let rows = self.active_toasts.len().max(1) as f32;
        let footer = if self.held_count > 0 { 26.0 } else { 0.0 };
        let h = 46.0 + rows * 52.0 + footer + 10.0;
        (x, y, w, h)
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, screen_w: u32) -> bool {
        let mut next_clear = false;
        let mut next_close = false;
        let mut next_dismiss = None;

        if self.drawer_open {
            let (dx, dy, dw, dh) = self.drawer_rect(screen_w);
            if x >= dx && x <= dx + dw && y >= dy && y <= dy + dh {
                if y >= dy + 10.0 && y <= dy + 36.0 {
                    if x >= dx + dw - 36.0 && x <= dx + dw - 10.0 {
                        next_close = true;
                    } else if x >= dx + dw - 102.0 && x <= dx + dw - 42.0 {
                        next_clear = true;
                    }
                } else if !self.active_toasts.is_empty() && y >= dy + 44.0 {
                    let row = ((y - (dy + 44.0)) / 52.0) as usize;
                    if row < self.active_toasts.len()
                        && x >= dx + dw - 40.0
                        && x <= dx + dw - 14.0
                    {
                        next_dismiss = Some(row);
                    }
                }
            }
        }

        if next_clear != self.hovered_drawer_clear
            || next_close != self.hovered_drawer_close
            || next_dismiss != self.hovered_toast_dismiss
        {
            self.hovered_drawer_clear = next_clear;
            self.hovered_drawer_close = next_close;
            self.hovered_toast_dismiss = next_dismiss;
            true
        } else {
            false
        }
    }

    /// Handles clicks inside `drawer_rect` (`[HAPUS]`, `[×]` close, and per-toast `[×]` dismiss).
    /// Returns `true` if the click fell inside the drawer.
    pub fn hit_test_drawer_click(&mut self, x: f32, y: f32, screen_w: u32) -> bool {
        if !self.drawer_open {
            return false;
        }
        let (dx, dy, dw, dh) = self.drawer_rect(screen_w);
        if x < dx || x > dx + dw || y < dy || y > dy + dh {
            return false;
        }
        if y >= dy + 10.0 && y <= dy + 36.0 {
            if x >= dx + dw - 36.0 && x <= dx + dw - 10.0 {
                self.close_drawer();
                return true;
            }
            if x >= dx + dw - 102.0 && x <= dx + dw - 42.0 {
                self.active_toasts.clear();
                self.held_count = 0;
                self.toast_anim.set_target(0.0);
                return true;
            }
        }
        if !self.active_toasts.is_empty() && y >= dy + 44.0 {
            let row = ((y - (dy + 44.0)) / 52.0) as usize;
            if row < self.active_toasts.len() && x >= dx + dw - 40.0 && x <= dx + dw - 14.0 {
                let real_idx = self.active_toasts.len() - 1 - row;
                self.active_toasts.remove(real_idx);
                if self.active_toasts.is_empty() {
                    self.toast_anim.set_target(0.0);
                }
                return true;
            }
        }
        true
    }

    /// Opens inline reply for the latest active toast, capturing `prev_game_hwnd` to restore later.
    pub fn open_gaming_reply(&mut self, prev_game_hwnd: isize) -> bool {
        let Some(latest) = self.active_toasts.last() else {
            return false;
        };
        self.reply_target = Some((latest.app_name.clone(), latest.sender.clone()));
        self.reply_restore_hwnd = prev_game_hwnd;
        self.reply_buffer.clear();
        self.reply_open = true;
        self.reply_anim.set_target(1.0);
        self.toast_anim.set_target(1.0);
        true
    }

    pub fn type_char(&mut self, ch: char) {
        if !self.reply_open || ch.is_control() {
            return;
        }
        if self.reply_buffer.chars().count() < MAX_REPLY_CHARS {
            self.reply_buffer.push(ch);
        }
    }

    pub fn backspace(&mut self) {
        if self.reply_open {
            self.reply_buffer.pop();
        }
    }

    pub fn submit_gaming_reply(&mut self) -> Option<ReplyDispatch> {
        if !self.reply_open {
            return None;
        }
        self.reply_open = false;
        self.reply_anim.set_target(0.0);
        let reply_text = std::mem::take(&mut self.reply_buffer);
        let restore_hwnd = self.reply_restore_hwnd;
        self.reply_restore_hwnd = 0;
        let (app_name, sender) = self.reply_target.take()?;
        // Dismiss the replied toast cleanly so it doesn't linger.
        let _ = self.active_toasts.pop();
        if self.active_toasts.is_empty() {
            self.toast_anim.set_target(0.0);
        }
        Some(ReplyDispatch {
            app_name,
            sender,
            reply_text,
            restore_hwnd,
        })
    }

    pub fn cancel_gaming_reply(&mut self) -> isize {
        self.reply_open = false;
        self.reply_anim.set_target(0.0);
        self.reply_buffer.clear();
        self.reply_target = None;
        let restore_hwnd = self.reply_restore_hwnd;
        self.reply_restore_hwnd = 0;
        restore_hwnd
    }

    /// Ages active toasts and advances smooth fade/slide/height springs.
    pub fn step(&mut self, dt: f32) {
        self.drawer_anim
            .set_target(if self.drawer_open { 1.0 } else { 0.0 });
        self.drawer_anim.step(dt, 300.0, 28.0);

        self.reply_anim
            .set_target(if self.reply_open { 1.0 } else { 0.0 });
        self.reply_anim.step(dt, 320.0, 28.0);

        if !self.reply_open && dt.is_finite() && dt > 0.0 {
            for toast in &mut self.active_toasts {
                toast.elapsed_secs += dt;
            }
            self.active_toasts
                .retain(|toast| toast.elapsed_secs < toast.ttl_secs);
        }

        let toast_visible = self
            .active_toasts
            .last()
            .map(|t| self.reply_open || (t.ttl_secs - t.elapsed_secs) > 0.35)
            .unwrap_or(false);
        self.toast_anim.set_target(if toast_visible { 1.0 } else { 0.0 });
        self.toast_anim.step(dt, 280.0, 26.0);
    }

    /// Returns the Top-Center locked toast rectangle `(x, y, w, h)` for any screen width.
    pub fn toast_rect(&self, screen_w: u32, fullscreen_game: bool) -> (f32, f32, f32, f32) {
        let w = OVERLAY_W.min((screen_w as f32 - 32.0).max(280.0));
        let x = ((screen_w as f32) - w) * 0.5;
        let y = if fullscreen_game { 18.0 } else { 54.0 };
        let reply_p = self.reply_anim.value.clamp(0.0, 1.0);
        let h = OVERLAY_COMPACT_H + (OVERLAY_EXPANDED_H - OVERLAY_COMPACT_H) * reply_p;
        (x, y, w, h)
    }

    /// Renders the Top-Center locked DOTS.OS dark-glass toast overlay for the latest notification.
    pub fn render_gaming_top_left(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        screen_w: u32,
        fullscreen_game: bool,
    ) {
        let Some(toast) = self.active_toasts.last() else {
            return;
        };

        let alpha = self.toast_anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let reply_p = self.reply_anim.value.clamp(0.0, 1.0);
        let is_whatsapp = toast.app_name.eq_ignore_ascii_case("whatsapp");
        let is_antigravity = toast.app_name.eq_ignore_ascii_case("antigravity");
        let (ox, oy_base, ow, h) = self.toast_rect(screen_w, fullscreen_game);
        let radius = 22.0 + 2.0 * reply_p;
        let slide_y = -(1.0 - alpha) * 14.0;
        let oy = oy_base + slide_y;

        let glass_bg = rgba_f(11, 11, 15, 0.92 * alpha);
        let green_color = hex_color(COLOR_WHATSAPP_GREEN, alpha);
        let red_color = hex_color(COLOR_NOTHING_RED, alpha);
        let rim_color = if is_whatsapp {
            hex_color(COLOR_WHATSAPP_GREEN, 0.62 * alpha)
        } else if is_antigravity {
            hex_color(COLOR_NOTHING_RED, 0.72 * alpha)
        } else {
            rgba_f(255, 255, 255, 0.24 * alpha)
        };
        let badge_bg = hex_color(0x16161B, alpha);
        let input_bg = hex_color(0x1A1A1E, alpha);
        let white_color = hex_color(0xFFFFFF, alpha);
        let muted_color = hex_color(0xFFFFFF, 0.72 * alpha);
        let black_color = hex_color(0x000000, alpha);

        unsafe {
            let Ok(glass_brush) = dc.CreateSolidColorBrush(&glass_bg, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&rim_color, None) else {
                return;
            };
            let Ok(green_brush) = dc.CreateSolidColorBrush(&green_color, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red_color, None) else {
                return;
            };
            let Ok(badge_brush) = dc.CreateSolidColorBrush(&badge_bg, None) else {
                return;
            };
            let Ok(input_brush) = dc.CreateSolidColorBrush(&input_bg, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_color, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted_color, None) else {
                return;
            };
            let Ok(black_brush) = dc.CreateSolidColorBrush(&black_color, None) else {
                return;
            };

            let Ok(sender_fmt) = fonts.format(FONT_SANS, 13.0, true, false) else {
                return;
            };
            let _ = sender_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(msg_fmt) = fonts.format(FONT_SANS, 12.0, false, false) else {
                return;
            };
            let _ = msg_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let Ok(hint_fmt) = fonts.format(FONT_MONO, 9.5, true, true) else {
                return;
            };

            // Outer dark transparent glass pill (Top-Center locked)
            let outer_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: ox,
                    top: oy,
                    right: ox + ow,
                    bottom: oy + h,
                },
                radiusX: radius,
                radiusY: radius,
            };
            dc.FillRoundedRectangle(&outer_rr, &glass_brush);
            dc.DrawRoundedRectangle(&outer_rr, &rim_brush, 1.15, None);

            // Left circular avatar badge with app-accent ring + SVG icon
            let cx = ox + 36.0;
            let cy = oy + 36.0;
            let r = 20.0;
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            dc.FillEllipse(&ell, &badge_brush);
            let ring_brush = if is_whatsapp {
                &green_brush
            } else if is_antigravity {
                &red_brush
            } else {
                &rim_brush
            };
            dc.DrawEllipse(&ell, ring_brush, 2.0, None);

            let icon_stem = toast
                .icon_svg
                .strip_suffix(".svg")
                .unwrap_or(&toast.icon_svg);
            let icon_size = 22.0;
            let icon_tint = if is_whatsapp { "#25D366" } else { "#FFFFFF" };
            let _ = svgs.draw_icon_alpha(
                dc,
                icon_stem,
                cx - icon_size * 0.5,
                cy - icon_size * 0.5,
                icon_size,
                icon_tint,
                alpha,
            );

            // Sender & message body
            draw_text(
                dc,
                &toast.sender,
                &sender_fmt,
                &white_brush,
                ox + 68.0,
                oy + 14.0,
                ox + ow - 96.0,
                oy + 36.0,
            );
            draw_text(
                dc,
                &toast.message,
                &msg_fmt,
                &muted_brush,
                ox + 68.0,
                oy + 36.0,
                ox + ow - 18.0,
                oy + 58.0,
            );

            // Top-right badge: [Alt+R] for WhatsApp, or uppercase app tag for other notifications
            let tag_w = if is_whatsapp { 66.0 } else { 84.0 };
            let hint_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: ox + ow - tag_w - 14.0,
                    top: oy + 14.0,
                    right: ox + ow - 14.0,
                    bottom: oy + 34.0,
                },
                radiusX: 10.0,
                radiusY: 10.0,
            };
            dc.FillRoundedRectangle(&hint_rr, &input_brush);
            let tag_label = if is_whatsapp {
                "[Alt+R]".to_string()
            } else {
                toast.app_name.chars().take(11).collect::<String>().to_uppercase()
            };
            let tag_brush = if is_whatsapp {
                &green_brush
            } else if is_antigravity {
                &red_brush
            } else {
                &muted_brush
            };
            draw_text(
                dc,
                &tag_label,
                &hint_fmt,
                tag_brush,
                hint_rr.rect.left,
                hint_rr.rect.top,
                hint_rr.rect.right,
                hint_rr.rect.bottom,
            );

            // Expanded inline reply box + [ENTER ↵] badge (smooth height & fade-in)
            if reply_p > 0.35 {
                let box_left = ox + 14.0;
                let box_top = oy + 74.0;
                let box_right = ox + ow - 14.0;
                let box_bottom = (box_top + 38.0).min(oy + h - 8.0);
                if box_bottom > box_top + 12.0 {
                    let input_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: box_left,
                            top: box_top,
                            right: box_right,
                            bottom: box_bottom,
                        },
                        radiusX: 14.0,
                        radiusY: 14.0,
                    };
                    dc.FillRoundedRectangle(&input_rr, &input_brush);
                    dc.DrawRoundedRectangle(&input_rr, &rim_brush, 1.0, None);

                    let (reply_text, reply_brush) = if self.reply_buffer.is_empty() {
                        (
                            tr(self.lang, "Ketik balasan cepat...", "Type quick reply..."),
                            &muted_brush,
                        )
                    } else {
                        (self.reply_buffer.as_str(), &white_brush)
                    };
                    draw_text(
                        dc,
                        reply_text,
                        &msg_fmt,
                        reply_brush,
                        box_left + 12.0,
                        box_top,
                        box_right - 92.0,
                        box_bottom,
                    );

                    let send_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: box_right - 86.0,
                            top: box_top + 6.0,
                            right: box_right - 6.0,
                            bottom: box_bottom - 6.0,
                        },
                        radiusX: 10.0,
                        radiusY: 10.0,
                    };
                    dc.FillRoundedRectangle(&send_rr, &green_brush);
                    draw_text(
                        dc,
                        "[ENTER \u{21B5}]",
                        &hint_fmt,
                        &black_brush,
                        send_rr.rect.left,
                        send_rr.rect.top,
                        send_rr.rect.right,
                        send_rr.rect.bottom,
                    );
                }
            }
        }
    }

    /// Renders a compact top-right dark-glass notification summary card with spring slide/fade.
    pub fn render_drawer(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        screen_w: u32,
    ) {
        let alpha = self.drawer_anim.value.clamp(0.0, 1.0);
        if !self.drawer_open && alpha <= 0.02 {
            return;
        }
        let a = if self.drawer_open { alpha.max(0.05) } else { alpha };

        let (x, y_raw, w, h) = self.drawer_rect(screen_w);
        let y = y_raw - (1.0 - a) * 14.0;
        let glass_bg = rgba_f(11, 11, 15, 0.92 * a);
        let rim_color = rgba_f(255, 255, 255, 0.18 * a);
        let row_bg = rgba_f(22, 22, 27, 0.94 * a);
        let btn_bg = rgba_f(32, 32, 40, 0.94 * a);
        let white_color = hex_color(0xFFFFFF, a);
        let muted_color = hex_color(0xFFFFFF, 0.62 * a);
        let green_color = hex_color(COLOR_WHATSAPP_GREEN, a);
        let red_color = hex_color(COLOR_NOTHING_RED, a);

        unsafe {
            let Ok(glass_brush) = dc.CreateSolidColorBrush(&glass_bg, None) else {
                return;
            };
            let Ok(rim_brush) = dc.CreateSolidColorBrush(&rim_color, None) else {
                return;
            };
            let Ok(row_brush) = dc.CreateSolidColorBrush(&row_bg, None) else {
                return;
            };
            let Ok(btn_brush) = dc.CreateSolidColorBrush(&btn_bg, None) else {
                return;
            };
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_color, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted_color, None) else {
                return;
            };
            let Ok(green_brush) = dc.CreateSolidColorBrush(&green_color, None) else {
                return;
            };
            let Ok(red_brush) = dc.CreateSolidColorBrush(&red_color, None) else {
                return;
            };

            let Ok(header_fmt) = fonts.format(FONT_MONO, 10.5, true, false) else {
                return;
            };
            let _ = header_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(btn_fmt) = fonts.format(FONT_MONO, 9.5, true, true) else {
                return;
            };
            let Ok(sender_fmt) = fonts.format(FONT_SANS, 12.5, true, false) else {
                return;
            };
            let _ = sender_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let Ok(msg_fmt) = fonts.format(FONT_SANS, 11.5, false, false) else {
                return;
            };
            let _ = msg_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let card_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: 20.0,
                radiusY: 20.0,
            };
            dc.FillRoundedRectangle(&card_rr, &glass_brush);
            dc.DrawRoundedRectangle(&card_rr, &rim_brush, 1.0, None);

            draw_text(
                dc,
                "NOTIFICATIONS",
                &header_fmt,
                &muted_brush,
                x + 16.0,
                y + 12.0,
                x + w - 110.0,
                y + 34.0,
            );

            // [HAPUS] clear-all pill
            let clear_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + w - 102.0,
                    top: y + 12.0,
                    right: x + w - 42.0,
                    bottom: y + 34.0,
                },
                radiusX: 11.0,
                radiusY: 11.0,
            };
            dc.FillRoundedRectangle(
                &clear_rr,
                if self.hovered_drawer_clear { &red_brush } else { &btn_brush },
            );
            draw_text(
                dc,
                tr(self.lang, "HAPUS", "CLEAR"),
                &btn_fmt,
                if self.hovered_drawer_clear { &white_brush } else { &muted_brush },
                clear_rr.rect.left,
                clear_rr.rect.top,
                clear_rr.rect.right,
                clear_rr.rect.bottom,
            );

            // [×] close circle
            let close_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + w - 34.0,
                    top: y + 12.0,
                    right: x + w - 12.0,
                    bottom: y + 34.0,
                },
                radiusX: 11.0,
                radiusY: 11.0,
            };
            dc.FillRoundedRectangle(
                &close_rr,
                if self.hovered_drawer_close { &red_brush } else { &btn_brush },
            );
            draw_text(
                dc,
                "×",
                &btn_fmt,
                if self.hovered_drawer_close { &white_brush } else { &muted_brush },
                close_rr.rect.left,
                close_rr.rect.top,
                close_rr.rect.right,
                close_rr.rect.bottom,
            );

            let mut row_y = y + 44.0;
            if self.active_toasts.is_empty() {
                draw_text(
                    dc,
                    tr(
                        self.lang,
                        "Semua tenang — tidak ada notifikasi aktif",
                        "All clear — no active notifications",
                    ),
                    &msg_fmt,
                    &muted_brush,
                    x + 16.0,
                    row_y,
                    x + w - 16.0,
                    row_y + 44.0,
                );
                row_y += 52.0;
            } else {
                for (row_idx, toast) in self.active_toasts.iter().rev().enumerate() {
                    let item_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x + 12.0,
                            top: row_y,
                            right: x + w - 12.0,
                            bottom: row_y + 46.0,
                        },
                        radiusX: 14.0,
                        radiusY: 14.0,
                    };
                    dc.FillRoundedRectangle(&item_rr, &row_brush);

                    let is_whatsapp = toast.app_name.eq_ignore_ascii_case("whatsapp");
                    let stem = toast
                        .icon_svg
                        .strip_suffix(".svg")
                        .unwrap_or(&toast.icon_svg);
                    let tint = if is_whatsapp { "#25D366" } else { "#FFFFFF" };
                    let _ = svgs.draw_icon_alpha(dc, stem, x + 24.0, row_y + 13.0, 20.0, tint, a);

                    draw_text(
                        dc,
                        &toast.sender,
                        &sender_fmt,
                        if is_whatsapp { &green_brush } else { &white_brush },
                        x + 54.0,
                        row_y + 4.0,
                        x + w - 42.0,
                        row_y + 23.0,
                    );
                    draw_text(
                        dc,
                        &toast.message,
                        &msg_fmt,
                        &muted_brush,
                        x + 54.0,
                        row_y + 22.0,
                        x + w - 42.0,
                        row_y + 42.0,
                    );

                    let dis_hovered = self.hovered_toast_dismiss == Some(row_idx);
                    let dis_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x + w - 38.0,
                            top: row_y + 13.0,
                            right: x + w - 18.0,
                            bottom: row_y + 33.0,
                        },
                        radiusX: 10.0,
                        radiusY: 10.0,
                    };
                    dc.FillRoundedRectangle(&dis_rr, if dis_hovered { &red_brush } else { &btn_brush });
                    draw_text(
                        dc,
                        "×",
                        &btn_fmt,
                        if dis_hovered { &white_brush } else { &muted_brush },
                        dis_rr.rect.left,
                        dis_rr.rect.top,
                        dis_rr.rect.right,
                        dis_rr.rect.bottom,
                    );

                    row_y += 52.0;
                }
            }

            if self.held_count > 0 {
                let held_text = format!("+{} ditahan saat game fullscreen", self.held_count);
                draw_text(
                    dc,
                    &held_text,
                    &header_fmt,
                    &muted_brush,
                    x + 16.0,
                    row_y,
                    x + w - 16.0,
                    row_y + 22.0,
                );
            }
        }
    }
}

unsafe fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    fmt: &IDWriteTextFormat,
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
        fmt,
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
    fn gaming_overlay_whitelists_whatsapp_and_stays_click_through_until_alt_r() {
        let mut engine = NotificationEngine::new(vec!["WhatsApp".into(), "Discord".into()]);
        assert!(engine.is_allowed_in_game("whatsapp"));
        assert!(engine.is_allowed_in_game("DISCORD"));
        assert!(!engine.is_allowed_in_game("System"));

        // Non-whitelisted system toast is silently held during fullscreen game.
        engine.push_toast(Toast::system("Update", "Restart pending"), true);
        assert_eq!(engine.active_toasts.len(), 0);
        assert_eq!(engine.held_count, 1);
        assert!(engine.is_click_through());

        // Whitelisted WhatsApp toast appears top-left while staying 100% click-through.
        engine.push_toast(Toast::whatsapp("Akbar", "Push mid now!"), true);
        assert_eq!(engine.active_toasts.len(), 1);
        assert_eq!(engine.active_toasts[0].icon_svg, "whatsapp.svg");
        assert!(engine.is_click_through());

        // Pressing Alt+R opens inline reply and disables click-through.
        let game_hwnd: isize = 0x1234_5678;
        assert!(engine.open_gaming_reply(game_hwnd));
        assert!(engine.reply_open);
        assert!(!engine.is_click_through());

        // Type reply + backspace + submit returns dispatch with restore_hwnd and restores click-through.
        for ch in "otw!".chars() {
            engine.type_char(ch);
        }
        engine.backspace();
        engine.type_char('?');
        assert_eq!(engine.reply_buffer, "otw?");

        let dispatch = engine
            .submit_gaming_reply()
            .expect("submit should produce ReplyDispatch");
        assert_eq!(
            dispatch,
            ReplyDispatch {
                app_name: "WhatsApp".to_string(),
                sender: "Akbar".to_string(),
                reply_text: "otw?".to_string(),
                restore_hwnd: game_hwnd,
            }
        );
        assert!(!engine.reply_open);
        assert!(engine.reply_buffer.is_empty());
        assert!(engine.is_click_through());
    }

    #[test]
    fn gaming_reply_pauses_toast_expiry_and_cancels_cleanly() {
        let mut engine = NotificationEngine::new(vec!["WhatsApp".into()]);
        assert!(!engine.open_gaming_reply(99));

        engine.push_toast(Toast::whatsapp("Nadia", "Ready?"), true);
        engine.step(2.0);
        assert_eq!(engine.active_toasts.len(), 1);
        assert!((engine.active_toasts[0].elapsed_secs - 2.0).abs() < 1e-5);

        // Opening reply pauses expiry even across long elapsed time.
        let prev_hwnd: isize = 4242;
        assert!(engine.open_gaming_reply(prev_hwnd));
        engine.type_char('y');
        engine.step(10.0);
        assert_eq!(engine.active_toasts.len(), 1);
        assert!((engine.active_toasts[0].elapsed_secs - 2.0).abs() < 1e-5);

        // Cancelling returns original game HWND, clears buffer, and resumes expiry.
        assert_eq!(engine.cancel_gaming_reply(), prev_hwnd);
        assert!(!engine.reply_open);
        assert!(engine.reply_buffer.is_empty());
        assert!(engine.is_click_through());

        // Remaining TTL is 2.5s; advancing 3.0s auto-expires the toast.
        engine.step(3.0);
        assert!(engine.active_toasts.is_empty());
    }

    #[test]
    fn drawer_does_not_trap_fullscreen_clicks_and_closes_cleanly() {
        let mut engine = NotificationEngine::new(vec!["WhatsApp".into()]);
        engine.drawer_open = true;
        // Drawer must never turn the full overlay non-click-through; hit-testing uses drawer_rect().
        assert!(engine.is_click_through());
        let (x, y, w, h) = engine.drawer_rect(1920);
        assert!(x > 1500.0 && y == 52.0 && w == 340.0 && h > 90.0);

        engine.close_drawer();
        assert!(!engine.drawer_open);
    }

    #[test]
    fn drawer_clears_dismisses_and_reply_removes_toast() {
        let mut engine = NotificationEngine::new(vec!["WhatsApp".into()]);
        engine.push_toast(Toast::whatsapp("Akbar", "One"), false);
        engine.push_toast(Toast::whatsapp("Nadia", "Two"), false);
        engine.toggle_drawer();
        assert!(engine.drawer_open);
        for _ in 0..30 {
            engine.step(1.0 / 60.0);
        }
        assert!(engine.drawer_anim.value > 0.7);
        let (dx, dy, dw, _) = engine.drawer_rect(1920);

        // Dismiss top row (Nadia) via per-toast × button
        assert!(engine.hit_test_drawer_click(dx + dw - 28.0, dy + 64.0, 1920));
        assert_eq!(engine.active_toasts.len(), 1);
        assert_eq!(engine.active_toasts[0].sender, "Akbar");

        // Reply & submit dismisses Akbar's toast
        assert!(engine.open_gaming_reply(1234));
        engine.type_char('k');
        let d = engine.submit_gaming_reply().unwrap();
        assert_eq!(d.reply_text, "k");
        assert!(engine.active_toasts.is_empty());

        // Clear all button clears held_count too
        engine.held_count = 3;
        assert!(engine.hit_test_drawer_click(dx + dw - 72.0, dy + 22.0, 1920));
        assert_eq!(engine.held_count, 0);
    }
}
