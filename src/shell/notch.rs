//! Interactive Top Notch Popover (Page 11B: Musik LED Equalizer | Audio Output Switcher | Timer | Rekam).

use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

use crate::config::{FontMode, COLOR_NOTHING_RED};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::audio::{
    get_master_volume_pct, list_output_devices, set_default_output_device, set_master_volume_pct,
    AudioDevice,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchTab {
    Music,
    Audio,
    Timer,
    Recorder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Sleep,
    Restart,
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchAction {
    Outside,
    Consumed,
    VolumeChanged(u8),
    OpenSoundRecorder,
    TakeScreenshot,
    StartScreenRecord,
    Power(PowerAction),
}

fn send_media_key(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[derive(Debug, Clone)]
pub struct NotchPopover {
    pub open: bool,
    pub tab: NotchTab,
    pub font_mode: FontMode,
    pub playing: bool,
    pub timer_running: bool,
    pub timer_secs: f32,
    pub timer_preset_secs: f32,
    pub timer_finished: bool,
    pub recording: bool,
    pub record_secs: f32,
    pub audio_devices: Vec<AudioDevice>,
    pub volume_pct: u8,
    pub dragging_volume: bool,
    pub hovered_tab: Option<NotchTab>,
    pub hovered_device: Option<usize>,
    pub hovered_btn: Option<u8>,
    pub hovered_power: Option<PowerAction>,
    pub pending_power: Option<PowerAction>,
    pub pending_power_secs: f32,
    pub anim: Spring1D,
    screen_w: u32,
}

impl NotchPopover {
    pub fn new(screen_w: u32) -> Self {
        let mut s = Self {
            open: false,
            tab: NotchTab::Audio,
            font_mode: FontMode::EditorialSerif,
            playing: true,
            timer_running: false,
            timer_secs: 25.0 * 60.0,
            timer_preset_secs: 25.0 * 60.0,
            timer_finished: false,
            recording: false,
            record_secs: 0.0,
            audio_devices: Vec::new(),
            volume_pct: 75,
            dragging_volume: false,
            hovered_tab: None,
            hovered_device: None,
            hovered_btn: None,
            hovered_power: None,
            pending_power: None,
            pending_power_secs: 0.0,
            anim: Spring1D::new(0.0),
            screen_w,
        };
        s.refresh_audio();
        s
    }

    pub fn set_screen_size(&mut self, screen_w: u32) {
        self.screen_w = screen_w;
    }

    pub fn set_font_mode(&mut self, mode: FontMode) {
        self.font_mode = mode;
    }

    pub fn sync_volume_pct(&mut self, pct: u8) {
        self.volume_pct = pct.min(100);
    }

    pub fn take_timer_finished(&mut self) -> bool {
        let f = self.timer_finished;
        self.timer_finished = false;
        f
    }

    pub fn refresh_audio(&mut self) {
        self.audio_devices = list_output_devices();
        self.volume_pct = get_master_volume_pct();
    }

    /// Returns `(icon_svg_stem, pill_text)` for the collapsed Center Notch pill.
    pub fn active_audio_summary(&self) -> (&'static str, String) {
        if let Some(dev) = self
            .audio_devices
            .iter()
            .find(|d| d.is_default)
            .or_else(|| self.audio_devices.first())
        {
            (dev.icon_svg, format!("{} · {}%", dev.short_name, self.volume_pct))
        } else {
            ("headphones", format!("AUDIO · {}%", self.volume_pct))
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.refresh_audio();
        } else {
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
        self.dragging_volume = false;
        self.hovered_tab = None;
        self.hovered_device = None;
        self.hovered_btn = None;
        self.hovered_power = None;
        self.pending_power = None;
        self.pending_power_secs = 0.0;
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_volume = false;
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
        if dt.is_finite() && dt > 0.0 {
            if self.timer_running {
                self.timer_secs = (self.timer_secs - dt).max(0.0);
                if self.timer_secs <= 0.0 {
                    self.timer_running = false;
                    self.timer_finished = true;
                }
            }
            if self.recording {
                self.record_secs += dt;
            }
            if self.pending_power.is_some() {
                self.pending_power_secs = (self.pending_power_secs - dt).max(0.0);
                if self.pending_power_secs <= 0.0 {
                    self.pending_power = None;
                }
            }
        }
    }

    pub fn panel_rect(&self) -> (f32, f32, f32, f32) {
        let w = 500.0_f32.min((self.screen_w as f32 - 32.0).max(360.0));
        let h = match self.tab {
            NotchTab::Audio => 478.0,
            NotchTab::Timer => 342.0,
            NotchTab::Recorder => 330.0,
            NotchTab::Music => 312.0,
        };
        let x = ((self.screen_w as f32) - w) * 0.5;
        (x, 52.0, w, h)
    }

    /// Shared pixel-exact rectangles for the 2 `TANGKAP` action cards (Screenshot, Screen Record).
    /// Used identically by `on_mouse_move`, `hit_test_click`, and `render` (zero dead zones).
    pub fn recorder_card_rects(&self) -> [(f32, f32, f32, f32); 2] {
        let (px, py, pw, _) = self.panel_rect();
        let cw = (pw - 48.0 - 14.0) * 0.5;
        [
            (px + 24.0, py + 92.0, cw, 150.0),
            (px + 24.0 + cw + 14.0, py + 92.0, cw, 150.0),
        ]
    }

    fn hit_test_power_row(&self, x: f32, y: f32) -> Option<PowerAction> {
        let (px, py, pw, ph) = self.panel_rect();
        let top = py + ph - 48.0;
        let bottom = py + ph - 14.0;
        if y < top || y > bottom || x < px + 22.0 || x > px + pw - 22.0 {
            return None;
        }
        let bw = (pw - 44.0 - 16.0) / 3.0;
        let idx = ((x - (px + 22.0)) / (bw + 8.0)) as usize;
        match idx {
            0 => Some(PowerAction::Sleep),
            1 => Some(PowerAction::Restart),
            2 => Some(PowerAction::Shutdown),
            _ => None,
        }
    }

    fn apply_volume_x(&mut self, x: f32) -> u8 {
        let (px, _, pw, _) = self.panel_rect();
        let pct = (((x - (px + 22.0)) / (pw - 44.0)).clamp(0.0, 1.0) * 100.0).round() as u8;
        self.volume_pct = pct;
        let _ = set_master_volume_pct(pct);
        pct
    }

    /// Updates hover feedback and drags volume slider smoothly.
    /// Returns `(needs_redraw, new_volume_pct_if_changed)`.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> (bool, Option<u8>) {
        let mut dirty = false;
        let mut vol_changed = None;
        if self.dragging_volume && self.open && self.tab == NotchTab::Audio {
            let pct = self.apply_volume_x(x);
            vol_changed = Some(pct);
            dirty = true;
        } else if !self.open {
            self.dragging_volume = false;
        }

        let mut next_tab = None;
        let mut next_dev = None;
        let mut next_btn = None;
        let mut next_power = None;

        if self.open {
            let (px, py, pw, ph) = self.panel_rect();
            if x >= px && x <= px + pw && y >= py && y <= py + ph {
                if let Some(pa) = self.hit_test_power_row(x, y) {
                    next_power = Some(pa);
                } else if y >= py + 16.0 && y <= py + 52.0 && x >= px + 18.0 && x <= px + pw - 18.0 {
                    let rel = ((x - (px + 18.0)) / (pw - 36.0)).clamp(0.0, 0.999);
                    next_tab = Some(match (rel * 4.0) as usize {
                        0 => NotchTab::Music,
                        1 => NotchTab::Audio,
                        2 => NotchTab::Timer,
                        _ => NotchTab::Recorder,
                    });
                } else {
                    match self.tab {
                        NotchTab::Audio => {
                            if y >= py + 162.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                                let idx = ((y - (py + 162.0)) / 62.0) as usize;
                                let row_y = py + 162.0 + idx as f32 * 62.0;
                                if idx < self.audio_devices.len().min(4) && y <= row_y + 54.0 {
                                    next_dev = Some(idx);
                                }
                            }
                        }
                        NotchTab::Music => {
                            if y >= py + 194.0 && y <= py + 236.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                                let bw = (pw - 48.0 - 20.0) / 3.0;
                                let idx = ((x - (px + 24.0)) / (bw + 10.0)) as usize;
                                if idx < 3 {
                                    next_btn = Some(idx as u8);
                                }
                            }
                        }
                        NotchTab::Timer => {
                            if y >= py + 166.0 && y <= py + 202.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                                let bw = (pw - 48.0 - 24.0) / 4.0;
                                let idx = ((x - (px + 24.0)) / (bw + 8.0)) as usize;
                                if idx < 4 {
                                    next_btn = Some(idx as u8);
                                }
                            } else if y >= py + 216.0 && y <= py + 260.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                                next_btn = Some(4);
                            }
                        }
                        NotchTab::Recorder => {
                            let cards = self.recorder_card_rects();
                            for (ci, (cx, cy, cw, ch)) in cards.iter().enumerate() {
                                if x >= *cx && x <= *cx + *cw && y >= *cy && y <= *cy + *ch {
                                    next_btn = Some(ci as u8);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        if next_tab != self.hovered_tab
            || next_dev != self.hovered_device
            || next_btn != self.hovered_btn
            || next_power != self.hovered_power
        {
            self.hovered_tab = next_tab;
            self.hovered_device = next_dev;
            self.hovered_btn = next_btn;
            self.hovered_power = next_power;
            dirty = true;
        }
        (dirty, vol_changed)
    }

    pub fn hit_test_click(&mut self, x: f32, y: f32) -> NotchAction {
        if !self.open {
            return NotchAction::Outside;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return NotchAction::Outside;
        }
        // Bottom Power Action Row (Safe 2-click confirmation)
        if let Some(pa) = self.hit_test_power_row(x, y) {
            if self.pending_power == Some(pa) {
                self.pending_power = None;
                self.pending_power_secs = 0.0;
                return NotchAction::Power(pa);
            } else {
                self.pending_power = Some(pa);
                self.pending_power_secs = 4.0;
                return NotchAction::Consumed;
            }
        }
        // Clicking anywhere else cancels pending power confirmation safely.
        self.pending_power = None;
        self.pending_power_secs = 0.0;
        // Top 4-tab strip (y in py+14..py+56)
        if y >= py + 14.0 && y <= py + 56.0 {
            let rel = ((x - (px + 18.0)) / (pw - 36.0)).clamp(0.0, 0.999);
            self.tab = match (rel * 4.0) as usize {
                0 => NotchTab::Music,
                1 => {
                    self.refresh_audio();
                    NotchTab::Audio
                }
                2 => NotchTab::Timer,
                _ => NotchTab::Recorder,
            };
            self.hovered_btn = None;
            return NotchAction::Consumed;
        }

        match self.tab {
            NotchTab::Audio => {
                // Volume slider (y in py+88..py+134)
                if y >= py + 88.0 && y <= py + 134.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                    self.dragging_volume = true;
                    let pct = self.apply_volume_x(x);
                    return NotchAction::VolumeChanged(pct);
                }
                // Output devices list (up to 4 rows starting at py+162)
                if y >= py + 162.0 {
                    let idx = ((y - (py + 162.0)) / 62.0) as usize;
                    if let Some(dev) = self.audio_devices.get(idx).cloned() {
                        if set_default_output_device(&dev.id) {
                            self.refresh_audio();
                        }
                    }
                    return NotchAction::Consumed;
                }
            }
            NotchTab::Music => {
                if y >= py + 194.0 && y <= py + 236.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                    let bw = (pw - 48.0 - 20.0) / 3.0;
                    let idx = ((x - (px + 24.0)) / (bw + 10.0)) as usize;
                    match idx {
                        0 => send_media_key(VK_MEDIA_PREV_TRACK),
                        1 => {
                            self.playing = !self.playing;
                            send_media_key(VK_MEDIA_PLAY_PAUSE);
                        }
                        _ => send_media_key(VK_MEDIA_NEXT_TRACK),
                    }
                }
            }
            NotchTab::Timer => {
                // Preset pills [ 5M ] [ 15M ] [ 25M ] [ RESET ]
                if y >= py + 166.0 && y <= py + 202.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                    let bw = (pw - 48.0 - 24.0) / 4.0;
                    let idx = ((x - (px + 24.0)) / (bw + 8.0)) as usize;
                    match idx {
                        0 => {
                            self.timer_preset_secs = 5.0 * 60.0;
                            self.timer_secs = self.timer_preset_secs;
                            self.timer_running = false;
                        }
                        1 => {
                            self.timer_preset_secs = 15.0 * 60.0;
                            self.timer_secs = self.timer_preset_secs;
                            self.timer_running = false;
                        }
                        2 => {
                            self.timer_preset_secs = 25.0 * 60.0;
                            self.timer_secs = self.timer_preset_secs;
                            self.timer_running = false;
                        }
                        _ => {
                            self.timer_secs = self.timer_preset_secs;
                            self.timer_running = false;
                        }
                    }
                } else if y >= py + 216.0 && y <= py + 260.0 && x >= px + 24.0 && x <= px + pw - 24.0 {
                    if self.timer_secs <= 0.0 {
                        self.timer_secs = self.timer_preset_secs;
                    }
                    self.timer_running = !self.timer_running;
                }
            }
            NotchTab::Recorder => {
                // Two big action cards: Left = Screenshot (camera.svg), Right = Screen Record (video.svg)
                let [left_card, right_card] = self.recorder_card_rects();
                if x >= left_card.0
                    && x <= left_card.0 + left_card.2
                    && y >= left_card.1
                    && y <= left_card.1 + left_card.3
                {
                    self.close();
                    return NotchAction::TakeScreenshot;
                }
                if x >= right_card.0
                    && x <= right_card.0 + right_card.2
                    && y >= right_card.1
                    && y <= right_card.1 + right_card.3
                {
                    self.close();
                    return NotchAction::StartScreenRecord;
                }
            }
        }
        NotchAction::Consumed
    }

    pub fn render(&self, dc: &ID2D1DeviceContext5, fonts: &FontPalette, svgs: &SvgIconCache) {
        let alpha = self.anim.value.clamp(0.0, 1.0);
        if alpha <= 0.02 {
            return;
        }
        let (px, py, pw, ph) = self.panel_rect();
        let py = py - (1.0 - alpha) * 14.0;
        unsafe {
            let Ok(bg) = dc.CreateSolidColorBrush(&hex_color(0x09090D, 0.95 * alpha), None) else { return };
            let Ok(border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.22 * alpha), None) else { return };
            let Ok(hover_border) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.48 * alpha), None) else { return };
            let Ok(tab_bg) = dc.CreateSolidColorBrush(&hex_color(0x14141A, alpha), None) else { return };
            let Ok(hover_bg) = dc.CreateSolidColorBrush(&hex_color(0x1F1F28, alpha), None) else { return };
            let Ok(circ_dark) = dc.CreateSolidColorBrush(&hex_color(0x1F1F27, alpha), None) else { return };
            let Ok(white) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, alpha), None) else { return };
            let Ok(black) = dc.CreateSolidColorBrush(&hex_color(0x000000, alpha), None) else { return };
            let Ok(muted) = dc.CreateSolidColorBrush(&hex_color(0x9CA3AF, alpha), None) else { return };
            let Ok(dim) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.18 * alpha), None) else { return };
            let Ok(red) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, alpha), None) else { return };
            let Ok(_red_glow) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, 0.30 * alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // 4-Tab Strip
            let tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 18.0, top: py + 16.0, right: px + pw - 18.0, bottom: py + 52.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&tr, &tab_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let labels = [
                    (NotchTab::Music, "MUSIK"),
                    (NotchTab::Audio, "AUDIO"),
                    (NotchTab::Timer, "TIMER"),
                    (NotchTab::Recorder, "TANGKAP"),
                ];
                let tw = (pw - 36.0) / 4.0;
                for (i, (tb, lbl)) in labels.iter().enumerate() {
                    let tx = px + 18.0 + (i as f32) * tw;
                    let active = self.tab == *tb;
                    let hovered = self.hovered_tab == Some(*tb);
                    if active || hovered {
                        let ap = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: tx + 3.0, top: py + 19.0, right: tx + tw - 3.0, bottom: py + 49.0 },
                            radiusX: 15.0,
                            radiusY: 15.0,
                        };
                        dc.FillRoundedRectangle(&ap, if active { &white } else { &hover_bg });
                    }
                    let text_u16: Vec<u16> = lbl.encode_utf16().collect();
                    let brush = if active { &black } else if hovered { &white } else { &muted };
                    ID2D1RenderTarget::DrawText(dc, &text_u16, &tfmt, &D2D_RECT_F { left: tx, top: py + 16.0, right: tx + tw, bottom: py + 52.0 }, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }

            match self.tab {
                NotchTab::Audio => {
                    if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                        let _ = hfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let h: Vec<u16> = "VOLUME UTAMA  ·  OUTPUT AKTIF".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 62.0, right: px + pw - 96.0, bottom: py + 88.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        let h2: Vec<u16> = "PILIH PERANGKAT OUTPUT AUDIO (1-KLIK PINDAH)".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &h2, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 138.0, right: px + pw - 24.0, bottom: py + 158.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 18.0, true, false) {
                        let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = nfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                        let pv: Vec<u16> = format!("{}%", self.volume_pct).encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &pv, &nfmt, &D2D_RECT_F { left: px + pw - 96.0, top: py + 62.0, right: px + pw - 24.0, bottom: py + 88.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }

                    // Thick Nothing White Volume Slider with Binary-Flip icon contrast (0%..100%)
                    let sl_w = pw - 44.0;
                    let sl_tr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 22.0, top: py + 92.0, right: px + pw - 22.0, bottom: py + 126.0 },
                        radiusX: 17.0,
                        radiusY: 17.0,
                    };
                    dc.FillRoundedRectangle(&sl_tr, &tab_bg);
                    let _ = svgs.draw_icon_alpha(dc, "volume_high", px + 34.0, py + 101.0, 16.0, "#FFFFFF", alpha);
                    if self.volume_pct > 0 {
                        let fill_w = ((self.volume_pct as f32 / 100.0).clamp(0.0, 1.0)) * sl_w;
                        let clip_r = D2D_RECT_F {
                            left: px + 22.0,
                            top: py + 92.0,
                            right: px + 22.0 + fill_w,
                            bottom: py + 126.0,
                        };
                        dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        let sl_fg = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + 22.0, top: py + 92.0, right: px + 22.0 + fill_w.max(34.0), bottom: py + 126.0 },
                            radiusX: 17.0,
                            radiusY: 17.0,
                        };
                        dc.FillRoundedRectangle(&sl_fg, &white);
                        let _ = svgs.draw_icon_alpha(dc, "volume_high", px + 34.0, py + 101.0, 16.0, "#000000", alpha);
                        dc.PopAxisAlignedClip();
                    }

                    // Output Devices List (up to 4)
                    let name_fmt = fonts.format(FONT_SANS, 12.5, true, false).ok();
                    let sub_fmt = fonts.format(FONT_MONO, 9.5, true, false).ok();
                    let tag_fmt = fonts.format(FONT_MONO, 9.5, true, true).ok();

                    for (i, dev) in self.audio_devices.iter().take(4).enumerate() {
                        let ry = py + 162.0 + i as f32 * 62.0;
                        let hovered = self.hovered_device == Some(i);
                        let dr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + 22.0, top: ry, right: px + pw - 22.0, bottom: ry + 54.0 },
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        dc.FillRoundedRectangle(
                            &dr,
                            if dev.is_default {
                                &white
                            } else if hovered {
                                &hover_bg
                            } else {
                                &tab_bg
                            },
                        );
                        dc.DrawRoundedRectangle(
                            &dr,
                            if dev.is_default {
                                &red
                            } else if hovered {
                                &hover_border
                            } else {
                                &border
                            },
                            if dev.is_default { 1.6 } else if hovered { 1.2 } else { 1.0 },
                            None,
                        );

                        let icx = px + 48.0;
                        let icy = ry + 27.0;
                        dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 17.0, radiusY: 17.0 }, if dev.is_default { &black } else { &circ_dark });
                        svgs.draw_icon_alpha(dc, dev.icon_svg, icx - 9.0, icy - 9.0, 18.0, "#FFFFFF", alpha);

                        if let Some(ref fmt) = name_fmt {
                            let nu: Vec<u16> = dev.name.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 8.0, right: px + pw - 100.0, bottom: ry + 28.0 }, if dev.is_default { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        if let Some(ref fmt) = sub_fmt {
                            let sub = match dev.icon_svg {
                                "headphones" => "HEADSET / AUDIO PORT",
                                "bluetooth" => "BLUETOOTH AUDIO",
                                "monitor_audio" => "DISPLAY / HDMI AUDIO",
                                _ => "SPEAKER / LINE OUT",
                            };
                            let su: Vec<u16> = sub.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 29.0, right: px + pw - 100.0, bottom: ry + 46.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        if dev.is_default {
                            let ap = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: px + pw - 88.0, top: ry + 15.0, right: px + pw - 34.0, bottom: ry + 39.0 },
                                radiusX: 12.0,
                                radiusY: 12.0,
                            };
                            dc.FillRoundedRectangle(&ap, &red);
                            if let Some(ref fmt) = tag_fmt {
                                let au: Vec<u16> = "AKTIF".encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(dc, &au, fmt, &ap.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                            }
                        }
                    }
                }
                NotchTab::Music => {
                    let disp_font = FontPalette::display_font(self.font_mode);
                    if let Ok(sfmt) = fonts.format(disp_font, 22.0, false, false) {
                        let s: Vec<u16> = "Media Sistem".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &s, &sfmt, &D2D_RECT_F { left: px + 24.0, top: py + 66.0, right: px + pw - 24.0, bottom: py + 98.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                        let sub_str = if self.playing {
                            "KONTROL MEDIA WINDOWS  ·  DIPUTAR"
                        } else {
                            "KONTROL MEDIA WINDOWS  ·  DIJEDA"
                        };
                        let sub: Vec<u16> = sub_str.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &sub, &mfmt, &D2D_RECT_F { left: px + 24.0, top: py + 100.0, right: px + pw - 24.0, bottom: py + 118.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    for ci in 0..22 {
                        let col_h = if self.playing { 2 + ((ci * 5 + 2) % 4) } else { 1 };
                        for ri in 0..col_h {
                            let b = if ci == 12 { &red } else if ci < 12 { &white } else { &dim };
                            dc.FillEllipse(&D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: px + 32.0 + ci as f32 * 20.0, y: py + 174.0 - ri as f32 * 11.0 },
                                radiusX: 3.5,
                                radiusY: 3.5,
                            }, b);
                        }
                    }
                    let bw = (pw - 48.0 - 20.0) / 3.0;
                    let btns = [
                        (0u8, "skip_back"),
                        (1u8, if self.playing { "pause" } else { "play" }),
                        (2u8, "skip_forward"),
                    ];
                    for (bi, ico) in btns {
                        let bx = px + 24.0 + bi as f32 * (bw + 10.0);
                        let br = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: bx, top: py + 194.0, right: bx + bw, bottom: py + 236.0 },
                            radiusX: 21.0,
                            radiusY: 21.0,
                        };
                        let hovered = self.hovered_btn == Some(bi);
                        let primary = bi == 1;
                        dc.FillRoundedRectangle(
                            &br,
                            if primary {
                                &white
                            } else if hovered {
                                &hover_bg
                            } else {
                                &tab_bg
                            },
                        );
                        dc.DrawRoundedRectangle(
                            &br,
                            if hovered { &red } else { &border },
                            if hovered { 1.4 } else { 1.0 },
                            None,
                        );
                        let icx = bx + bw * 0.5;
                        let icy = py + 215.0;
                        let tint = if primary { "#000000" } else { "#FFFFFF" };
                        let _ = svgs.draw_icon_alpha(dc, ico, icx - 10.0, icy - 10.0, 20.0, tint, alpha);
                    }
                }
                NotchTab::Timer => {
                    let mins = (self.timer_secs as u32) / 60;
                    let secs = (self.timer_secs as u32) % 60;
                    let tstr = format!("{mins:02}:{secs:02}");
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 46.0, true, true) {
                        let tu: Vec<u16> = tstr.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, &nfmt, &D2D_RECT_F { left: px + 24.0, top: py + 72.0, right: px + pw - 24.0, bottom: py + 150.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    // 4 Preset pills: [ 5M ] [ 15M ] [ 25M ] [ RESET ]
                    let bw = (pw - 48.0 - 24.0) / 4.0;
                    let presets = [
                        (0u8, "5M", (self.timer_preset_secs - 300.0).abs() < 1.0),
                        (1u8, "15M", (self.timer_preset_secs - 900.0).abs() < 1.0),
                        (2u8, "25M", (self.timer_preset_secs - 1500.0).abs() < 1.0),
                        (3u8, "RESET", false),
                    ];
                    if let Ok(pfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                        for (bi, lbl, active) in presets {
                            let bx = px + 24.0 + bi as f32 * (bw + 8.0);
                            let pr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: bx, top: py + 166.0, right: bx + bw, bottom: py + 202.0 },
                                radiusX: 14.0,
                                radiusY: 14.0,
                            };
                            let hovered = self.hovered_btn == Some(bi);
                            dc.FillRoundedRectangle(
                                &pr,
                                if active {
                                    &white
                                } else if hovered {
                                    &hover_bg
                                } else {
                                    &tab_bg
                                },
                            );
                            dc.DrawRoundedRectangle(
                                &pr,
                                if hovered { &red } else { &border },
                                if hovered { 1.3 } else { 1.0 },
                                None,
                            );
                            let lu: Vec<u16> = lbl.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &lu, &pfmt, &pr.rect, if active { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                    }
                    // Primary Start / Pause pill
                    let act_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 24.0, top: py + 216.0, right: px + pw - 24.0, bottom: py + 260.0 },
                        radiusX: 22.0,
                        radiusY: 22.0,
                    };
                    let btn_hovered = self.hovered_btn == Some(4);
                    dc.FillRoundedRectangle(&act_rr, if self.timer_running { &red } else if btn_hovered { &white } else { &tab_bg });
                    dc.DrawRoundedRectangle(&act_rr, if self.timer_running || btn_hovered { &red } else { &border }, 1.2, None);
                    if let Ok(cfmt) = fonts.format(FONT_MONO, 11.5, true, true) {
                        let lbl = if self.timer_running {
                            "●  JEDA TIMER FOKUS"
                        } else {
                            "▶  MULAI TIMER FOKUS"
                        };
                        let cu: Vec<u16> = lbl.encode_utf16().collect();
                        let fg = if !self.timer_running && btn_hovered { &black } else { &white };
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &act_rr.rect, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Recorder => {
                    if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                        let h: Vec<u16> = "TANGKAP LAYAR  ·  1-KLIK TANPA BUKA SNIPPING TOOL".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 66.0, right: px + pw - 24.0, bottom: py + 84.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let card_rects = self.recorder_card_rects();
                    let cards = [
                        (0u8, "camera", "SCREENSHOT", "Area / Jendela (Win+Shift+S)", false),
                        (1u8, "video", "REKAM LAYAR", "Rekam Video (Win+Alt+R)", true),
                    ];
                    let t_fmt = fonts.format(FONT_MONO, 11.5, true, true).ok();
                    let s_fmt = fonts.format(FONT_SANS, 10.5, false, true).ok();
                    for (ci, ico, title, sub, is_rec) in cards {
                        let (cx, cy_base, cw, ch) = card_rects[ci as usize];
                        let cy = cy_base - (1.0 - alpha) * 14.0;
                        let cr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: cx, top: cy, right: cx + cw, bottom: cy + ch },
                            radiusX: 22.0,
                            radiusY: 22.0,
                        };
                        let hovered = self.hovered_btn == Some(ci);
                        dc.FillRoundedRectangle(&cr, if hovered { &white } else { &tab_bg });
                        dc.DrawRoundedRectangle(&cr, if hovered || is_rec { &red } else { &border }, if hovered { 1.8 } else { 1.0 }, None);

                        let icx = cx + cw * 0.5;
                        let icy = cy + 50.0;
                        dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 24.0, radiusY: 24.0 }, if is_rec { &red } else if hovered { &black } else { &circ_dark });
                        let _ = svgs.draw_icon_alpha(dc, ico, icx - 12.0, icy - 12.0, 24.0, "#FFFFFF", alpha);
                        if let Some(ref fmt) = t_fmt {
                            let tu: Vec<u16> = title.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &tu, fmt, &D2D_RECT_F { left: cx + 8.0, top: cy + 86.0, right: cx + cw - 8.0, bottom: cy + 108.0 }, if hovered { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        if let Some(ref fmt) = s_fmt {
                            let su: Vec<u16> = sub.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: cx + 8.0, top: cy + 110.0, right: cx + cw - 8.0, bottom: cy + 134.0 }, if hovered { &black } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                    }
                }
            }

            // Bottom Power Strip across ALL tabs: Icon-only Sleep · Restart · Power Off (2-click safe confirm)
            let sep_y = py + ph - 58.0;
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: px + 22.0,
                    top: sep_y,
                    right: px + pw - 22.0,
                    bottom: sep_y + 1.0,
                },
                &dim,
            );
            let p_top = py + ph - 48.0;
            let p_bottom = py + ph - 14.0;
            let pbw = (pw - 44.0 - 16.0) / 3.0;
            let power_btns = [
                (PowerAction::Sleep, "moon"),
                (PowerAction::Restart, "rotate_cw"),
                (PowerAction::Shutdown, "power"),
            ];
            let pfmt = fonts.format(FONT_MONO, 9.5, true, true).ok();
            for (i, (pa, ico)) in power_btns.into_iter().enumerate() {
                let bx = px + 22.0 + i as f32 * (pbw + 8.0);
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: p_top,
                        right: bx + pbw,
                        bottom: p_bottom,
                    },
                    radiusX: 17.0,
                    radiusY: 17.0,
                };
                let armed = self.pending_power == Some(pa);
                let hovered = self.hovered_power == Some(pa);
                let is_shutdown = pa == PowerAction::Shutdown;
                let fill = if armed {
                    &red
                } else if hovered {
                    &hover_bg
                } else {
                    &tab_bg
                };
                let stroke = if armed || is_shutdown || hovered {
                    &red
                } else {
                    &border
                };
                dc.FillRoundedRectangle(&pr, fill);
                dc.DrawRoundedRectangle(&pr, stroke, if armed { 1.6 } else { 1.0 }, None);

                if armed {
                    if let Some(ref fmt) = pfmt {
                        let tu: Vec<u16> = "KONFIRMASI?".encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &tu, fmt, &pr.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                } else {
                    let icx = bx + pbw * 0.5;
                    let icy = (p_top + p_bottom) * 0.5;
                    let tint = if is_shutdown { "#D71921" } else { "#FFFFFF" };
                    let _ = svgs.draw_icon_alpha(dc, ico, icx - 9.0, icy - 9.0, 18.0, tint, alpha);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notch_timer_presets_reset_and_completion_flag() {
        let mut notch = NotchPopover::new(1920);
        notch.open = true;
        notch.tab = NotchTab::Timer;
        let (px, py, pw, _) = notch.panel_rect();
        let bw = (pw - 48.0 - 24.0) / 4.0;

        // Click 5M preset
        assert_eq!(notch.hit_test_click(px + 24.0 + bw * 0.5, py + 184.0), NotchAction::Consumed);
        assert_eq!(notch.timer_secs, 300.0);

        // Start timer and run it down to 00:00 -> fires timer_finished
        assert_eq!(notch.hit_test_click(px + pw * 0.5, py + 236.0), NotchAction::Consumed);
        assert!(notch.timer_running);
        notch.timer_secs = 0.05;
        notch.step(0.1);
        assert!(!notch.timer_running);
        assert!(notch.take_timer_finished());
        assert!(!notch.take_timer_finished());

        // Click RESET -> restores 5M preset cleanly
        assert_eq!(notch.hit_test_click(px + 24.0 + 3.0 * (bw + 8.0) + bw * 0.5, py + 184.0), NotchAction::Consumed);
        assert_eq!(notch.timer_secs, 300.0);
    }

    #[test]
    fn notch_capture_tab_triggers_screenshot_and_screen_record() {
        let mut notch = NotchPopover::new(1920);
        notch.open = true;
        notch.tab = NotchTab::Recorder;
        let [left, right] = notch.recorder_card_rects();

        // Exact pixel hover bounds: corners inside left & right cards highlight cleanly;
        // gap between cards and area above/below cards do not falsely highlight.
        let (d1, _) = notch.on_mouse_move(left.0 + 2.0, left.1 + 2.0);
        assert!(d1);
        assert_eq!(notch.hovered_btn, Some(0));

        let (d2, _) = notch.on_mouse_move(left.0 + left.2 - 2.0, left.1 + left.3 - 2.0);
        assert!(!d2);
        assert_eq!(notch.hovered_btn, Some(0));

        // 14px gap between cards has no false hover
        let (d_gap, _) = notch.on_mouse_move(left.0 + left.2 + 7.0, left.1 + 40.0);
        assert!(d_gap);
        assert_eq!(notch.hovered_btn, None);

        // Right card bounds
        let (d3, _) = notch.on_mouse_move(right.0 + 2.0, right.1 + right.3 - 2.0);
        assert!(d3);
        assert_eq!(notch.hovered_btn, Some(1));

        // Click left card near bottom edge (py + 240) -> Screenshot
        assert_eq!(
            notch.hit_test_click(left.0 + 10.0, left.1 + left.3 - 2.0),
            NotchAction::TakeScreenshot
        );
        assert!(!notch.open);

        // Click right card near top edge (py + 94) -> Screen Record
        notch.open = true;
        notch.tab = NotchTab::Recorder;
        assert_eq!(
            notch.hit_test_click(right.0 + right.2 - 10.0, right.1 + 2.0),
            NotchAction::StartScreenRecord
        );
        assert!(!notch.open);
    }

    #[test]
    fn notch_power_buttons_require_two_click_confirmation_and_auto_cancel() {
        let mut notch = NotchPopover::new(1920);
        notch.open = true;
        let (px, py, pw, ph) = notch.panel_rect();
        let pbw = (pw - 44.0 - 16.0) / 3.0;
        let btn_y = py + ph - 30.0;
        let sleep_x = px + 22.0 + pbw * 0.5;
        let restart_x = px + 22.0 + pbw + 8.0 + pbw * 0.5;
        let shutdown_x = px + 22.0 + 2.0 * (pbw + 8.0) + pbw * 0.5;

        // 1st click arms Sleep without firing
        assert_eq!(notch.hit_test_click(sleep_x, btn_y), NotchAction::Consumed);
        assert_eq!(notch.pending_power, Some(PowerAction::Sleep));

        // Clicking a different button switches confirmation instead of firing
        assert_eq!(notch.hit_test_click(restart_x, btn_y), NotchAction::Consumed);
        assert_eq!(notch.pending_power, Some(PowerAction::Restart));

        // Auto-cancels after 4s timeout
        notch.step(4.5);
        assert_eq!(notch.pending_power, None);

        // 2 consecutive clicks on Shutdown fires Power(Shutdown)
        assert_eq!(notch.hit_test_click(shutdown_x, btn_y), NotchAction::Consumed);
        assert_eq!(
            notch.hit_test_click(shutdown_x, btn_y),
            NotchAction::Power(PowerAction::Shutdown)
        );
        assert_eq!(notch.pending_power, None);
    }
}
