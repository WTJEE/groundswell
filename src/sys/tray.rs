//! The small icons of programs that run in the background.
//!
//! Programs look for a window called `Shell_TrayWnd` and tell it about their icon. This
//! one stands in front of the one of Windows, listens, and hands every message on, so
//! that Windows knows as much as before and can take over at any moment.

use super::{Event, Pixels, Tx, thread};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::{Arc, mpsc};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Where a click on an icon goes.
/// The empty one, in the demo, goes nowhere.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Target {
    hwnd: isize,
    id: u32,
    message: u32,
    version: u32,
}

#[derive(Clone)]
pub struct Item {
    /// Stays the same for as long as the icon is there.
    pub key: String,
    pub tip: String,
    pub picture: Option<Pixels>,
    pub target: Target,
    hidden: bool,
}

impl Item {
    /// One that belongs to no program, for the demo.
    pub fn made_up(tip: &str, picture: Pixels) -> Self {
        Self { key: format!("tray:{tip}"), tip: tip.into(), picture: Some(picture), target: Target::default(), hidden: false }
    }
}

struct Tray {
    items: Vec<Item>,
    tx: Tx,
    told: bool,
    /// Leads to the thread that tells Windows what was heard.
    on: mpsc::Sender<Letter>,
}

/// What a program said about its icon, on its way to Windows.
struct Letter {
    from: usize,
    data: Vec<u8>,
    /// Copies, for the originals may be gone by then.
    icons: Vec<isize>,
}

impl Letter {
    fn new(from: usize, data: &[u8]) -> Self {
        let mut out = Self { from, data: data.to_vec(), icons: vec![] };
        // The icon itself, and the one of a message.
        for at in [8 + 20, 8 + 952] {
            let h = Said(&out.data).u32(at);
            if h != 0
                && let Ok(copy) = unsafe { CopyIcon(HICON(h as i32 as isize as *mut c_void)) }
            {
                out.data[at..at + 4].copy_from_slice(&(copy.0 as isize as u32).to_le_bytes());
                out.icons.push(copy.0 as isize);
            }
        }
        out
    }

    fn deliver(mut self) {
        let what = COPYDATASTRUCT { dwData: 1, cbData: self.data.len() as u32, lpData: self.data.as_mut_ptr() as *mut c_void };
        unsafe {
            if let Some(to) = real() {
                SendMessageTimeoutW(to, WM_COPYDATA, WPARAM(self.from), LPARAM(&what as *const _ as isize), SMTO_ABORTIFHUNG, 3000, None);
            }
            for i in self.icons {
                _ = DestroyIcon(HICON(i as *mut c_void));
            }
        }
    }
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    /// How many messages are being handed on right now.
    static DEEP: Cell<u8> = const { Cell::new(0) };
}

/// Sound, network, battery and notifications: the bar has its own.
const OWN: [u128; 4] = [0x7820ae73_23e3_4229_82c1_e41cb67d5b9c, 0x7820ae74_23e3_4229_82c1_e41cb67d5b9c, 0x7820ae75_23e3_4229_82c1_e41cb67d5b9c, 0x7820ae76_23e3_4229_82c1_e41cb67d5b9c];

/// The window of Windows itself.
fn real() -> Option<HWND> {
    let mut last = None;
    unsafe {
        // The desktop belongs to the same program. Others may have a tray like this one.
        let mut explorer = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut explorer));
        while let Ok(h) = FindWindowExW(None, last, w!("Shell_TrayWnd"), None) {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == explorer {
                return Some(h);
            }
            last = Some(h);
        }
    }
    None
}

/// What a program says about its icon. The layout is that of 32-bit Windows for everyone.
struct Said<'a>(&'a [u8]);

impl Said<'_> {
    fn u32(&self, at: usize) -> u32 {
        self.0.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn text(&self, at: usize, most: usize) -> String {
        let units = self.0.get(at..).unwrap_or_default().chunks_exact(2).take(most).map(|b| u16::from_le_bytes([b[0], b[1]]));
        String::from_utf16_lossy(&units.take_while(|c| *c != 0).collect::<Vec<_>>())
    }

    fn guid(&self) -> u128 {
        let b = self.0.get(8 + 936..8 + 952).unwrap_or(&[0; 16]);
        let (a, m, n) = (self.u32(8 + 936), u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]));
        GUID::from_values(a, m, n, std::array::from_fn(|i| b[8 + i])).to_u128()
    }
}

impl Tray {
    /// Takes in a message. Says whether it made sense.
    fn hear(&mut self, said: Said) -> bool {
        if said.u32(0) != 0x3475_3423 {
            return false;
        }
        let at = |n: usize| 8 + n;
        let (hwnd, id, flags) = (said.u32(at(4)) as i32 as isize, said.u32(at(8)), said.u32(at(12)));
        let guid = if flags & 0x20 != 0 { said.guid() } else { 0 };
        if OWN.contains(&guid) {
            return false;
        }
        let key = if guid != 0 { format!("tray:{guid:x}") } else { format!("tray:{hwnd:x}:{id}") };
        let place = self.items.iter().position(|i| i.key == key);
        match said.u32(4) {
            // Added or changed. Who only changes an icon was here before us.
            0 | 1 => {
                let item = match place {
                    Some(i) => &mut self.items[i],
                    None => {
                        self.items.push(Item { key, tip: String::new(), picture: None, target: Target { hwnd, id, message: 0, version: 0 }, hidden: false });
                        self.items.last_mut().unwrap()
                    }
                };
                (item.target.hwnd, item.target.id) = (hwnd, id);
                if flags & 1 != 0 {
                    item.target.message = said.u32(at(16));
                }
                if flags & 2 != 0 {
                    // The icon may be gone as soon as this message is answered.
                    item.picture = pixels(HICON(said.u32(at(20)) as i32 as isize as *mut c_void));
                }
                if flags & 4 != 0 {
                    item.tip = said.text(at(24), 128);
                }
                if flags & 8 != 0 && said.u32(at(284)) & 1 != 0 {
                    item.hidden = said.u32(at(280)) & 1 != 0;
                }
            }
            2 => match place {
                Some(i) => _ = self.items.remove(i),
                None => return false,
            },
            4 => match place {
                Some(i) => self.items[i].target.version = said.u32(at(800)),
                None => return false,
            },
            _ => return place.is_some(),
        }
        self.told = false;
        true
    }

    fn tell(&mut self) {
        let before = self.items.len();
        self.items.retain(|i| unsafe { IsWindow(Some(HWND(i.target.hwnd as *mut c_void))) }.as_bool());
        if self.told && before == self.items.len() {
            return;
        }
        self.told = true;
        let seen = self.items.iter().filter(|i| !i.hidden && i.picture.is_some() && i.target.message != 0).cloned().collect();
        _ = self.tx.send_blocking(Event::Tray(seen));
    }
}

/// The picture of an icon, whatever kind it is: once on black and once on white shows
/// how solid each point is.
fn pixels(icon: HICON) -> Option<Pixels> {
    unsafe {
        let mut about = ICONINFO::default();
        GetIconInfo(icon, &mut about).ok()?;
        let mut map = BITMAP::default();
        let of = if about.hbmColor.is_invalid() { about.hbmMask } else { about.hbmColor };
        GetObjectW(of.into(), size_of::<BITMAP>() as i32, Some(&mut map as *mut _ as *mut c_void));
        _ = DeleteObject(about.hbmMask.into());
        if !about.hbmColor.is_invalid() {
            _ = DeleteObject(about.hbmColor.into());
        }
        let n = map.bmWidth.clamp(8, 64);
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let on = |ground: u8| {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let made = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
            let out = made.map(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                let all = std::slice::from_raw_parts_mut(bits as *mut u8, (n * n * 4) as usize);
                all.fill(ground);
                _ = DrawIconEx(dc, 0, 0, icon, n, n, 0, None, DI_NORMAL);
                _ = GdiFlush();
                let out = all.to_vec();
                SelectObject(dc, old);
                _ = DeleteObject(bitmap.into());
                out
            });
            _ = DeleteDC(dc);
            out
        };
        let (black, white) = (on(0)?, on(255)?);
        let bgra = black.chunks_exact(4).zip(white.chunks_exact(4)).flat_map(|(b, w)| solid([b[0], b[1], b[2]], [w[0], w[1], w[2]])).collect();
        Some(Pixels { w: n as u32, h: n as u32, bgra: Arc::new(bgra) })
    }
}

/// The colour and strength of a point that looks like this on black and like that on white.
fn solid(black: [u8; 3], white: [u8; 3]) -> [u8; 4] {
    let through = (0..3).map(|i| white[i].saturating_sub(black[i])).max().unwrap_or(0);
    let a = 255 - through as u32;
    let full = |c: u8| (c as u32 * 255).checked_div(a).unwrap_or(0).min(255) as u8;
    [full(black[0]), full(black[1]), full(black[2]), a as u8]
}

unsafe extern "system" fn hear(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Explorer looks for its own window by name, too, and finds this one. What it sends
    // while it answers must not go round in circles.
    let on = |m, most: u8| unsafe {
        let mut out = 0;
        let deep = DEEP.get();
        if deep < most
            && let Some(to) = real()
        {
            DEEP.set(deep + 1);
            SendMessageTimeoutW(to, m, w, l, SMTO_ABORTIFHUNG, 800, Some(&mut out));
            DEEP.set(deep);
        }
        out as isize
    };
    match m {
        WM_COPYDATA => {
            let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
            if data.dwData != 1 || data.lpData.is_null() {
                return LRESULT(on(m, 3));
            }
            let data = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
            // Explorer has icons, too, and stands still until it has an answer. So it must
            // not be asked before that.
            let known = TRAY.with_borrow_mut(|t| t.as_mut().is_some_and(|t| t.hear(Said(data)) & t.on.send(Letter::new(w.0, data)).is_ok()));
            unsafe { SetTimer(Some(h), 2, 40, None) };
            LRESULT(known as isize)
        }
        WM_TIMER => {
            if w.0 == 2 {
                unsafe { _ = KillTimer(Some(h), 2) };
            } else {
                unsafe { stand_in_front(h) };
            }
            TRAY.with_borrow_mut(|t| t.iter_mut().for_each(Tray::tell));
            LRESULT(0)
        }
        WM_COMMAND | WM_USER..=0xBFFF => LRESULT(on(m, 1)),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// Programs talk to the first window with the right name.
unsafe fn stand_in_front(h: HWND) {
    unsafe {
        if FindWindowW(w!("Shell_TrayWnd"), None).ok() != Some(h) {
            _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING);
        }
        // Progress and flashing on taskbar buttons stay with Windows.
        if let Some(r) = real() {
            let name = w!("TaskbandHWND");
            let band = GetPropW(r, name);
            if !band.is_invalid() && GetPropW(h, name) != band {
                _ = SetPropW(h, name, Some(band));
            }
        }
    }
}

pub fn start(tx: Tx) {
    thread("tray", move || unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(hear), hInstance: module.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        if RegisterClassW(&class) == 0 {
            return eprintln!("The tray could not be opened: {}", Error::from_thread());
        }
        let (on, letters) = mpsc::channel::<Letter>();
        thread("tray to Windows", move || letters.into_iter().for_each(Letter::deliver));
        TRAY.set(Some(Tray { items: vec![], tx, told: true, on }));
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None) else { return };
        // Programs from the store have fewer rights than this one.
        _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        stand_in_front(h);
        SetTimer(Some(h), 1, 1000, None);
        // Asks everyone to say again which icon they have.
        _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Press {
    Left,
    Double,
    Right,
}

/// Tells a program that its icon was clicked, the way Windows does.
pub fn press(t: Target, how: Press) {
    if t.hwnd == 0 || super::desk::looking_only() {
        return;
    }
    const SELECT: u32 = WM_USER;
    let (first, then): (&[u32], u32) = match how {
        Press::Left => (&[WM_LBUTTONDOWN, WM_LBUTTONUP], SELECT),
        Press::Double => (&[WM_LBUTTONDBLCLK, WM_LBUTTONUP], 0),
        Press::Right => (&[WM_RBUTTONDOWN, WM_RBUTTONUP], WM_CONTEXTMENU),
    };
    unsafe {
        let h = HWND(t.hwnd as *mut c_void);
        let (mut p, mut pid) = (POINT::default(), 0);
        _ = GetCursorPos(&mut p);
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Its menu has to come to the front.
        _ = AllowSetForegroundWindow(pid);
        for &m in first.iter().chain((then != 0 && t.version >= 3).then_some(&then)) {
            let (w, l) = if t.version >= 4 { ((p.x as u16 as usize) | (p.y as u16 as usize) << 16, (m as isize) | (t.id as u16 as isize) << 16) } else { (t.id as usize, m as isize) };
            _ = PostMessageW(Some(h), t.message, WPARAM(w), LPARAM(l));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(what: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, what);
        put(8 + 4, 0x1234);
        put(8 + 8, 7);
        put(8 + 12, flags);
        put(8 + 16, 0x8001);
        put(8 + 800, 4);
        for (i, c) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    #[test]
    fn icons_come_change_and_go() {
        let mut t = Tray { items: vec![], tx: async_channel::unbounded().0, told: true, on: mpsc::channel().0 };
        assert!(t.hear(Said(&said(0, 1 | 4, "Zażółć"))));
        assert!(t.hear(Said(&said(4, 0, ""))));
        assert!(t.hear(Said(&said(1, 4, "Second"))));
        assert_eq!((t.items.len(), t.items[0].tip.as_str()), (1, "Second"));
        assert_eq!(t.items[0].target, Target { hwnd: 0x1234, id: 7, message: 0x8001, version: 4 });
        assert!(t.hear(Said(&said(2, 0, ""))));
        assert!(t.items.is_empty() && !t.hear(Said(&said(2, 0, ""))));
        assert!(!t.hear(Said(&[1, 2, 3])));
    }

    #[test]
    fn half_solid_points_are_found() {
        assert_eq!(solid([0; 3], [255; 3])[3], 0);
        assert_eq!(solid([10, 20, 30], [10, 20, 30]), [10, 20, 30, 255]);
        assert_eq!(solid([0, 0, 128], [127, 127, 255]), [0, 0, 255, 128]);
    }
}
