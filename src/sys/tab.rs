//! Alt+Tab as the keyboard hook hears it, and the way back to Windows when nobody answers.

use super::{Event, Tx, desk, keys::OWN};
use crate::turns::{Grip, Held, Key, Turn};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Whether Alt+Tab is ours.
pub static ALT_TAB: AtomicBool = AtomicBool::new(true);
/// The window in use fills its screen, as games do. They get the switcher of Windows, because
/// ours might not be seen above them.
pub static FULL: AtomicBool = AtomicBool::new(false);
/// How much was told to the window side, and how much of that it has heard.
static TOLD: AtomicU32 = AtomicU32::new(0);
static HEARD: AtomicU32 = AtomicU32::new(0);
/// Everything up to here is no longer wanted, because Windows did it.
static VOID: AtomicU32 = AtomicU32::new(0);
/// It was ended with the mouse.
static ENDED: AtomicBool = AtomicBool::new(false);

/// How long the window side may take to answer.
const PATIENCE: Duration = Duration::from_millis(300);

thread_local! {
    static GRIP: RefCell<Grip> = RefCell::default();
    static SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
    static MISSING: Cell<u32> = const { Cell::new(0) };
    static TX: RefCell<Option<Tx>> = const { RefCell::new(None) };
}

/// For the thread of the hook.
pub fn listen(tx: Tx) {
    TX.set(Some(tx));
}

/// The window side got the message. Says whether to do what is in it.
pub fn heard(n: u32) -> bool {
    HEARD.fetch_max(n, SeqCst);
    n > VOID.load(SeqCst)
}

/// The switcher was closed without a key.
pub fn ended() {
    ENDED.store(true, SeqCst);
}

fn meaning(vk: u32) -> Key {
    match VIRTUAL_KEY(vk as u16) {
        VK_TAB => Key::Tab,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_DELETE => Key::Delete,
        VK_MENU | VK_LMENU | VK_RMENU => Key::Alt,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_SNAPSHOT => Key::Free,
        // Volume, music and the like.
        VIRTUAL_KEY(0xA6..=0xB7) => Key::Free,
        _ => Key::Other,
    }
}

/// One key, from the hook. Says whether Windows should not hear of it. Never waits.
pub fn key(vk: u32, up: bool, held: Held) -> bool {
    let key = meaning(vk);
    GRIP.with_borrow_mut(|g| {
        if ENDED.swap(false, SeqCst) {
            g.on = false;
        }
        let was = g.on;
        let may = ALT_TAB.load(SeqCst) && !FULL.load(SeqCst) && HEARD.load(SeqCst) == TOLD.load(SeqCst);
        let (ours, turn) = g.press(key, up, held, may);
        if let Some(turn) = turn {
            tell(turn);
        }
        if g.on && !was {
            MISSING.set(0);
            // Alt that goes up alone would open the menu of the window in use.
            press(&[(VIRTUAL_KEY(0xE8), false), (VIRTUAL_KEY(0xE8), true)]);
            unsafe { SetTimer(None, 0, 100, Some(watch)) };
        }
        ours
    })
}

fn tell(turn: Turn) {
    let n = TOLD.fetch_add(1, SeqCst) + 1;
    if SINCE.get().is_none() || HEARD.load(SeqCst) + 1 >= n {
        SINCE.set(Some(Instant::now()));
    }
    TX.with_borrow(|tx| _ = tx.as_ref().map(|tx| tx.try_send(Event::Turn(n, turn, Instant::now()))));
}

fn press(all: &[(VIRTUAL_KEY, bool)]) {
    if desk::looking_only() {
        return;
    }
    let all: Vec<INPUT> = all.iter().map(|(k, up)| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, dwFlags: if *up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, dwExtraInfo: OWN, ..Default::default() } } }).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

fn alt() -> bool {
    if desk::looking_only() { PRETENDED.load(SeqCst) } else { unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 } }
}

/// Runs only while the switcher is open, or an answer is missing.
unsafe extern "system" fn watch(_: HWND, _: u32, id: usize, _: u32) {
    let answered = HEARD.load(SeqCst) == TOLD.load(SeqCst);
    let on = GRIP.with_borrow_mut(|g| {
        if ENDED.swap(false, SeqCst) {
            g.on = false;
        }
        if !answered && SINCE.get().is_some_and(|s| s.elapsed() > PATIENCE) {
            // Our windows hang. Windows does what was asked, and goes on doing it until they
            // answer again.
            VOID.store(TOLD.load(SeqCst), SeqCst);
            g.on = false;
            SINCE.set(None);
            if desk::looking_only() {
                eprintln!("switch: left to Windows, alt {}", alt());
            }
            let tab = [(VK_TAB, false), (VK_TAB, true)];
            if alt() {
                press(&tab);
            } else {
                press(&[(VK_MENU, false), tab[0], tab[1], (VK_MENU, true)]);
            }
            return false;
        }
        // Behind the page of Ctrl+Alt+Del or a question of Windows, nobody hears Alt go up.
        MISSING.set(if g.on && !alt() { MISSING.get() + 1 } else { 0 });
        if MISSING.get() >= 3 {
            g.on = false;
            tell(Turn::Drop);
        }
        g.on || !answered
    });
    if !on {
        unsafe { _ = KillTimer(None, id) };
    }
}

/// In a trial there is no hook. A test tells its thread which key somebody would have pressed.
pub const PRETEND: u32 = WM_APP + 0x52;
static PRETENDED: AtomicBool = AtomicBool::new(false);

/// `w` is the key, with 65536 if it goes up. `l` says what else is down: 1 for Alt, 2 for Shift.
pub fn pretend(w: usize, l: isize) {
    PRETENDED.store(l & 1 != 0, SeqCst);
    let held = Held { alt: l & 1 != 0, shift: l & 2 != 0, ..Default::default() };
    let ours = key(w as u32 & 0xFFFF, w >> 16 != 0, held);
    eprintln!("switch: key {:#x}{} {}", w & 0xFFFF, if w >> 16 != 0 { " up" } else { "" }, if ours { "is ours" } else { "goes to Windows" });
}
