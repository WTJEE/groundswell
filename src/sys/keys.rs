//! The Windows key, shortcuts sent to Windows, and picking a colour from the screen.

use super::{Event, Tx, tab, thread};
use crate::turns::Held;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Marks keys that Groundswell sent itself.
pub const OWN: usize = 0x6E5_3E11;

/// Whether the Windows key alone opens the menu of Groundswell.
pub static WIN_KEY: AtomicBool = AtomicBool::new(true);
/// Whether the Windows key with E opens our Files.
pub static WIN_E: AtomicBool = AtomicBool::new(true);
/// Whether Ctrl, Shift and Escape open our Tasks.
pub static WIN_T: AtomicBool = AtomicBool::new(true);
static HELD_ESCAPE: AtomicBool = AtomicBool::new(false);
/// E is held down, and Windows does not know.
static HELD: AtomicBool = AtomicBool::new(false);
static TELL: OnceLock<Tx> = OnceLock::new();
static DOWN: AtomicBool = AtomicBool::new(false);
static MORE: AtomicBool = AtomicBool::new(false);

fn stroke(key: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, dwExtraInfo: OWN, ..Default::default() } } }
}

/// Presses the Windows key together with another one.
pub fn with_win(key: u8) {
    if super::desk::looking_only() {
        return;
    }
    let key = VIRTUAL_KEY(key as u16);
    unsafe { SendInput(&[stroke(VK_LWIN, false), stroke(key, false), stroke(key, true), stroke(VK_LWIN, true)], size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        if code >= 0 && k.dwExtraInfo != OWN {
            let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
            let up = matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            // The state of the keys is asked for only where it matters.
            let tab = k.vkCode == VK_TAB.0 as u32;
            let held = Held { alt: k.flags.contains(LLKHF_ALTDOWN), shift: tab && down(VK_SHIFT), ctrl: tab && down(VK_CONTROL), win: tab && (down(VK_LWIN) || down(VK_RWIN)) };
            if tab::key(k.vkCode, up, held) {
                MORE.store(true, Relaxed);
                return LRESULT(1);
            }
        }
        if code >= 0 && k.dwExtraInfo != OWN && k.vkCode == VK_E.0 as u32 {
            let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
            if matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
                if HELD.swap(false, Relaxed) {
                    return LRESULT(1);
                }
            } else if HELD.load(Relaxed) {
                return LRESULT(1);
            } else if WIN_E.load(Relaxed) && (down(VK_LWIN) || down(VK_RWIN)) && ![VK_CONTROL, VK_MENU, VK_SHIFT].into_iter().any(down) {
                HELD.store(true, Relaxed);
                MORE.store(true, Relaxed);
                // Otherwise Windows takes the Windows key for one that was pressed alone.
                let mask = VIRTUAL_KEY(0xE8);
                SendInput(&[stroke(mask, false), stroke(mask, true)], size_of::<INPUT>() as i32);
                if let Some(tx) = TELL.get() {
                    _ = tx.try_send(Event::Explore);
                }
                return LRESULT(1);
            }
        }
        if code >= 0 && k.dwExtraInfo != OWN && k.vkCode == VK_ESCAPE.0 as u32 {
            let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
            if matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
                if HELD_ESCAPE.swap(false, Relaxed) {
                    return LRESULT(1);
                }
            } else if HELD_ESCAPE.load(Relaxed) {
                return LRESULT(1);
            } else if WIN_T.load(Relaxed) && down(VK_CONTROL) && down(VK_SHIFT) && ![VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down) {
                HELD_ESCAPE.store(true, Relaxed);
                if let Some(tx) = TELL.get() {
                    _ = tx.try_send(Event::Tasks);
                }
                return LRESULT(1);
            }
        }
        if code >= 0 && k.dwExtraInfo != OWN && WIN_KEY.load(Relaxed) {
            let win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
            let up = matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            match (win, up) {
                (true, false) => {
                    if !DOWN.swap(true, Relaxed) {
                        MORE.store(false, Relaxed);
                    }
                }
                (false, false) => MORE.store(true, Relaxed),
                (true, true) => {
                    let alone = DOWN.swap(false, Relaxed) && !MORE.load(Relaxed);
                    let click = [VK_LBUTTON, VK_RBUTTON].iter().any(|b| GetAsyncKeyState(b.0 as i32) < 0);
                    if alone && !click {
                        // With another key in between, Windows leaves its own menu closed.
                        let mask = VIRTUAL_KEY(0xE8);
                        let win = VIRTUAL_KEY(k.vkCode as u16);
                        SendInput(&[stroke(mask, false), stroke(mask, true), stroke(win, true)], size_of::<INPUT>() as i32);
                        if let Some(tx) = TELL.get() {
                            _ = tx.try_send(Event::Start);
                        }
                        return LRESULT(1);
                    }
                }
                _ => {}
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

pub fn start(tx: Tx) {
    _ = TELL.set(tx.clone());
    thread("keys", || unsafe {
        tab::listen(tx);
        if super::desk::looking_only() {
            // A trial leaves the keyboard alone.
            eprintln!("switch: thread {}", windows::Win32::System::Threading::GetCurrentThreadId());
        } else if SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), None, 0).is_err() {
            return;
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == tab::PRETEND && super::desk::looking_only() {
                tab::pretend(m.wParam.0, m.lParam.0);
            }
            DispatchMessageW(&m);
        }
    });
}

static PICKING: AtomicBool = AtomicBool::new(false);
static PICKED: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        match w.0 as u32 {
            WM_LBUTTONDOWN => return LRESULT(1),
            WM_LBUTTONUP => {
                PICKED.store(true, Relaxed);
                return LRESULT(1);
            }
            WM_RBUTTONDOWN => return LRESULT(1),
            WM_RBUTTONUP => {
                DROPPED.store(true, Relaxed);
                return LRESULT(1);
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Follows the pointer and reports the colour below it until the next click. That click
/// goes nowhere else. The right button or Escape gives up.
pub fn pick_colour(tx: Tx) {
    if PICKING.swap(true, Relaxed) {
        return;
    }
    thread("colour", move || unsafe {
        PICKED.store(false, Relaxed);
        DROPPED.store(false, Relaxed);
        if let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0) {
            SetTimer(None, 0, 40, None);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let mut p = POINT::default();
                _ = GetCursorPos(&mut p);
                let dc = GetDC(None);
                let c = GetPixel(dc, p.x, p.y).0;
                ReleaseDC(None, dc);
                let done = PICKED.load(Relaxed);
                if DROPPED.load(Relaxed) || GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 {
                    _ = tx.send_blocking(Event::Colour(None));
                    break;
                }
                let colour = [c as u8, (c >> 8) as u8, (c >> 16) as u8];
                if tx.send_blocking(Event::Colour(Some((colour, done)))).is_err() || done {
                    break;
                }
            }
            _ = UnhookWindowsHookEx(hook);
        }
        PICKING.store(false, Relaxed);
    });
}
