//! Interactive Top Notch Popover (Page 11B: Musik LED Equalizer | Audio Output Switcher | Timer | Rekam).

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext5, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

use crate::config::{tr, FontMode, Language, COLOR_NOTHING_RED, COLOR_WHATSAPP_GREEN};
use crate::gpu::{hex_color, FontPalette, SvgIconCache, FONT_MONO, FONT_NDOT, FONT_SANS};
use crate::motion::Spring1D;
use crate::shell::audio::{
    get_master_volume_pct, list_active_app_sessions, list_output_devices, reset_all_app_volumes,
    set_app_session_volume, set_default_output_device, set_master_volume_pct,
    toggle_app_session_mute, AppAudioSession, AudioDevice,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaNowPlaying {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

pub struct NotchPopover {
    pub open: bool,
    pub tab: NotchTab,
    pub font_mode: FontMode,
    pub lang: Language,
    pub playing: bool,
    pub track_title: String,
    pub track_artist: String,
    pub eq_phase: f32,
    pub timer_running: bool,
    pub timer_secs: f32,
    pub timer_preset_secs: f32,
    pub timer_finished: bool,
    pub recording: bool,
    pub record_secs: f32,
    pub audio_devices: Vec<AudioDevice>,
    pub app_sessions: Vec<AppAudioSession>,
    pub output_dropdown_open: bool,
    pub output_scroll: usize,
    pub app_scroll: usize,
    pub volume_pct: u8,
    pub dragging_volume: bool,
    pub dragging_app_pid: Option<u32>,
    pub hovered_tab: Option<NotchTab>,
    pub hovered_output_header: bool,
    pub hovered_reset_apps: bool,
    pub hovered_device: Option<usize>,
    pub hovered_app: Option<usize>,
    pub hovered_btn: Option<u8>,
    pub hovered_power: Option<PowerAction>,
    pub pending_power: Option<PowerAction>,
    pub pending_power_secs: f32,
    pub anim: Spring1D,
    media_rx: Option<Receiver<MediaNowPlaying>>,
    screen_w: u32,
}

impl NotchPopover {
    pub fn new(screen_w: u32) -> Self {
        let mut s = Self {
            open: false,
            tab: NotchTab::Audio,
            font_mode: FontMode::EditorialSerif,
            lang: Language::Id,
            playing: false,
            track_title: "Tidak Ada Media".to_string(),
            track_artist: "MEDIA WINDOWS".to_string(),
            eq_phase: 0.0,
            timer_running: false,
            timer_secs: 25.0 * 60.0,
            timer_preset_secs: 25.0 * 60.0,
            timer_finished: false,
            recording: false,
            record_secs: 0.0,
            audio_devices: Vec::new(),
            app_sessions: Vec::new(),
            output_dropdown_open: false,
            output_scroll: 0,
            app_scroll: 0,
            volume_pct: 75,
            dragging_volume: false,
            dragging_app_pid: None,
            hovered_tab: None,
            hovered_output_header: false,
            hovered_reset_apps: false,
            hovered_device: None,
            hovered_app: None,
            hovered_btn: None,
            hovered_power: None,
            pending_power: None,
            pending_power_secs: 0.0,
            anim: Spring1D::new(0.0),
            media_rx: if cfg!(test) { None } else { Some(spawn_media_watcher()) },
            screen_w,
        };
        s.refresh_audio();
        s
    }

    /// Drains latest GSMTC media metadata from background watcher without blocking.
    pub fn poll_media(&mut self) -> bool {
        let mut latest = None;
        if let Some(ref rx) = self.media_rx {
            while let Ok(info) = rx.try_recv() {
                latest = Some(info);
            }
        }
        if let Some(info) = latest {
            self.apply_media_state(info)
        } else {
            false
        }
    }

    pub fn apply_media_state(&mut self, info: MediaNowPlaying) -> bool {
        let next_title = if info.title.trim().is_empty() {
            "Tidak Ada Media".to_string()
        } else {
            info.title
        };
        let next_artist = if info.artist.trim().is_empty() {
            "MEDIA WINDOWS".to_string()
        } else {
            info.artist
        };
        let changed = self.track_title != next_title
            || self.track_artist != next_artist
            || self.playing != info.playing;
        self.track_title = next_title;
        self.track_artist = next_artist;
        self.playing = info.playing;
        changed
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
        self.app_sessions = list_active_app_sessions();
        self.volume_pct = get_master_volume_pct();
        let max_dev_scroll = self.audio_devices.len().saturating_sub(4);
        if self.output_scroll > max_dev_scroll {
            self.output_scroll = max_dev_scroll;
        }
        let max_app_scroll = self.app_sessions.len().saturating_sub(4);
        if self.app_scroll > max_app_scroll {
            self.app_scroll = max_app_scroll;
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging_volume || self.dragging_app_pid.is_some()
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
        self.dragging_app_pid = None;
        self.output_dropdown_open = false;
        self.hovered_tab = None;
        self.hovered_output_header = false;
        self.hovered_reset_apps = false;
        self.hovered_device = None;
        self.hovered_app = None;
        self.hovered_btn = None;
        self.hovered_power = None;
        self.pending_power = None;
        self.pending_power_secs = 0.0;
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_volume = false;
        self.dragging_app_pid = None;
    }

    pub fn step(&mut self, dt: f32) {
        self.anim.step(dt, 300.0, 28.0);
        if dt.is_finite() && dt > 0.0 {
            if self.open && self.tab == NotchTab::Music && self.playing {
                self.eq_phase = (self.eq_phase + dt * 5.5) % (std::f32::consts::TAU * 32.0);
            }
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
            NotchTab::Audio => 492.0,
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

    pub fn power_button_rects(&self) -> [(PowerAction, (f32, f32, f32, f32)); 3] {
        let (px, py, pw, ph) = self.panel_rect();
        let sz = 28.0;
        let gap = 8.0;
        let top = py + ph - 44.0;
        let right_edge = px + pw - 22.0;
        let start_x = right_edge - (sz * 3.0 + gap * 2.0);
        [
            (PowerAction::Sleep, (start_x, top, sz, sz)),
            (PowerAction::Restart, (start_x + sz + gap, top, sz, sz)),
            (PowerAction::Shutdown, (start_x + (sz + gap) * 2.0, top, sz, sz)),
        ]
    }

    fn hit_test_power_row(&self, x: f32, y: f32) -> Option<PowerAction> {
        for (pa, (bx, by, bw, bh)) in self.power_button_rects() {
            if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                return Some(pa);
            }
        }
        None
    }

    fn apply_volume_x(&mut self, x: f32) -> u8 {
        let (px, _, pw, _) = self.panel_rect();
        let pct = (((x - (px + 22.0)) / (pw - 44.0)).clamp(0.0, 1.0) * 100.0).round() as u8;
        self.volume_pct = pct;
        let _ = set_master_volume_pct(pct);
        pct
    }

    fn apply_app_volume_x(&mut self, pid: u32, x: f32) -> bool {
        let (px, _, pw, _) = self.panel_rect();
        let sl_left = px + 68.0;
        let sl_w = (pw - 144.0).max(80.0);
        let pct = (((x - sl_left) / sl_w).clamp(0.0, 1.0) * 100.0).round() as u8;
        if let Some(sess) = self.app_sessions.iter_mut().find(|s| s.pid == pid) {
            if sess.volume_pct != pct || sess.muted != (pct == 0) {
                sess.volume_pct = pct;
                sess.muted = pct == 0;
                let _ = set_app_session_volume(pid, pct);
                return true;
            }
        }
        false
    }

    /// Handles mouse wheel inside the Notch Audio tab:
    /// - Scrolls the output device list when dropdown is open (supports 1..10+ outputs).
    /// - Adjusts hovered app volume by +/-5% when pointer is over an app slider, or scrolls the app list.
    pub fn on_mouse_wheel(&mut self, x: f32, y: f32, delta_step: i8) -> bool {
        if !self.open || self.tab != NotchTab::Audio {
            return false;
        }
        let (px, py, pw, ph) = self.panel_rect();
        if x < px || x > px + pw || y < py || y > py + ph {
            return false;
        }
        if self.output_dropdown_open {
            let max_scroll = self.audio_devices.len().saturating_sub(4);
            let next = if delta_step > 0 {
                self.output_scroll.saturating_sub(1)
            } else {
                (self.output_scroll + 1).min(max_scroll)
            };
            if next != self.output_scroll {
                self.output_scroll = next;
                return true;
            }
            return false;
        }
        // Per-app volume mixer area (y in py+206..py+426)
        if y >= py + 206.0 && y <= py + 426.0 && !self.app_sessions.is_empty() {
            let sl_left = px + 68.0;
            let sl_right = px + pw - 74.0;
            if x >= sl_left && x <= sl_right {
                let vis_idx = ((y - (py + 206.0)) / 54.0) as usize;
                let idx = self.app_scroll + vis_idx;
                if let Some(sess) = self.app_sessions.get_mut(idx) {
                    let next_pct = (sess.volume_pct as i16 + (delta_step as i16) * 5).clamp(0, 100) as u8;
                    if next_pct != sess.volume_pct || sess.muted != (next_pct == 0) {
                        sess.volume_pct = next_pct;
                        sess.muted = next_pct == 0;
                        let pid = sess.pid;
                        let _ = set_app_session_volume(pid, next_pct);
                        return true;
                    }
                }
                return false;
            }
            let max_scroll = self.app_sessions.len().saturating_sub(4);
            let next = if delta_step > 0 {
                self.app_scroll.saturating_sub(1)
            } else {
                (self.app_scroll + 1).min(max_scroll)
            };
            if next != self.app_scroll {
                self.app_scroll = next;
                return true;
            }
        }
        false
    }

    /// Updates hover feedback and drags volume sliders smoothly.
    /// Returns `(needs_redraw, new_volume_pct_if_changed)`.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> (bool, Option<u8>) {
        let mut dirty = false;
        let mut vol_changed = None;
        if self.dragging_volume && self.open && self.tab == NotchTab::Audio {
            let pct = self.apply_volume_x(x);
            vol_changed = Some(pct);
            dirty = true;
        } else if let Some(pid) = self.dragging_app_pid {
            if self.open && self.tab == NotchTab::Audio {
                if self.apply_app_volume_x(pid, x) {
                    dirty = true;
                }
            } else {
                self.dragging_app_pid = None;
            }
        } else if !self.open {
            self.dragging_volume = false;
            self.dragging_app_pid = None;
        }

        let mut next_tab = None;
        let mut next_out_hdr = false;
        let mut next_reset = false;
        let mut next_dev = None;
        let mut next_app = None;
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
                            if x >= px + 22.0 && x <= px + pw - 22.0 && y >= py + 130.0 && y <= py + 170.0 {
                                next_out_hdr = true;
                            } else if self.output_dropdown_open {
                                if y >= py + 186.0 && x >= px + 26.0 && x <= px + pw - 32.0 {
                                    let vis_i = ((y - (py + 186.0)) / 58.0) as usize;
                                    let row_y = py + 186.0 + vis_i as f32 * 58.0;
                                    let idx = self.output_scroll + vis_i;
                                    if vis_i < 4 && idx < self.audio_devices.len() && y <= row_y + 52.0 {
                                        next_dev = Some(idx);
                                    }
                                }
                            } else {
                                if x >= px + pw - 106.0 && x <= px + pw - 22.0 && y >= py + 178.0 && y <= py + 200.0 {
                                    next_reset = true;
                                } else if y >= py + 206.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                                    let vis_i = ((y - (py + 206.0)) / 54.0) as usize;
                                    let row_y = py + 206.0 + vis_i as f32 * 54.0;
                                    let idx = self.app_scroll + vis_i;
                                    if vis_i < 4 && idx < self.app_sessions.len() && y <= row_y + 48.0 {
                                        next_app = Some(idx);
                                    }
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
            || next_out_hdr != self.hovered_output_header
            || next_reset != self.hovered_reset_apps
            || next_dev != self.hovered_device
            || next_app != self.hovered_app
            || next_btn != self.hovered_btn
            || next_power != self.hovered_power
        {
            self.hovered_tab = next_tab;
            self.hovered_output_header = next_out_hdr;
            self.hovered_reset_apps = next_reset;
            self.hovered_device = next_dev;
            self.hovered_app = next_app;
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
                // Master Volume slider (y in py+84..py+122)
                if y >= py + 84.0 && y <= py + 122.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                    self.dragging_volume = true;
                    let pct = self.apply_volume_x(x);
                    return NotchAction::VolumeChanged(pct);
                }
                // Active Output Dropdown Pill (y in py+130..py+170)
                if y >= py + 130.0 && y <= py + 170.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                    self.output_dropdown_open = !self.output_dropdown_open;
                    if self.output_dropdown_open {
                        self.audio_devices = list_output_devices();
                        self.output_scroll = 0;
                    }
                    return NotchAction::Consumed;
                }
                if self.output_dropdown_open {
                    // Expanded Scrollable Output Device List (up to 4 visible rows starting at py+186)
                    if y >= py + 186.0 && y <= py + 422.0 && x >= px + 26.0 && x <= px + pw - 26.0 {
                        let vis_i = ((y - (py + 186.0)) / 58.0) as usize;
                        let idx = self.output_scroll + vis_i;
                        if vis_i < 4 {
                            if let Some(dev) = self.audio_devices.get(idx).cloned() {
                                let _ = set_default_output_device(&dev.id);
                                self.output_dropdown_open = false;
                                self.refresh_audio();
                            }
                        }
                    } else {
                        self.output_dropdown_open = false;
                    }
                    return NotchAction::Consumed;
                }
                // `RESET 100%` button (top-right of Per-App Mixer header)
                if x >= px + pw - 106.0 && x <= px + pw - 22.0 && y >= py + 178.0 && y <= py + 200.0 {
                    let _ = reset_all_app_volumes();
                    for sess in &mut self.app_sessions {
                        sess.volume_pct = 100;
                        sess.muted = false;
                    }
                    return NotchAction::Consumed;
                }
                // Per-App Active Volume Mixer rows (starting at py+206, stride 54)
                if y >= py + 206.0 && y <= py + 426.0 && x >= px + 22.0 && x <= px + pw - 22.0 {
                    let vis_i = ((y - (py + 206.0)) / 54.0) as usize;
                    let idx = self.app_scroll + vis_i;
                    if vis_i < 4 {
                        if let Some(pid) = self.app_sessions.get(idx).map(|s| s.pid) {
                            // Clicking left icon circle toggles mute for this app
                            if x <= px + 64.0 {
                                let next_mute = toggle_app_session_mute(pid);
                                if let Some(sess) = self.app_sessions.get_mut(idx) {
                                    sess.muted = next_mute.unwrap_or(!sess.muted);
                                }
                            } else if x >= px + 66.0 && x <= px + pw - 68.0 {
                                // Clicking or dragging inline slider sets per-app volume
                                self.dragging_app_pid = Some(pid);
                                let _ = self.apply_app_volume_x(pid, x);
                            }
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
            let Ok(green) = dc.CreateSolidColorBrush(&hex_color(COLOR_WHATSAPP_GREEN, alpha), None) else { return };
            let Ok(_red_glow) = dc.CreateSolidColorBrush(&hex_color(COLOR_NOTHING_RED, 0.30 * alpha), None) else { return };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px, top: py, right: px + pw, bottom: py + ph },
                radiusX: 28.0,
                radiusY: 28.0,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &border, 1.2, None);

            // 4-Tab Strip
            let tab_rect = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: px + 18.0, top: py + 16.0, right: px + pw - 18.0, bottom: py + 52.0 },
                radiusX: 18.0,
                radiusY: 18.0,
            };
            dc.FillRoundedRectangle(&tab_rect, &tab_bg);

            if let Ok(tfmt) = fonts.format(FONT_MONO, 10.5, true, true) {
                let labels = [
                    (NotchTab::Music, tr(self.lang, "MUSIK", "MUSIC")),
                    (NotchTab::Audio, "AUDIO"),
                    (NotchTab::Timer, "TIMER"),
                    (NotchTab::Recorder, tr(self.lang, "TANGKAP", "CAPTURE")),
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
                        let h: Vec<u16> = tr(
                            self.lang,
                            "VOLUME UTAMA  ·  MASTER",
                            "MASTER VOLUME",
                        )
                        .encode_utf16()
                        .collect();
                        ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 58.0, right: px + pw - 96.0, bottom: py + 82.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(nfmt) = fonts.format(FONT_NDOT, 18.0, true, false) {
                        let _ = nfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = nfmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                        let pv: Vec<u16> = format!("{}%", self.volume_pct).encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &pv, &nfmt, &D2D_RECT_F { left: px + pw - 96.0, top: py + 58.0, right: px + pw - 24.0, bottom: py + 82.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }

                    // Thick Nothing White Master Volume Slider (py+86..py+118)
                    let sl_w = pw - 44.0;
                    let sl_tr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 22.0, top: py + 86.0, right: px + pw - 22.0, bottom: py + 118.0 },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    dc.FillRoundedRectangle(&sl_tr, &tab_bg);
                    let _ = svgs.draw_icon_alpha(dc, "volume_high", px + 34.0, py + 94.0, 16.0, "#FFFFFF", alpha);
                    if self.volume_pct > 0 {
                        let fill_w = ((self.volume_pct as f32 / 100.0).clamp(0.0, 1.0)) * sl_w;
                        let clip_r = D2D_RECT_F {
                            left: px + 22.0,
                            top: py + 86.0,
                            right: px + 22.0 + fill_w,
                            bottom: py + 118.0,
                        };
                        dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        let sl_fg = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + 22.0, top: py + 86.0, right: px + 22.0 + fill_w.max(32.0), bottom: py + 118.0 },
                            radiusX: 16.0,
                            radiusY: 16.0,
                        };
                        dc.FillRoundedRectangle(&sl_fg, &white);
                        let _ = svgs.draw_icon_alpha(dc, "volume_high", px + 34.0, py + 94.0, 16.0, "#000000", alpha);
                        dc.PopAxisAlignedClip();
                    }

                    // Active Output Dropdown Selector Pill (supports 1..10+ devices cleanly)
                    let active_dev = self
                        .audio_devices
                        .iter()
                        .find(|d| d.is_default)
                        .or_else(|| self.audio_devices.first());
                    let out_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + 22.0, top: py + 130.0, right: px + pw - 22.0, bottom: py + 170.0 },
                        radiusX: 16.0,
                        radiusY: 16.0,
                    };
                    let out_hov = self.hovered_output_header || self.output_dropdown_open;
                    dc.FillRoundedRectangle(&out_rr, if self.output_dropdown_open { &white } else if out_hov { &hover_bg } else { &tab_bg });
                    dc.DrawRoundedRectangle(&out_rr, if self.output_dropdown_open { &red } else if out_hov { &hover_border } else { &border }, if self.output_dropdown_open { 1.5 } else { 1.0 }, None);

                    let oicx = px + 44.0;
                    let oicy = py + 150.0;
                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: oicx, y: oicy }, radiusX: 14.0, radiusY: 14.0 }, if self.output_dropdown_open { &black } else { &circ_dark });
                    let active_ico = active_dev.map(|d| d.icon_svg).unwrap_or("speaker");
                    let _ = svgs.draw_icon_alpha(dc, active_ico, oicx - 7.5, oicy - 7.5, 15.0, "#FFFFFF", alpha);

                    let name_fmt = fonts.format(FONT_SANS, 12.0, true, false).ok();
                    let sub_fmt = fonts.format(FONT_MONO, 9.0, true, false).ok();
                    let tag_fmt = fonts.format(FONT_MONO, 9.0, true, true).ok();
                    if let Some(ref fmt) = name_fmt {
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let dev_lbl = active_dev.map(|d| d.name.as_str()).unwrap_or("Audio Output");
                        let nu: Vec<u16> = dev_lbl.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: px + 66.0, top: py + 135.0, right: px + pw - 122.0, bottom: py + 153.0 }, if self.output_dropdown_open { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Some(ref fmt) = sub_fmt {
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let sub_txt = tr(self.lang, "OUTPUT AKTIF · KLIK GANTI", "ACTIVE OUTPUT · CLICK TO SWITCH");
                        let su: Vec<u16> = sub_txt.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: px + 66.0, top: py + 152.0, right: px + pw - 122.0, bottom: py + 166.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let cnt_badge = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: px + pw - 114.0, top: py + 138.0, right: px + pw - 30.0, bottom: py + 162.0 },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    };
                    dc.FillRoundedRectangle(&cnt_badge, if self.output_dropdown_open { &red } else { &circ_dark });
                    if let Some(ref fmt) = tag_fmt {
                        let arrow = if self.output_dropdown_open { "▴" } else { "▾" };
                        let btxt = format!("{} OUTPUT {}", self.audio_devices.len().max(1), arrow);
                        let bu: Vec<u16> = btxt.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &bu, fmt, &cnt_badge.rect, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }

                    if self.output_dropdown_open {
                        // Scrollable Output Device Drawer (up to 4 visible rows, supports unlimited outputs)
                        let drawer = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + 22.0, top: py + 178.0, right: px + pw - 22.0, bottom: py + 426.0 },
                            radiusX: 18.0,
                            radiusY: 18.0,
                        };
                        dc.FillRoundedRectangle(&drawer, &tab_bg);
                        dc.DrawRoundedRectangle(&drawer, &border, 1.0, None);

                        let has_scroll = self.audio_devices.len() > 4;
                        let right_pad = if has_scroll { 36.0 } else { 28.0 };
                        for (vis_i, dev) in self.audio_devices.iter().skip(self.output_scroll).take(4).enumerate() {
                            let idx = self.output_scroll + vis_i;
                            let ry = py + 186.0 + vis_i as f32 * 58.0;
                            let hovered = self.hovered_device == Some(idx);
                            let dr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: px + 28.0, top: ry, right: px + pw - right_pad, bottom: ry + 52.0 },
                                radiusX: 14.0,
                                radiusY: 14.0,
                            };
                            dc.FillRoundedRectangle(&dr, if dev.is_default { &white } else if hovered { &hover_bg } else { &circ_dark });
                            dc.DrawRoundedRectangle(&dr, if dev.is_default { &red } else if hovered { &hover_border } else { &border }, if dev.is_default { 1.4 } else { 0.9 }, None);

                            let icx = px + 52.0;
                            let icy = ry + 26.0;
                            dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 15.0, radiusY: 15.0 }, if dev.is_default { &black } else { &tab_bg });
                            let _ = svgs.draw_icon_alpha(dc, dev.icon_svg, icx - 8.0, icy - 8.0, 16.0, "#FFFFFF", alpha);

                            if let Some(ref fmt) = name_fmt {
                                let nu: Vec<u16> = dev.name.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 8.0, right: px + pw - right_pad - 66.0, bottom: ry + 27.0 }, if dev.is_default { &black } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                            }
                            if let Some(ref fmt) = sub_fmt {
                                let sub = match dev.icon_svg {
                                    "headphones" => "HEADSET / AUDIO PORT",
                                    "bluetooth" => "BLUETOOTH AUDIO",
                                    "monitor_audio" => "DISPLAY / HDMI AUDIO",
                                    _ => "SPEAKER / LINE OUT",
                                };
                                let su: Vec<u16> = sub.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(dc, &su, fmt, &D2D_RECT_F { left: px + 76.0, top: ry + 28.0, right: px + pw - right_pad - 66.0, bottom: ry + 45.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                            }
                            if dev.is_default {
                                let ap = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F { left: px + pw - right_pad - 58.0, top: ry + 14.0, right: px + pw - right_pad - 8.0, bottom: ry + 38.0 },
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
                        if has_scroll {
                            let track_top = py + 188.0;
                            let track_h = 226.0;
                            let max_s = self.audio_devices.len().saturating_sub(4).max(1) as f32;
                            let thumb_h = (track_h * (4.0 / self.audio_devices.len() as f32)).max(36.0);
                            let thumb_y = track_top + (self.output_scroll as f32 / max_s) * (track_h - thumb_h);
                            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: px + pw - 31.0, top: track_top, right: px + pw - 27.0, bottom: track_top + track_h }, radiusX: 2.0, radiusY: 2.0 }, &dim);
                            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: px + pw - 31.0, top: thumb_y, right: px + pw - 27.0, bottom: thumb_y + thumb_h }, radiusX: 2.0, radiusY: 2.0 }, &red);
                        }
                    } else {
                        // Per-App Active Volume Mixer Header + RESET 100% pill
                        if let Ok(hfmt) = fonts.format(FONT_MONO, 9.5, true, false) {
                            let _ = hfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                            let lbl = if self.lang == Language::En {
                                format!("PER-APP ACTIVE VOLUME  ({})", self.app_sessions.len())
                            } else {
                                format!("VOLUME PER APLIKASI AKTIF  ({})", self.app_sessions.len())
                            };
                            let hu: Vec<u16> = lbl.encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &hu, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 178.0, right: px + pw - 114.0, bottom: py + 200.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                        let reset_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: px + pw - 104.0, top: py + 179.0, right: px + pw - 22.0, bottom: py + 199.0 },
                            radiusX: 10.0,
                            radiusY: 10.0,
                        };
                        dc.FillRoundedRectangle(&reset_rr, if self.hovered_reset_apps { &white } else { &tab_bg });
                        dc.DrawRoundedRectangle(&reset_rr, if self.hovered_reset_apps { &red } else { &border }, 0.9, None);
                        if let Some(ref fmt) = tag_fmt {
                            let ru: Vec<u16> = "RESET 100%".encode_utf16().collect();
                            ID2D1RenderTarget::DrawText(dc, &ru, fmt, &reset_rr.rect, if self.hovered_reset_apps { &black } else { &muted }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }

                        if self.app_sessions.is_empty() {
                            let empty_rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: px + 22.0, top: py + 208.0, right: px + pw - 22.0, bottom: py + 292.0 },
                                radiusX: 18.0,
                                radiusY: 18.0,
                            };
                            dc.FillRoundedRectangle(&empty_rr, &tab_bg);
                            dc.DrawRoundedRectangle(&empty_rr, &border, 0.9, None);
                            if let Ok(efmt) = fonts.format(FONT_MONO, 10.0, false, true) {
                                let msg = tr(
                                    self.lang,
                                    "BELUM ADA APLIKASI MEMUTAR AUDIO",
                                    "NO APPS PLAYING AUDIO RIGHT NOW",
                                );
                                let eu: Vec<u16> = msg.encode_utf16().collect();
                                ID2D1RenderTarget::DrawText(dc, &eu, &efmt, &empty_rr.rect, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                            }
                        } else {
                            let has_scroll = self.app_sessions.len() > 4;
                            let right_pad = if has_scroll { 32.0 } else { 22.0 };
                            let pct_fmt = fonts.format(FONT_MONO, 10.5, true, false).ok();
                            if let Some(ref pf) = pct_fmt {
                                let _ = pf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                                let _ = pf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                            }

                            for (vis_i, sess) in self.app_sessions.iter().skip(self.app_scroll).take(4).enumerate() {
                                let idx = self.app_scroll + vis_i;
                                let ry = py + 206.0 + vis_i as f32 * 54.0;
                                let hovered = self.hovered_app == Some(idx) || self.dragging_app_pid == Some(sess.pid);
                                let row_rr = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F { left: px + 22.0, top: ry, right: px + pw - right_pad, bottom: ry + 48.0 },
                                    radiusX: 15.0,
                                    radiusY: 15.0,
                                };
                                dc.FillRoundedRectangle(&row_rr, if hovered { &hover_bg } else { &tab_bg });
                                dc.DrawRoundedRectangle(&row_rr, if hovered { &hover_border } else { &border }, if hovered { 1.1 } else { 0.85 }, None);

                                // App Icon Circle (1-click mute toggle -> turns Nothing Red when muted)
                                let icx = px + 44.0;
                                let icy = ry + 24.0;
                                dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: icx, y: icy }, radiusX: 14.0, radiusY: 14.0 }, if sess.muted { &red } else { &circ_dark });
                                let _ = svgs.draw_icon_alpha(dc, sess.icon_svg, icx - 8.0, icy - 8.0, 16.0, "#FFFFFF", alpha);

                                // Live active green indicator dot
                                let name_x = if sess.active && !sess.muted {
                                    dc.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: px + 71.0, y: ry + 14.0 }, radiusX: 3.0, radiusY: 3.0 }, &green);
                                    px + 79.0
                                } else {
                                    px + 68.0
                                };
                                if let Some(ref fmt) = name_fmt {
                                    let nu: Vec<u16> = sess.name.encode_utf16().collect();
                                    ID2D1RenderTarget::DrawText(dc, &nu, fmt, &D2D_RECT_F { left: name_x, top: ry + 5.0, right: px + pw - right_pad - 58.0, bottom: ry + 23.0 }, if sess.muted { &muted } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                                }

                                // Inline per-app volume slider (px+68 .. px+pw-right_pad-54)
                                let sl_l = px + 68.0;
                                let sl_r = px + pw - right_pad - 54.0;
                                let sl_track_w = (sl_r - sl_l).max(60.0);
                                let tr_rr = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F { left: sl_l, top: ry + 28.0, right: sl_r, bottom: ry + 39.0 },
                                    radiusX: 5.5,
                                    radiusY: 5.5,
                                };
                                dc.FillRoundedRectangle(&tr_rr, &circ_dark);
                                if !sess.muted && sess.volume_pct > 0 {
                                    let fw = (sess.volume_pct as f32 / 100.0).clamp(0.0, 1.0) * sl_track_w;
                                    let fg_rr = D2D1_ROUNDED_RECT {
                                        rect: D2D_RECT_F { left: sl_l, top: ry + 28.0, right: sl_l + fw.max(11.0), bottom: ry + 39.0 },
                                        radiusX: 5.5,
                                        radiusY: 5.5,
                                    };
                                    dc.FillRoundedRectangle(&fg_rr, &white);
                                }

                                if let Some(ref pf) = pct_fmt {
                                    let pstr = if sess.muted {
                                        "MUTE".to_string()
                                    } else {
                                        format!("{}%", sess.volume_pct)
                                    };
                                    let pu: Vec<u16> = pstr.encode_utf16().collect();
                                    ID2D1RenderTarget::DrawText(dc, &pu, pf, &D2D_RECT_F { left: sl_r + 4.0, top: ry + 12.0, right: px + pw - right_pad - 8.0, bottom: ry + 36.0 }, if sess.muted { &red } else { &white }, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                                }
                            }
                            if has_scroll {
                                let track_top = py + 208.0;
                                let track_h = 208.0;
                                let max_s = self.app_sessions.len().saturating_sub(4).max(1) as f32;
                                let thumb_h = (track_h * (4.0 / self.app_sessions.len() as f32)).max(36.0);
                                let thumb_y = track_top + (self.app_scroll as f32 / max_s) * (track_h - thumb_h);
                                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: px + pw - 26.0, top: track_top, right: px + pw - 22.0, bottom: track_top + track_h }, radiusX: 2.0, radiusY: 2.0 }, &dim);
                                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: px + pw - 26.0, top: thumb_y, right: px + pw - 22.0, bottom: thumb_y + thumb_h }, radiusX: 2.0, radiusY: 2.0 }, &red);
                            }
                        }
                    }
                }
                NotchTab::Music => {
                    let disp_font = FontPalette::display_font(self.font_mode);
                    if let Ok(sfmt) = fonts.format(disp_font, 22.0, false, false) {
                        let _ = sfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let s: Vec<u16> = self.track_title.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &s, &sfmt, &D2D_RECT_F { left: px + 24.0, top: py + 66.0, right: px + pw - 24.0, bottom: py + 98.0 }, &white, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if let Ok(mfmt) = fonts.format(FONT_MONO, 10.5, true, false) {
                        let _ = mfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let status = if self.playing { "DIPUTAR" } else { "DIJEDA" };
                        let sub_str = format!("{}  ·  {}", self.track_artist.to_uppercase(), status);
                        let sub: Vec<u16> = sub_str.encode_utf16().collect();
                        ID2D1RenderTarget::DrawText(dc, &sub, &mfmt, &D2D_RECT_F { left: px + 24.0, top: py + 100.0, right: px + pw - 24.0, bottom: py + 118.0 }, &muted, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let active_col = if self.playing {
                        ((self.eq_phase * 2.2) as usize) % 22
                    } else {
                        11
                    };
                    for ci in 0..22 {
                        let col_h = eq_column_height(ci, self.eq_phase, self.playing);
                        for ri in 0..col_h {
                            let b = if ci == active_col {
                                &red
                            } else if self.playing {
                                &white
                            } else {
                                &dim
                            };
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
                            tr(self.lang, "●  JEDA TIMER FOKUS", "●  PAUSE FOCUS TIMER")
                        } else {
                            tr(self.lang, "▶  MULAI TIMER FOKUS", "▶  START FOCUS TIMER")
                        };
                        let cu: Vec<u16> = lbl.encode_utf16().collect();
                        let fg = if !self.timer_running && btn_hovered { &black } else { &white };
                        ID2D1RenderTarget::DrawText(dc, &cu, &cfmt, &act_rr.rect, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                NotchTab::Recorder => {
                    if let Ok(hfmt) = fonts.format(FONT_MONO, 10.0, true, false) {
                        let h: Vec<u16> = tr(
                            self.lang,
                            "TANGKAP & REKAM LAYAR  ·  SNIPPING TOOL EDITOR",
                            "CAPTURE & RECORD SCREEN  ·  SNIPPING TOOL EDITOR",
                        )
                        .encode_utf16()
                        .collect();
                        ID2D1RenderTarget::DrawText(dc, &h, &hfmt, &D2D_RECT_F { left: px + 24.0, top: py + 66.0, right: px + pw - 24.0, bottom: py + 84.0 }, &red, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let card_rects = self.recorder_card_rects();
                    let cards = [
                        (0u8, "camera", "SCREENSHOT", tr(self.lang, "Editor Snipping Tool", "Snipping Tool Editor"), false),
                        (1u8, "video", tr(self.lang, "REKAM LAYAR", "SCREEN RECORD"), tr(self.lang, "Rekam Video (Win+Alt+R)", "Record Video (Win+Alt+R)"), true),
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

            // Bottom Footer across ALL tabs:
            // Left: subtle transparent build release label (or red 2-click confirm hint when armed)
            // Right: 3 compact circular power buttons (Sleep · Restart · Shutdown)
            let sep_y = py + ph - 54.0;
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: px + 22.0,
                    top: sep_y,
                    right: px + pw - 22.0,
                    bottom: sep_y + 1.0,
                },
                &dim,
            );

            let Ok(build_brush) = dc.CreateSolidColorBrush(&hex_color(0xFFFFFF, 0.30 * alpha), None) else { return };
            if let Ok(bfmt) = fonts.format(FONT_MONO, 9.0, false, false) {
                let _ = bfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = bfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let (footer_txt, is_confirm) = match self.pending_power {
                    Some(PowerAction::Sleep) => ("KLIK LAGI UNTUK SLEEP", true),
                    Some(PowerAction::Restart) => ("KLIK LAGI UNTUK RESTART", true),
                    Some(PowerAction::Shutdown) => ("KLIK LAGI UNTUK MATIKAN PC", true),
                    None => (concat!("NOTHING OS v", env!("CARGO_PKG_VERSION"), " · RELEASE BUILD"), false),
                };
                let fu: Vec<u16> = footer_txt.encode_utf16().collect();
                ID2D1RenderTarget::DrawText(
                    dc,
                    &fu,
                    &bfmt,
                    &D2D_RECT_F {
                        left: px + 24.0,
                        top: py + ph - 44.0,
                        right: px + pw - 134.0,
                        bottom: py + ph - 16.0,
                    },
                    if is_confirm { &red } else { &build_brush },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let y_shift = py - self.panel_rect().1;
            for (pa, (bx, by, bw, bh)) in self.power_button_rects() {
                let by = by + y_shift;
                let ico = match pa {
                    PowerAction::Sleep => "moon",
                    PowerAction::Restart => "rotate_cw",
                    PowerAction::Shutdown => "power",
                };
                let pr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: by,
                        right: bx + bw,
                        bottom: by + bh,
                    },
                    radiusX: bw * 0.5,
                    radiusY: bh * 0.5,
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
                dc.DrawRoundedRectangle(&pr, stroke, if armed { 1.5 } else { 0.9 }, None);

                let icx = bx + bw * 0.5;
                let icy = by + bh * 0.5;
                let tint = if armed {
                    "#FFFFFF"
                } else if is_shutdown {
                    "#D71921"
                } else {
                    "#FFFFFF"
                };
                let _ = svgs.draw_icon_alpha(dc, ico, icx - 6.5, icy - 6.5, 13.0, tint, alpha);
            }
        }
    }
}

pub fn eq_column_height(col_idx: usize, phase: f32, playing: bool) -> usize {
    if !playing {
        return 1;
    }
    let x = col_idx as f32;
    let w1 = (phase * 1.15 + x * 0.58).sin();
    let w2 = (phase * 1.95 - x * 0.37).cos() * 0.55;
    let w3 = (phase * 0.65 + x * 1.12).sin() * 0.35;
    let norm = ((w1 + w2 + w3) / 1.9 * 0.5 + 0.5).clamp(0.0, 1.0);
    1 + (norm * 4.2).round() as usize
}

fn spawn_media_watcher() -> Receiver<MediaNowPlaying> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("nothing-os-media-watcher".to_string())
        .spawn(move || {
            let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let mut last: Option<MediaNowPlaying> = None;
            loop {
                if let Some(cur) = query_gsmtc_now_playing() {
                    if last.as_ref() != Some(&cur) {
                        if tx.send(cur.clone()).is_err() {
                            break;
                        }
                        last = Some(cur);
                    }
                }
                thread::sleep(Duration::from_millis(1200));
            }
            if com_ok {
                unsafe { CoUninitialize() };
            }
        });
    rx
}

fn query_gsmtc_now_playing() -> Option<MediaNowPlaying> {
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()?
        .get()
        .ok()?;
    let session = mgr.GetCurrentSession().ok()?;
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = props.Title().map(|h| h.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
    let playing = session
        .GetPlaybackInfo()
        .and_then(|pi| pi.PlaybackStatus())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);
    Some(MediaNowPlaying {
        title,
        artist,
        playing,
    })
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
        let rects = notch.power_button_rects();
        let center = |r: (f32, f32, f32, f32)| (r.0 + r.2 * 0.5, r.1 + r.3 * 0.5);
        let (sleep_x, sleep_y) = center(rects[0].1);
        let (restart_x, restart_y) = center(rects[1].1);
        let (shutdown_x, shutdown_y) = center(rects[2].1);

        // 1st click arms Sleep without firing
        assert_eq!(notch.hit_test_click(sleep_x, sleep_y), NotchAction::Consumed);
        assert_eq!(notch.pending_power, Some(PowerAction::Sleep));

        // Clicking a different button switches confirmation instead of firing
        assert_eq!(notch.hit_test_click(restart_x, restart_y), NotchAction::Consumed);
        assert_eq!(notch.pending_power, Some(PowerAction::Restart));

        // Auto-cancels after 4s timeout
        notch.step(4.5);
        assert_eq!(notch.pending_power, None);

        // 2 consecutive clicks on Shutdown fires Power(Shutdown)
        assert_eq!(notch.hit_test_click(shutdown_x, shutdown_y), NotchAction::Consumed);
        assert_eq!(
            notch.hit_test_click(shutdown_x, shutdown_y),
            NotchAction::Power(PowerAction::Shutdown)
        );
        assert_eq!(notch.pending_power, None);
    }

    #[test]
    fn music_equalizer_animates_and_tracks_live_media_state() {
        let mut notch = NotchPopover::new(1920);
        notch.open = true;
        notch.tab = NotchTab::Music;
        assert!(notch.apply_media_state(MediaNowPlaying {
            title: "Midnight City".into(),
            artist: "M83".into(),
            playing: true,
        }));
        assert_eq!(notch.track_title, "Midnight City");
        assert_eq!(notch.track_artist, "M83");
        assert!(notch.playing);

        let before: Vec<usize> = (0..22).map(|i| eq_column_height(i, notch.eq_phase, true)).collect();
        notch.step(0.35);
        let after: Vec<usize> = (0..22).map(|i| eq_column_height(i, notch.eq_phase, true)).collect();
        assert_ne!(before, after);
        assert_eq!(eq_column_height(5, notch.eq_phase, false), 1);
    }

    #[test]
    fn notch_audio_dropdown_scrolls_many_outputs_and_per_app_mixer_controls() {
        let mut notch = NotchPopover::new(1920);
        notch.open = true;
        notch.tab = NotchTab::Audio;
        notch.audio_devices = (0..6)
            .map(|i| AudioDevice {
                id: format!("dev-{i}"),
                name: format!("Output Device {i}"),
                short_name: format!("OUT {i}"),
                icon_svg: "headphones",
                is_default: i == 0,
            })
            .collect();
        notch.app_sessions = vec![AppAudioSession {
            pid: 999_999,
            name: "Spotify".to_string(),
            icon_svg: "spotify",
            volume_pct: 80,
            muted: false,
            active: true,
        }];

        let (px, py, pw, _) = notch.panel_rect();
        // Click output header pill -> opens scrollable multi-output dropdown
        assert_eq!(notch.hit_test_click(px + 120.0, py + 150.0), NotchAction::Consumed);
        assert!(notch.output_dropdown_open);
        // Populate 6 outputs after dropdown refresh so scroll behavior is deterministic on any PC
        notch.audio_devices = (0..6)
            .map(|i| AudioDevice {
                id: format!("dev-{i}"),
                name: format!("Output Device {i}"),
                short_name: format!("OUT {i}"),
                icon_svg: "headphones",
                is_default: i == 0,
            })
            .collect();
        assert!(notch.on_mouse_wheel(px + 120.0, py + 240.0, -1));
        assert_eq!(notch.output_scroll, 1);
        assert!(notch.on_mouse_wheel(px + 120.0, py + 240.0, 1));
        assert_eq!(notch.output_scroll, 0);

        // Close dropdown -> interact with per-app mixer slider via wheel & reset
        notch.output_dropdown_open = false;
        assert!(notch.on_mouse_wheel(px + 150.0, py + 225.0, -1));
        assert_eq!(notch.app_sessions[0].volume_pct, 75);
        assert_eq!(notch.hit_test_click(px + pw - 60.0, py + 188.0), NotchAction::Consumed);
        assert_eq!(notch.app_sessions[0].volume_pct, 100);
        assert!(!notch.app_sessions[0].muted);
    }
}
