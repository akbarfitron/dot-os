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

use crate::config::COLOR_WHATSAPP_GREEN;
use crate::gpu::{hex_color, rgba_f, FontPalette, SvgIconCache, FONT_MONO, FONT_SANS};

static NEXT_TOAST_ID: AtomicU64 = AtomicU64::new(1);

const MAX_VISIBLE_TOASTS: usize = 3;
const MAX_REPLY_CHARS: usize = 240;

const OVERLAY_X: f32 = 20.0;
const OVERLAY_Y: f32 = 20.0;
const OVERLAY_W: f32 = 410.0;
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
    }

    /// Returns `true` whenever the inline reply box is closed.
    /// `drawer_open` is hit-tested via `drawer_rect()` so it never traps fullscreen clicks.
    pub fn is_click_through(&self) -> bool {
        !self.reply_open
    }

    pub fn close_drawer(&mut self) {
        self.drawer_open = false;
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

    /// Opens inline reply for the latest active toast, capturing `prev_game_hwnd` to restore later.
    pub fn open_gaming_reply(&mut self, prev_game_hwnd: isize) -> bool {
        let Some(latest) = self.active_toasts.last() else {
            return false;
        };
        self.reply_target = Some((latest.app_name.clone(), latest.sender.clone()));
        self.reply_restore_hwnd = prev_game_hwnd;
        self.reply_buffer.clear();
        self.reply_open = true;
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
        let reply_text = std::mem::take(&mut self.reply_buffer);
        let restore_hwnd = self.reply_restore_hwnd;
        self.reply_restore_hwnd = 0;
        let (app_name, sender) = self.reply_target.take()?;
        Some(ReplyDispatch {
            app_name,
            sender,
            reply_text,
            restore_hwnd,
        })
    }

    pub fn cancel_gaming_reply(&mut self) -> isize {
        self.reply_open = false;
        self.reply_buffer.clear();
        self.reply_target = None;
        let restore_hwnd = self.reply_restore_hwnd;
        self.reply_restore_hwnd = 0;
        restore_hwnd
    }

    /// Ages active toasts and auto-expires them (paused while `reply_open` is `true`).
    pub fn step(&mut self, dt: f32) {
        if self.reply_open || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for toast in &mut self.active_toasts {
            toast.elapsed_secs += dt;
        }
        self.active_toasts
            .retain(|toast| toast.elapsed_secs < toast.ttl_secs);
    }

    /// Renders the Discord-style top-left dark transparent glass overlay for the latest toast.
    pub fn render_gaming_top_left(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
    ) {
        let Some(toast) = self.active_toasts.last() else {
            return;
        };

        let is_whatsapp = toast.app_name.eq_ignore_ascii_case("whatsapp");
        let h = if self.reply_open {
            OVERLAY_EXPANDED_H
        } else {
            OVERLAY_COMPACT_H
        };
        let radius = if self.reply_open { 24.0 } else { 22.0 };

        let glass_bg = rgba_f(11, 11, 15, 0.88);
        let green_color = hex_color(COLOR_WHATSAPP_GREEN, 1.0);
        let rim_color = if is_whatsapp {
            hex_color(COLOR_WHATSAPP_GREEN, 0.55)
        } else {
            rgba_f(255, 255, 255, 0.16)
        };
        let badge_bg = hex_color(0x16161B, 1.0);
        let input_bg = hex_color(0x1A1A1E, 1.0);
        let white_color = hex_color(0xFFFFFF, 1.0);
        let muted_color = hex_color(0xFFFFFF, 0.70);
        let black_color = hex_color(0x000000, 1.0);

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

            let Ok(hint_fmt) = fonts.format(FONT_MONO, 10.0, true, true) else {
                return;
            };

            // Outer dark transparent glass pill
            let outer_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: OVERLAY_X,
                    top: OVERLAY_Y,
                    right: OVERLAY_X + OVERLAY_W,
                    bottom: OVERLAY_Y + h,
                },
                radiusX: radius,
                radiusY: radius,
            };
            dc.FillRoundedRectangle(&outer_rr, &glass_brush);
            dc.DrawRoundedRectangle(&outer_rr, &rim_brush, 1.0, None);

            // Left circular avatar badge with #25D366 WhatsApp ring + SVG icon
            let cx = OVERLAY_X + 36.0;
            let cy = OVERLAY_Y + 36.0;
            let r = 20.0;
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            dc.FillEllipse(&ell, &badge_brush);
            dc.DrawEllipse(&ell, &green_brush, 2.0, None);

            let icon_stem = toast
                .icon_svg
                .strip_suffix(".svg")
                .unwrap_or(&toast.icon_svg);
            let icon_size = 22.0;
            let icon_tint = if is_whatsapp { "#25D366" } else { "#FFFFFF" };
            let _ = svgs.draw_icon(
                dc,
                icon_stem,
                cx - icon_size * 0.5,
                cy - icon_size * 0.5,
                icon_size,
                icon_tint,
            );

            // Sender & message body
            draw_text(
                dc,
                &toast.sender,
                &sender_fmt,
                &white_brush,
                OVERLAY_X + 68.0,
                OVERLAY_Y + 14.0,
                OVERLAY_X + OVERLAY_W - 84.0,
                OVERLAY_Y + 36.0,
            );
            draw_text(
                dc,
                &toast.message,
                &msg_fmt,
                &muted_brush,
                OVERLAY_X + 68.0,
                OVERLAY_Y + 36.0,
                OVERLAY_X + OVERLAY_W - 18.0,
                OVERLAY_Y + 58.0,
            );

            // Top-right [Alt+R] hint pill
            let hint_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: OVERLAY_X + OVERLAY_W - 76.0,
                    top: OVERLAY_Y + 14.0,
                    right: OVERLAY_X + OVERLAY_W - 14.0,
                    bottom: OVERLAY_Y + 34.0,
                },
                radiusX: 10.0,
                radiusY: 10.0,
            };
            dc.FillRoundedRectangle(&hint_rr, &input_brush);
            draw_text(
                dc,
                "[Alt+R]",
                &hint_fmt,
                &green_brush,
                hint_rr.rect.left,
                hint_rr.rect.top,
                hint_rr.rect.right,
                hint_rr.rect.bottom,
            );

            // Expanded inline reply box + [ENTER ↵] badge
            if self.reply_open {
                let box_left = OVERLAY_X + 14.0;
                let box_top = OVERLAY_Y + 74.0;
                let box_right = OVERLAY_X + OVERLAY_W - 14.0;
                let box_bottom = box_top + 38.0;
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
                    ("Type quick reply...", &muted_brush)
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

    /// Renders a compact top-right dark-glass notification summary card when `drawer_open` is true.
    pub fn render_drawer(
        &self,
        dc: &ID2D1DeviceContext5,
        fonts: &FontPalette,
        svgs: &SvgIconCache,
        screen_w: u32,
    ) {
        if !self.drawer_open {
            return;
        }

        let (x, y, w, h) = self.drawer_rect(screen_w);
        let glass_bg = rgba_f(11, 11, 15, 0.90);
        let rim_color = rgba_f(255, 255, 255, 0.16);
        let row_bg = rgba_f(22, 22, 27, 0.92);
        let white_color = hex_color(0xFFFFFF, 1.0);
        let muted_color = hex_color(0xFFFFFF, 0.62);
        let green_color = hex_color(COLOR_WHATSAPP_GREEN, 1.0);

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
            let Ok(white_brush) = dc.CreateSolidColorBrush(&white_color, None) else {
                return;
            };
            let Ok(muted_brush) = dc.CreateSolidColorBrush(&muted_color, None) else {
                return;
            };
            let Ok(green_brush) = dc.CreateSolidColorBrush(&green_color, None) else {
                return;
            };

            let Ok(header_fmt) = fonts.format(FONT_MONO, 10.5, true, false) else {
                return;
            };
            let _ = header_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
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
                x + w - 70.0,
                y + 34.0,
            );
            draw_text(
                dc,
                "[ESC]",
                &header_fmt,
                &muted_brush,
                x + w - 58.0,
                y + 12.0,
                x + w - 14.0,
                y + 34.0,
            );

            let mut row_y = y + 44.0;
            if self.active_toasts.is_empty() {
                draw_text(
                    dc,
                    "All quiet — no active notifications",
                    &msg_fmt,
                    &muted_brush,
                    x + 16.0,
                    row_y,
                    x + w - 16.0,
                    row_y + 44.0,
                );
                row_y += 52.0;
            } else {
                for toast in self.active_toasts.iter().rev() {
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
                    let _ = svgs.draw_icon(dc, stem, x + 24.0, row_y + 13.0, 20.0, tint);

                    draw_text(
                        dc,
                        &toast.sender,
                        &sender_fmt,
                        if is_whatsapp { &green_brush } else { &white_brush },
                        x + 54.0,
                        row_y + 4.0,
                        x + w - 20.0,
                        row_y + 23.0,
                    );
                    draw_text(
                        dc,
                        &toast.message,
                        &msg_fmt,
                        &muted_brush,
                        x + 54.0,
                        row_y + 22.0,
                        x + w - 20.0,
                        row_y + 42.0,
                    );
                    row_y += 52.0;
                }
            }

            if self.held_count > 0 {
                let held_text = format!("+{} held during fullscreen game", self.held_count);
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
}
