//! Dedicated `THREAD_PRIORITY_TIME_CRITICAL` `WH_KEYBOARD_LL` thread with zero-blocking hook dispatch.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_HOME, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_OEM_1, VK_OEM_2, VK_OEM_3,
    VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
    VK_OEM_PLUS, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    OpenSpotlight,
    OpenAppLibrary,
    OpenCustomize,
    DemoWhatsApp,
    GamingReplyToggle,
    AltTabNext,
    AltTabPrev,
    AltTabCommit,
    AltTabCloseSelected,
    LockScreen,
    ToggleControlCenter,
    HideActiveApp,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    SnapWindowLeft,
    SnapWindowRight,
    SnapWindowUp,
    SnapWindowDown,
    MoveWindowPrevMonitor,
    MoveWindowNextMonitor,
    EmergencyRestoreExplorer,
    Quit,
    KeyChar(char),
    KeyBackspace,
    KeyDelete,
    KeySelectAll,
    KeyCopy,
    KeyPaste,
    KeyUndo,
    KeySave,
    KeyEnter,
    KeyEscape,
    KeyUp,
    KeyDown,
    KeyLeft,
    KeyRight,
    KeyHome,
    KeyEnd,
}

static HOOK_TX: OnceLock<Mutex<Option<Sender<HotkeyEvent>>>> = OnceLock::new();
static CAPTURE_TEXT: AtomicBool = AtomicBool::new(false);
static CAPTURE_ESCAPE: AtomicBool = AtomicBool::new(false);
static GAME_PASSTHROUGH: AtomicBool = AtomicBool::new(false);
static ALT_TAB_ACTIVE: AtomicBool = AtomicBool::new(false);
static WIN_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_COMBO_USED: AtomicBool = AtomicBool::new(false);
static HOOK_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_HOOK_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    HOOK_EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis() as u64
}

fn tx_slot() -> &'static Mutex<Option<Sender<HotkeyEvent>>> {
    HOOK_TX.get_or_init(|| Mutex::new(None))
}

/// Pure `Alt+Tab` state-machine classifier (zero Win32 calls, unit-testable).
/// Returns `Some((event, should_consume_key))`.
pub fn classify_alt_tab_key(
    vk: u32,
    is_down: bool,
    is_up: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    _game_passthrough: bool,
    alt_tab_active: &mut bool,
) -> Option<(HotkeyEvent, bool)> {
    if is_down && vk == VK_TAB.0 as u32 && alt && !ctrl {
        *alt_tab_active = true;
        let ev = if shift {
            HotkeyEvent::AltTabPrev
        } else {
            HotkeyEvent::AltTabNext
        };
        return Some((ev, true));
    }

    if *alt_tab_active {
        if is_up
            && (vk == VK_MENU.0 as u32
                || vk == VK_LMENU.0 as u32
                || vk == VK_RMENU.0 as u32)
        {
            *alt_tab_active = false;
            return Some((HotkeyEvent::AltTabCommit, false));
        }
        if is_down && vk == b'Q' as u32 {
            return Some((HotkeyEvent::AltTabCloseSelected, true));
        }
        if is_down && vk == VK_RETURN.0 as u32 {
            *alt_tab_active = false;
            return Some((HotkeyEvent::AltTabCommit, true));
        }
        if is_down && vk == VK_ESCAPE.0 as u32 {
            *alt_tab_active = false;
            return Some((HotkeyEvent::KeyEscape, true));
        }
    }

    None
}

/// Pure hotkey & text-capture classifier (zero Win32 calls, unit-testable).
pub fn classify_key(
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    capture_text: bool,
) -> Option<HotkeyEvent> {
    classify_key_with_caps(vk, ctrl, alt, shift, false, capture_text)
}

/// Pure hotkey & text-capture classifier with explicit `caps_lock` state.
pub fn classify_key_with_caps(
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    caps_lock: bool,
    capture_text: bool,
) -> Option<HotkeyEvent> {
    if ctrl && alt && shift {
        return match vk {
            x if x == b'R' as u32 => Some(HotkeyEvent::EmergencyRestoreExplorer),
            x if x == VK_LEFT.0 as u32 => Some(HotkeyEvent::MoveWindowPrevMonitor),
            x if x == VK_RIGHT.0 as u32 => Some(HotkeyEvent::MoveWindowNextMonitor),
            _ => None,
        };
    }
    if ctrl && alt && !shift {
        return match vk {
            x if x == b'L' as u32 => Some(HotkeyEvent::LockScreen),
            x if x == b'C' as u32 => Some(HotkeyEvent::ToggleControlCenter),
            x if x == b'H' as u32 => Some(HotkeyEvent::HideActiveApp),
            x if x == b'S' as u32 => Some(HotkeyEvent::OpenCustomize),
            x if x == b'A' as u32 => Some(HotkeyEvent::OpenAppLibrary),
            x if x == b'W' as u32 => Some(HotkeyEvent::DemoWhatsApp),
            x if x == b'Q' as u32 => Some(HotkeyEvent::Quit),
            x if x == VK_LEFT.0 as u32 => Some(HotkeyEvent::SnapWindowLeft),
            x if x == VK_RIGHT.0 as u32 => Some(HotkeyEvent::SnapWindowRight),
            x if x == VK_UP.0 as u32 || x == VK_RETURN.0 as u32 => Some(HotkeyEvent::SnapWindowUp),
            x if x == VK_DOWN.0 as u32 => Some(HotkeyEvent::SnapWindowDown),
            _ => None,
        };
    }
    if alt && !ctrl && !shift {
        if vk == VK_SPACE.0 as u32 {
            return Some(HotkeyEvent::OpenSpotlight);
        }
        if vk == b'R' as u32 {
            return Some(HotkeyEvent::GamingReplyToggle);
        }
    }

    if !capture_text {
        return None;
    }

    if ctrl && !alt && !shift {
        return match vk {
            x if x == b'A' as u32 => Some(HotkeyEvent::KeySelectAll),
            x if x == b'C' as u32 => Some(HotkeyEvent::KeyCopy),
            x if x == b'V' as u32 => Some(HotkeyEvent::KeyPaste),
            x if x == b'Z' as u32 => Some(HotkeyEvent::KeyUndo),
            x if x == b'S' as u32 => Some(HotkeyEvent::KeySave),
            _ => None,
        };
    }

    if ctrl || alt {
        return None;
    }

    if vk == VK_ESCAPE.0 as u32 {
        return Some(HotkeyEvent::KeyEscape);
    }
    if vk == VK_RETURN.0 as u32 {
        return Some(HotkeyEvent::KeyEnter);
    }
    if vk == VK_BACK.0 as u32 {
        return Some(HotkeyEvent::KeyBackspace);
    }
    if vk == VK_DELETE.0 as u32 {
        return Some(HotkeyEvent::KeyDelete);
    }
    if vk == VK_UP.0 as u32 {
        return Some(HotkeyEvent::KeyUp);
    }
    if vk == VK_DOWN.0 as u32 {
        return Some(HotkeyEvent::KeyDown);
    }
    if vk == VK_LEFT.0 as u32 {
        return Some(HotkeyEvent::KeyLeft);
    }
    if vk == VK_RIGHT.0 as u32 {
        return Some(HotkeyEvent::KeyRight);
    }
    if vk == VK_HOME.0 as u32 {
        return Some(HotkeyEvent::KeyHome);
    }
    if vk == VK_END.0 as u32 {
        return Some(HotkeyEvent::KeyEnd);
    }

    vk_to_ascii_char(vk, shift, caps_lock).map(HotkeyEvent::KeyChar)
}

fn vk_to_ascii_char(vk: u32, shift: bool, caps_lock: bool) -> Option<char> {
    match vk {
        x if x == VK_SPACE.0 as u32 => Some(' '),
        0x41..=0x5A => {
            let base = (vk as u8) as char;
            let upper = shift ^ caps_lock;
            Some(if upper {
                base
            } else {
                base.to_ascii_lowercase()
            })
        }
        0x30..=0x39 => {
            let shifted = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
            let idx = (vk - 0x30) as usize;
            Some(if shift {
                shifted[idx]
            } else {
                (vk as u8) as char
            })
        }
        x if x == VK_OEM_1.0 as u32 => Some(if shift { ':' } else { ';' }),
        x if x == VK_OEM_PLUS.0 as u32 => Some(if shift { '+' } else { '=' }),
        x if x == VK_OEM_COMMA.0 as u32 => Some(if shift { '<' } else { ',' }),
        x if x == VK_OEM_MINUS.0 as u32 => Some(if shift { '_' } else { '-' }),
        x if x == VK_OEM_PERIOD.0 as u32 => Some(if shift { '>' } else { '.' }),
        x if x == VK_OEM_2.0 as u32 => Some(if shift { '?' } else { '/' }),
        x if x == VK_OEM_3.0 as u32 => Some(if shift { '~' } else { '`' }),
        x if x == VK_OEM_4.0 as u32 => Some(if shift { '{' } else { '[' }),
        x if x == VK_OEM_5.0 as u32 => Some(if shift { '|' } else { '\\' }),
        x if x == VK_OEM_6.0 as u32 => Some(if shift { '}' } else { ']' }),
        x if x == VK_OEM_7.0 as u32 => Some(if shift { '"' } else { '\'' }),
        // Numpad digits & math operators
        0x60..=0x69 => Some(((vk - 0x60) as u8 + b'0') as char),
        0x6A => Some('*'),
        0x6B => Some('+'),
        0x6D => Some('-'),
        0x6E => Some('.'),
        0x6F => Some('/'),
        _ => None,
    }
}

/// Pure hardware volume-key classifier (zero Win32 calls, unit-testable).
/// Returns `Some(Some(event))` on key-down (emit + consume) and `Some(None)` on key-up
/// (consume silently so legacy Windows volume OSD never pops up on release).
pub fn classify_volume_key(vk: u16, is_down: bool, is_up: bool) -> Option<Option<HotkeyEvent>> {
    if vk != VK_VOLUME_UP.0 && vk != VK_VOLUME_DOWN.0 && vk != VK_VOLUME_MUTE.0 {
        return None;
    }
    if is_down {
        let ev = if vk == VK_VOLUME_UP.0 {
            HotkeyEvent::VolumeUp
        } else if vk == VK_VOLUME_DOWN.0 {
            HotkeyEvent::VolumeDown
        } else {
            HotkeyEvent::VolumeMute
        };
        Some(Some(ev))
    } else if is_up {
        Some(None)
    } else {
        None
    }
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        LAST_HOOK_MS.store(now_ms(), Ordering::Relaxed);
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let vk = kb.vkCode as u16;

        // Intercept hardware Volume keys (both key-down and key-up) to display Nothing LED
        // Dot-Matrix Volume OSD instead of legacy Windows volume popup!
        if let Some(opt_ev) = classify_volume_key(vk, is_down, is_up) {
            if let Some(ev) = opt_ev {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(ev);
                    }
                }
            }
            return LRESULT(1);
        }

        let game_pass = GAME_PASSTHROUGH.load(Ordering::Relaxed);

        // Intercept Alt+Tab cleanly on desktop (and pass 100% natively in fullscreen games).
        let ctrl = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
        let alt = (kb.flags.0 & LLKHF_ALTDOWN.0) != 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0;
        let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
        let mut alt_tab_state = ALT_TAB_ACTIVE.load(Ordering::SeqCst);
        if let Some((ev, consume)) = classify_alt_tab_key(
            kb.vkCode,
            is_down,
            is_up,
            ctrl,
            alt,
            shift,
            game_pass,
            &mut alt_tab_state,
        ) {
            ALT_TAB_ACTIVE.store(alt_tab_state, Ordering::SeqCst);
            if let Ok(guard) = tx_slot().try_lock() {
                if let Some(ref tx) = *guard {
                    let _ = tx.send(ev);
                }
            }
            if consume {
                return LRESULT(1);
            }
        } else {
            ALT_TAB_ACTIVE.store(alt_tab_state, Ordering::SeqCst);
        }

        // Intercept standalone Windows key tap everywhere (including Windowed Fullscreen games)
        // so pressing Win always opens DOTS.OS Start Menu while keeping Win+combos native.
        if vk == VK_LWIN.0 || vk == VK_RWIN.0 {
            if is_down {
                if !WIN_KEY_DOWN.swap(true, Ordering::SeqCst) {
                    WIN_COMBO_USED.store(false, Ordering::SeqCst);
                }
            } else if is_up {
                let was_down = WIN_KEY_DOWN.swap(false, Ordering::SeqCst);
                let combo = WIN_COMBO_USED.swap(false, Ordering::SeqCst);
                if was_down && !combo {
                    let dummy = [
                        INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(0xFC),
                                    ..Default::default()
                                },
                            },
                        },
                        INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wVk: VIRTUAL_KEY(0xFC),
                                    dwFlags: KEYEVENTF_KEYUP,
                                    ..Default::default()
                                },
                            },
                        },
                    ];
                    let _ = SendInput(&dummy, std::mem::size_of::<INPUT>() as i32);
                    if let Ok(guard) = tx_slot().try_lock() {
                        if let Some(ref tx) = *guard {
                            let _ = tx.send(HotkeyEvent::OpenAppLibrary);
                        }
                    }
                }
            }
        } else if is_down && vk != 0xFC && WIN_KEY_DOWN.load(Ordering::SeqCst) {
            WIN_COMBO_USED.store(true, Ordering::SeqCst);
        }

        if is_down {
            let capture = CAPTURE_TEXT.load(Ordering::Relaxed);
            let caps_lock = (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0;

            if !capture
                && !ctrl
                && !alt
                && kb.vkCode == VK_ESCAPE.0 as u32
                && CAPTURE_ESCAPE.load(Ordering::Relaxed)
            {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::KeyEscape);
                    }
                }
                return LRESULT(1);
            }

            if let Some(ev) =
                classify_key_with_caps(kb.vkCode, ctrl, alt, shift, caps_lock, capture)
            {
                // Non-blocking try_lock + channel send guarantees 0ms latency in games.
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(ev);
                    }
                }
                return LRESULT(1);
            }
        }
    }

    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

/// Owns the dedicated `THREAD_PRIORITY_TIME_CRITICAL` keyboard hook thread.
/// Dropping posts `WM_QUIT` and joins cleanly.
pub struct KeyboardHookHandle {
    thread_id: u32,
    join_handle: Option<JoinHandle<()>>,
}

impl KeyboardHookHandle {
    pub fn spawn() -> (Self, Receiver<HotkeyEvent>) {
        let (event_tx, event_rx) = mpsc::channel();
        let (tid_tx, tid_rx) = mpsc::channel();

        if let Ok(mut guard) = tx_slot().lock() {
            *guard = Some(event_tx);
        }

        let join_handle = thread::Builder::new()
            .name("nothing-os-kbd-hook".to_string())
            .spawn(move || unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                let tid = GetCurrentThreadId();
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), None, 0);
                let _ = tid_tx.send(tid);

                if let Ok(hhook) = hook {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
                    let _ = UnhookWindowsHookEx(hhook);
                }

                if let Ok(mut guard) = tx_slot().lock() {
                    *guard = None;
                }
            })
            .expect("failed to spawn keyboard hook thread");

        let thread_id = tid_rx.recv().unwrap_or(0);
        (
            Self {
                thread_id,
                join_handle: Some(join_handle),
            },
            event_rx,
        )
    }

    /// Enables or disables typing capture (`KeyChar`/`KeyBackspace`/`KeyEnter`/`KeyEscape`)
    /// when Spotlight, Gaming Reply, Native Apps, or Lockscreen is active.
    pub fn set_text_capture(&self, enabled: bool) {
        CAPTURE_TEXT.store(enabled, Ordering::Relaxed);
    }

    /// Enables standalone `Esc` capture when any non-typing popover (Start Menu, Control Center,
    /// Notch, Clock, Customize, Notifications) is open.
    pub fn set_escape_capture(&self, enabled: bool) {
        CAPTURE_ESCAPE.store(enabled, Ordering::Relaxed);
    }

    /// Syncs the hook's `Alt+Tab` session flag with `AltTabSwitcher.open`.
    pub fn set_alt_tab_active(&self, active: bool) {
        ALT_TAB_ACTIVE.store(active, Ordering::SeqCst);
    }

    /// Passes standalone `Win` and `Alt+Tab` straight through to Windows when a fullscreen game is active.
    pub fn set_game_passthrough(&self, enabled: bool) {
        GAME_PASSTHROUGH.store(enabled, Ordering::Relaxed);
    }
}

impl Drop for KeyboardHookHandle {
    fn drop(&mut self) {
        CAPTURE_TEXT.store(false, Ordering::Relaxed);
        CAPTURE_ESCAPE.store(false, Ordering::Relaxed);
        ALT_TAB_ACTIVE.store(false, Ordering::SeqCst);
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Read-only `GetAsyncKeyState` fallback poller used only when a fullscreen anti-cheat game
/// (e.g. VALORANT / Riot Vanguard) suppresses `WH_KEYBOARD_LL` callbacks.
/// Automatically stays silent whenever `WH_KEYBOARD_LL` has fired within the last 200ms.
#[derive(Debug, Default)]
pub struct GameKeyFallback {
    prev_win: bool,
    win_combo: bool,
    prev_alt: bool,
    prev_tab: bool,
    prev_vol_up: bool,
    prev_vol_down: bool,
    prev_vol_mute: bool,
}

impl GameKeyFallback {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_raw(
        &mut self,
        win: bool,
        alt: bool,
        tab: bool,
        shift: bool,
        ctrl: bool,
        vol_up: bool,
        vol_down: bool,
        vol_mute: bool,
        alt_tab_open: bool,
        hook_recently_active: bool,
    ) -> Vec<HotkeyEvent> {
        let mut out = Vec::new();
        if hook_recently_active {
            self.prev_win = win;
            self.win_combo = false;
            self.prev_alt = alt;
            self.prev_tab = tab;
            self.prev_vol_up = vol_up;
            self.prev_vol_down = vol_down;
            self.prev_vol_mute = vol_mute;
            return out;
        }

        if win {
            if !self.prev_win {
                self.win_combo = false;
            }
            if alt || ctrl || shift || tab {
                self.win_combo = true;
            }
        } else if self.prev_win && !self.win_combo {
            out.push(HotkeyEvent::OpenAppLibrary);
        }

        if alt && !ctrl && tab && !self.prev_tab {
            out.push(if shift {
                HotkeyEvent::AltTabPrev
            } else {
                HotkeyEvent::AltTabNext
            });
        } else if !alt && self.prev_alt && alt_tab_open {
            out.push(HotkeyEvent::AltTabCommit);
        }

        if vol_up && !self.prev_vol_up {
            out.push(HotkeyEvent::VolumeUp);
        }
        if vol_down && !self.prev_vol_down {
            out.push(HotkeyEvent::VolumeDown);
        }
        if vol_mute && !self.prev_vol_mute {
            out.push(HotkeyEvent::VolumeMute);
        }

        self.prev_win = win;
        self.prev_alt = alt;
        self.prev_tab = tab;
        self.prev_vol_up = vol_up;
        self.prev_vol_down = vol_down;
        self.prev_vol_mute = vol_mute;
        out
    }

    /// Polls live key state via read-only `GetAsyncKeyState` (zero hooks, anti-cheat safe).
    pub fn poll(&mut self, alt_tab_open: bool) -> Vec<HotkeyEvent> {
        let hook_recent = now_ms().saturating_sub(LAST_HOOK_MS.load(Ordering::Relaxed)) < 200;
        let is_down = |vk: u16| unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
        let win = is_down(VK_LWIN.0) || is_down(VK_RWIN.0);
        let alt = is_down(VK_LMENU.0) || is_down(VK_RMENU.0) || is_down(VK_MENU.0);
        let tab = is_down(VK_TAB.0);
        let shift = is_down(VK_SHIFT.0);
        let ctrl = is_down(VK_CONTROL.0);
        let vol_up = is_down(VK_VOLUME_UP.0);
        let vol_down = is_down(VK_VOLUME_DOWN.0);
        let vol_mute = is_down(VK_VOLUME_MUTE.0);
        self.step_raw(
            win,
            alt,
            tab,
            shift,
            ctrl,
            vol_up,
            vol_down,
            vol_mute,
            alt_tab_open,
            hook_recent,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_global_hotkeys_cleanly() {
        assert_eq!(
            classify_key(VK_SPACE.0 as u32, false, true, false, false),
            Some(HotkeyEvent::OpenSpotlight)
        );
        assert_eq!(
            classify_key(b'R' as u32, false, true, false, false),
            Some(HotkeyEvent::GamingReplyToggle)
        );
        assert_eq!(
            classify_key(b'L' as u32, true, true, false, false),
            Some(HotkeyEvent::LockScreen)
        );
        assert_eq!(
            classify_key(b'C' as u32, true, true, false, false),
            Some(HotkeyEvent::ToggleControlCenter)
        );
        assert_eq!(
            classify_key(b'H' as u32, true, true, false, false),
            Some(HotkeyEvent::HideActiveApp)
        );
        assert_eq!(
            classify_key(b'R' as u32, true, true, true, false),
            Some(HotkeyEvent::EmergencyRestoreExplorer)
        );
        assert_eq!(
            classify_key(b'Q' as u32, true, true, false, false),
            Some(HotkeyEvent::Quit)
        );
        assert_eq!(
            classify_key(VK_LEFT.0 as u32, true, true, false, false),
            Some(HotkeyEvent::SnapWindowLeft)
        );
        assert_eq!(
            classify_key(VK_RIGHT.0 as u32, true, true, false, false),
            Some(HotkeyEvent::SnapWindowRight)
        );
        assert_eq!(
            classify_key(VK_UP.0 as u32, true, true, false, false),
            Some(HotkeyEvent::SnapWindowUp)
        );
        assert_eq!(
            classify_key(VK_RETURN.0 as u32, true, true, false, false),
            Some(HotkeyEvent::SnapWindowUp)
        );
        assert_eq!(
            classify_key(VK_DOWN.0 as u32, true, true, false, false),
            Some(HotkeyEvent::SnapWindowDown)
        );
        assert_eq!(
            classify_key(VK_LEFT.0 as u32, true, true, true, false),
            Some(HotkeyEvent::MoveWindowPrevMonitor)
        );
        assert_eq!(
            classify_key(VK_RIGHT.0 as u32, true, true, true, false),
            Some(HotkeyEvent::MoveWindowNextMonitor)
        );
        // Normal typing passes through untouched when text capture is off.
        assert_eq!(classify_key(b'A' as u32, false, false, false, false), None);
        assert_eq!(
            classify_key(VK_RETURN.0 as u32, false, false, false, false),
            None
        );
    }

    #[test]
    fn text_capture_maps_chars_and_control_keys() {
        assert_eq!(
            classify_key(b'H' as u32, false, false, true, true),
            Some(HotkeyEvent::KeyChar('H'))
        );
        assert_eq!(
            classify_key(b'i' as u32 - 32, false, false, false, true),
            Some(HotkeyEvent::KeyChar('i'))
        );
        assert_eq!(
            classify_key(VK_BACK.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyBackspace)
        );
        assert_eq!(
            classify_key(VK_RETURN.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyEnter)
        );
        assert_eq!(
            classify_key(VK_ESCAPE.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyEscape)
        );
        assert_eq!(
            classify_key(VK_UP.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyUp)
        );
        assert_eq!(
            classify_key(VK_DOWN.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyDown)
        );
        assert_eq!(
            classify_key(VK_LEFT.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyLeft)
        );
        assert_eq!(
            classify_key(VK_RIGHT.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyRight)
        );
        assert_eq!(
            classify_key(VK_HOME.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyHome)
        );
        assert_eq!(
            classify_key(VK_END.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyEnd)
        );
        assert_eq!(
            classify_key(b'V' as u32, true, false, false, true),
            Some(HotkeyEvent::KeyPaste)
        );
        assert_eq!(
            classify_key(b'Z' as u32, true, false, false, true),
            Some(HotkeyEvent::KeyUndo)
        );
        assert_eq!(
            classify_key(b'S' as u32, true, false, false, true),
            Some(HotkeyEvent::KeySave)
        );
    }

    #[test]
    fn caps_lock_and_oem_punctuation_map_cleanly() {
        assert_eq!(
            classify_key_with_caps(b'A' as u32, false, false, false, true, true),
            Some(HotkeyEvent::KeyChar('A'))
        );
        assert_eq!(
            classify_key_with_caps(b'A' as u32, false, false, true, true, true),
            Some(HotkeyEvent::KeyChar('a'))
        );
        assert_eq!(
            classify_key(VK_OEM_1.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyChar(';'))
        );
        assert_eq!(
            classify_key(VK_OEM_1.0 as u32, false, false, true, true),
            Some(HotkeyEvent::KeyChar(':'))
        );
        assert_eq!(
            classify_key(VK_OEM_3.0 as u32, false, false, true, true),
            Some(HotkeyEvent::KeyChar('~'))
        );
        assert_eq!(
            classify_key(VK_OEM_4.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyChar('['))
        );
        assert_eq!(
            classify_key(VK_OEM_5.0 as u32, false, false, false, true),
            Some(HotkeyEvent::KeyChar('\\'))
        );
        assert_eq!(
            classify_key(VK_OEM_6.0 as u32, false, false, true, true),
            Some(HotkeyEvent::KeyChar('}'))
        );
        assert_eq!(
            classify_key(VK_OEM_7.0 as u32, false, false, true, true),
            Some(HotkeyEvent::KeyChar('"'))
        );
    }

    #[test]
    fn alt_tab_state_machine_and_game_passthrough() {
        let mut active = false;
        // Fullscreen games now also open our custom DOTS.OS Alt+Tab switcher.
        assert_eq!(
            classify_alt_tab_key(VK_TAB.0 as u32, true, false, false, true, false, true, &mut active),
            Some((HotkeyEvent::AltTabNext, true))
        );
        assert!(active);
        active = false;

        // Desktop Alt+Tab opens and steps forward.
        assert_eq!(
            classify_alt_tab_key(VK_TAB.0 as u32, true, false, false, true, false, false, &mut active),
            Some((HotkeyEvent::AltTabNext, true))
        );
        assert!(active);

        // Shift+Alt+Tab steps backward.
        assert_eq!(
            classify_alt_tab_key(VK_TAB.0 as u32, true, false, false, true, true, false, &mut active),
            Some((HotkeyEvent::AltTabPrev, true))
        );
        assert!(active);

        // Q closes selected window while staying open.
        assert_eq!(
            classify_alt_tab_key(b'Q' as u32, true, false, false, true, false, false, &mut active),
            Some((HotkeyEvent::AltTabCloseSelected, true))
        );
        assert!(active);

        // Releasing Alt commits without swallowing key-up.
        assert_eq!(
            classify_alt_tab_key(VK_LMENU.0 as u32, false, true, false, false, false, false, &mut active),
            Some((HotkeyEvent::AltTabCommit, false))
        );
        assert!(!active);

        // Esc cancels active switcher.
        let _ = classify_alt_tab_key(VK_TAB.0 as u32, true, false, false, true, false, false, &mut active);
        assert!(active);
        assert_eq!(
            classify_alt_tab_key(VK_ESCAPE.0 as u32, true, false, false, true, false, false, &mut active),
            Some((HotkeyEvent::KeyEscape, true))
        );
        assert!(!active);
    }

    #[test]
    fn volume_keys_emit_on_down_and_swallow_on_up() {
        assert_eq!(
            classify_volume_key(VK_VOLUME_UP.0, true, false),
            Some(Some(HotkeyEvent::VolumeUp))
        );
        assert_eq!(
            classify_volume_key(VK_VOLUME_UP.0, false, true),
            Some(None)
        );
        assert_eq!(
            classify_volume_key(VK_VOLUME_DOWN.0, true, false),
            Some(Some(HotkeyEvent::VolumeDown))
        );
        assert_eq!(
            classify_volume_key(VK_VOLUME_DOWN.0, false, true),
            Some(None)
        );
        assert_eq!(
            classify_volume_key(VK_VOLUME_MUTE.0, true, false),
            Some(Some(HotkeyEvent::VolumeMute))
        );
        assert_eq!(
            classify_volume_key(VK_VOLUME_MUTE.0, false, true),
            Some(None)
        );
        assert_eq!(classify_volume_key(b'A' as u16, true, false), None);
    }

    #[test]
    fn game_key_fallback_triggers_when_hook_blocked_and_dedups_when_hook_active() {
        let mut fb = GameKeyFallback::new();

        // While WH_KEYBOARD_LL is active, fallback emits nothing.
        assert!(fb
            .step_raw(true, false, false, false, false, false, false, false, false, true)
            .is_empty());
        assert!(fb
            .step_raw(false, false, false, false, false, false, false, false, false, true)
            .is_empty());

        // When Vanguard blocks WH_KEYBOARD_LL (hook_recently_active = false):
        // Standalone Win press + release opens Start Menu.
        assert!(fb
            .step_raw(true, false, false, false, false, false, false, false, false, false)
            .is_empty());
        assert_eq!(
            fb.step_raw(false, false, false, false, false, false, false, false, false, false),
            vec![HotkeyEvent::OpenAppLibrary]
        );

        // Alt+Tab triggers AltTabNext, then releasing Alt commits.
        assert_eq!(
            fb.step_raw(false, true, true, false, false, false, false, false, false, false),
            vec![HotkeyEvent::AltTabNext]
        );
        assert_eq!(
            fb.step_raw(false, false, false, false, false, false, false, false, true, false),
            vec![HotkeyEvent::AltTabCommit]
        );

        // Volume Up rising edge emits VolumeUp once (held stays silent).
        assert_eq!(
            fb.step_raw(false, false, false, false, false, true, false, false, false, false),
            vec![HotkeyEvent::VolumeUp]
        );
        assert!(fb
            .step_raw(false, false, false, false, false, true, false, false, false, false)
            .is_empty());
    }
}
