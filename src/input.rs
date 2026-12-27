//! Dedicated `THREAD_PRIORITY_TIME_CRITICAL` `WH_KEYBOARD_LL` thread with zero-blocking hook dispatch.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LMENU, VK_LWIN, VK_MENU,
    VK_OEM_2, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_RETURN, VK_RMENU,
    VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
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
    EmergencyRestoreExplorer,
    Quit,
    KeyChar(char),
    KeyBackspace,
    KeyDelete,
    KeySelectAll,
    KeyCopy,
    KeyEnter,
    KeyEscape,
    KeyUp,
    KeyDown,
}

static HOOK_TX: OnceLock<Mutex<Option<Sender<HotkeyEvent>>>> = OnceLock::new();
static CAPTURE_TEXT: AtomicBool = AtomicBool::new(false);
static WIN_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_COMBO_USED: AtomicBool = AtomicBool::new(false);
static ALT_TAB_ACTIVE: AtomicBool = AtomicBool::new(false);

fn tx_slot() -> &'static Mutex<Option<Sender<HotkeyEvent>>> {
    HOOK_TX.get_or_init(|| Mutex::new(None))
}

/// Pure hotkey & text-capture classifier (zero Win32 calls, unit-testable).
pub fn classify_key(
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    capture_text: bool,
) -> Option<HotkeyEvent> {
    if ctrl && alt && shift && vk == b'R' as u32 {
        return Some(HotkeyEvent::EmergencyRestoreExplorer);
    }
    if ctrl && alt && !shift {
        return match vk {
            x if x == b'L' as u32 => Some(HotkeyEvent::LockScreen),
            x if x == b'C' as u32 => Some(HotkeyEvent::ToggleControlCenter),
            x if x == b'S' as u32 => Some(HotkeyEvent::OpenCustomize),
            x if x == b'A' as u32 => Some(HotkeyEvent::OpenAppLibrary),
            x if x == b'W' as u32 => Some(HotkeyEvent::DemoWhatsApp),
            x if x == b'Q' as u32 => Some(HotkeyEvent::Quit),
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
        if vk == b'A' as u32 {
            return Some(HotkeyEvent::KeySelectAll);
        }
        if vk == b'C' as u32 {
            return Some(HotkeyEvent::KeyCopy);
        }
        return None;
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

    vk_to_ascii_char(vk, shift).map(HotkeyEvent::KeyChar)
}

fn vk_to_ascii_char(vk: u32, shift: bool) -> Option<char> {
    match vk {
        x if x == VK_SPACE.0 as u32 => Some(' '),
        0x41..=0x5A => {
            let base = (vk as u8) as char;
            Some(if shift {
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
        x if x == VK_OEM_PLUS.0 as u32 => Some(if shift { '+' } else { '=' }),
        x if x == VK_OEM_MINUS.0 as u32 => Some(if shift { '_' } else { '-' }),
        x if x == VK_OEM_PERIOD.0 as u32 => Some(if shift { '>' } else { '.' }),
        x if x == VK_OEM_COMMA.0 as u32 => Some(if shift { '<' } else { ',' }),
        x if x == VK_OEM_2.0 as u32 => Some(if shift { '?' } else { '/' }),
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

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let vk = kb.vkCode as u16;

        // Intercept standalone Windows key tap (suppress native Start Menu, open Nothing Start Menu)
        // while keeping ALL Win+* combos (Win+E, Win+D, Win+L, Win+Shift+S) 100% functional.
        if vk == VK_LWIN.0 || vk == VK_RWIN.0 {
            // Intercept Alt+Tab / Alt+Shift+Tab -> Nothing Alt+Tab Switcher
        let alt_now =
            (kb.flags.0 & LLKHF_ALTDOWN.0) != 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0;
        let ctrl_now = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
        let shift_now = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;

        if is_down && vk == VK_TAB.0 && alt_now && !ctrl_now {
            ALT_TAB_ACTIVE.store(true, Ordering::SeqCst);
            let ev = if shift_now {
                HotkeyEvent::AltTabPrev
            } else {
                HotkeyEvent::AltTabNext
            };
            if let Ok(guard) = tx_slot().try_lock() {
                if let Some(ref tx) = *guard {
                    let _ = tx.send(ev);
                }
            }
            return LRESULT(1);
        }
        if is_up && (vk == VK_MENU.0 || vk == VK_LMENU.0 || vk == VK_RMENU.0) {
            if ALT_TAB_ACTIVE.swap(false, Ordering::SeqCst) {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::AltTabCommit);
                    }
                }
            }
        }
        if is_down && ALT_TAB_ACTIVE.load(Ordering::SeqCst) {
            if vk == b'Q' as u16 {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::AltTabCloseSelected);
                    }
                }
                return LRESULT(1);
            }
            if vk == VK_ESCAPE.0 {
                ALT_TAB_ACTIVE.store(false, Ordering::SeqCst);
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::KeyEscape);
                    }
                }
                return LRESULT(1);
            }
        }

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

        // Intercept Alt+Tab / Alt+Shift+Tab -> Nothing Alt+Tab Switcher
        let alt_now =
            (kb.flags.0 & LLKHF_ALTDOWN.0) != 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0;
        let ctrl_now = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
        let shift_now = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;

        if is_down && vk == VK_TAB.0 && alt_now && !ctrl_now {
            ALT_TAB_ACTIVE.store(true, Ordering::SeqCst);
            let ev = if shift_now {
                HotkeyEvent::AltTabPrev
            } else {
                HotkeyEvent::AltTabNext
            };
            if let Ok(guard) = tx_slot().try_lock() {
                if let Some(ref tx) = *guard {
                    let _ = tx.send(ev);
                }
            }
            return LRESULT(1);
        }
        if is_up && (vk == VK_MENU.0 || vk == VK_LMENU.0 || vk == VK_RMENU.0) {
            if ALT_TAB_ACTIVE.swap(false, Ordering::SeqCst) {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::AltTabCommit);
                    }
                }
            }
        }
        if is_down && ALT_TAB_ACTIVE.load(Ordering::SeqCst) {
            if vk == b'Q' as u16 {
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::AltTabCloseSelected);
                    }
                }
                return LRESULT(1);
            }
            if vk == VK_ESCAPE.0 {
                ALT_TAB_ACTIVE.store(false, Ordering::SeqCst);
                if let Ok(guard) = tx_slot().try_lock() {
                    if let Some(ref tx) = *guard {
                        let _ = tx.send(HotkeyEvent::KeyEscape);
                    }
                }
                return LRESULT(1);
            }
        }

        if is_down {
            let ctrl = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
            let alt =
                (kb.flags.0 & LLKHF_ALTDOWN.0) != 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0;
            let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
            let capture = CAPTURE_TEXT.load(Ordering::Relaxed);

            if let Some(ev) = classify_key(kb.vkCode, ctrl, alt, shift, capture) {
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
    /// when Spotlight, Gaming Reply, or Lockscreen is active.
    pub fn set_text_capture(&self, enabled: bool) {
        CAPTURE_TEXT.store(enabled, Ordering::Relaxed);
    }
}

impl Drop for KeyboardHookHandle {
    fn drop(&mut self) {
        CAPTURE_TEXT.store(false, Ordering::Relaxed);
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
            classify_key(b'R' as u32, true, true, true, false),
            Some(HotkeyEvent::EmergencyRestoreExplorer)
        );
        assert_eq!(
            classify_key(b'Q' as u32, true, true, false, false),
            Some(HotkeyEvent::Quit)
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
    }
}
