//! Notices what is copied. Text stays in memory only, and what a program marks as secret,
//! such as a password, is left alone. Pictures count only if they come from a program that
//! takes pictures of the screen.

use super::shots::{Ask, Do, Raw};
use super::{Event, Tx, dib, thread, wide};
use std::cell::RefCell;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PWSTR, w};

/// Marks what Groundswell copied itself.
const OWN: &str = "Groundswell";
/// How often a clipboard that someone else holds is asked again, always after a longer pause.
const TRIES: u32 = 7;

struct Ears {
    tx: Tx,
    shots: Ask,
    /// The program that copied, as long as nothing was read.
    from: Option<String>,
    tries: u32,
}

thread_local! {
    static EARS: RefCell<Option<Ears>> = const { RefCell::new(None) };
}

enum Found {
    Text(String),
    Picture(Raw),
}

unsafe fn data<T: Copy>(format: u32, limit: usize) -> Option<Vec<T>> {
    unsafe {
        let h = HGLOBAL(GetClipboardData(format).ok()?.0);
        let p = GlobalLock(h) as *const T;
        if p.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(p, (GlobalSize(h) / size_of::<T>()).min(limit)).to_vec();
        _ = GlobalUnlock(h);
        Some(out)
    }
}

fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(wide(name).ptr()) }
}

fn has(format: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

/// The file name of the program that owns the clipboard, without its ending.
fn owner() -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetClipboardOwner().ok()?, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut name, mut n) = ([0u16; 512], 512);
        let got = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut n);
        _ = CloseHandle(p);
        got.ok()?;
        let path = String::from_utf16_lossy(&name[..n as usize]).to_lowercase();
        Some(path.rsplit('\\').next()?.trim_end_matches(".exe").to_string())
    }
}

/// Whether a copied picture is one of the screen. `more` says that text, files or a part of
/// a page came with it. Print Screen is Windows itself, and then nobody owns the clipboard.
fn of_the_screen(from: Option<&str>, more: bool) -> bool {
    const TAKERS: [&str; 24] = [
        "snippingtool", "screenclippinghost", "screensketch", "shellexperiencehost", "sharex", "greenshot", "lightshot", "flameshot", "snipaste", "picpick", "ksnip", "gyazo", "gyazowin", "snagit32", "snagitcapture", "snagiteditor", "fscapture", "screenpresso", "monosnap", "hprsnap8", "gamebar", "nvidia overlay", "pixpin", "spectacle",
    ];
    match from {
        Some(name) => TAKERS.contains(&name),
        None => !more,
    }
}

/// None if someone else holds the clipboard at the moment.
fn read(hwnd: HWND, from: Option<&str>) -> Option<Option<Found>> {
    let (png, dib, dib5, text) = (format("PNG"), CF_DIB.0 as u32, CF_DIBV5.0 as u32, CF_UNICODETEXT.0 as u32);
    let more = has(text) || has(CF_HDROP.0 as u32) || has(format("HTML Format")) || has(format("Rich Text Format"));
    let picture = super::shots::on() && !has(format(OWN)) && (has(png) || has(dib) || has(dib5)) && of_the_screen(from, more);
    if !picture && !has(text) {
        return Some(None);
    }
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        // Only now nobody can put something else there between the question and the answer.
        // What cannot be read counts as a no.
        let history = format("CanIncludeInClipboardHistory");
        let refused = has(history) && data::<u32>(history, 1).is_none_or(|v| v.first().is_none_or(|n| *n == 0));
        let secret = refused || has(format("ExcludeClipboardContentFromMonitorProcessing")) || has(format("Clipboard Viewer Ignore"));
        let found = if secret {
            None
        } else if picture {
            // A part of a picture that is too large would be of no use.
            let fits = |f| has(f) && GetClipboardData(f).is_ok_and(|h| GlobalSize(HGLOBAL(h.0)) <= dib::BYTES);
            let whole = |f| fits(f).then(|| data::<u8>(f, dib::BYTES)).flatten();
            whole(png).map(Raw::Png).or_else(|| whole(dib).or_else(|| whole(dib5)).map(Raw::Dib)).map(Found::Picture)
        } else {
            data::<u16>(text, 100_000).map(|t| Found::Text(String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())])))
        };
        _ = CloseClipboard();
        Some(found)
    }
}

/// Reads what is new, or comes back later if the clipboard is in use.
fn listen(hwnd: HWND, new: bool) {
    EARS.with_borrow_mut(|e| {
        let Some(e) = e else { return };
        if new {
            // Its owner may be gone by the time the clipboard is free.
            (e.from, e.tries) = (owner(), 0);
        }
        unsafe { _ = KillTimer(Some(hwnd), 1) };
        match read(hwnd, e.from.as_deref()) {
            None if e.tries < TRIES => {
                e.tries += 1;
                unsafe { SetTimer(Some(hwnd), 1, 20 << e.tries, None) };
            }
            Some(Some(Found::Text(t))) if !t.trim().is_empty() => _ = e.tx.send_blocking(Event::Copied(t)),
            Some(Some(Found::Picture(p))) => e.shots.send(Do::Taken(p)),
            _ => {}
        }
    });
}

unsafe extern "system" fn proc(hwnd: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CLIPBOARDUPDATE => listen(hwnd, true),
        WM_TIMER => listen(hwnd, false),
        _ => return unsafe { DefWindowProcW(hwnd, m, w, l) },
    }
    LRESULT(0)
}

pub fn start(tx: Tx, shots: Ask) {
    thread("clipboard", move || hear(tx, shots));
}

fn hear(tx: Tx, shots: Ask) {
    unsafe {
        EARS.set(Some(Ears { tx, shots, from: None, tries: 0 }));
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("GroundswellClipboard"), ..Default::default() };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), class.lpszClassName, None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None) else { return };
        _ = AddClipboardFormatListener(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

/// Copies a picture because its owner asked for it. Waits a little for a busy clipboard, so
/// this is nothing for the interface.
pub fn put(png: Option<&[u8]>, dib: &[u8]) -> bool {
    let png = png.map(|p| (format("PNG"), p));
    let all: Vec<_> = [Some((CF_DIB.0 as u32, dib)), png, Some((format(OWN), &[1][..]))].into_iter().flatten().collect();
    unsafe {
        // Windows wants someone to own what is copied. The contents outlive the window.
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return false };
        let done = write(Some(h), &all);
        _ = DestroyWindow(h);
        done
    }
}

fn write(owner: Option<HWND>, all: &[(u32, &[u8])]) -> bool {
    unsafe {
        let open = (0..12).any(|i| {
            std::thread::sleep(Duration::from_millis(i * 8));
            OpenClipboard(owner).is_ok()
        });
        let give = |format: u32, bytes: &[u8]| -> windows::core::Result<()> {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let p = GlobalLock(memory) as *mut u8;
            if p.is_null() {
                _ = GlobalFree(Some(memory));
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            _ = GlobalUnlock(memory);
            SetClipboardData(format, Some(HANDLE(memory.0))).map(drop).inspect_err(|_| _ = GlobalFree(Some(memory)))
        };
        let done = open && EmptyClipboard().is_ok() && all.iter().all(|(format, bytes)| give(*format, bytes).is_ok());
        if open {
            _ = CloseClipboard();
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::{CF_DIB, CF_UNICODETEXT, hear, of_the_screen, put, write};
    use crate::keep::Shots as Conf;
    use crate::sys::dib::Picture;
    use crate::sys::shots::{self, News};
    use crate::sys::{Event, wide};
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowStationW(name: *const u16, flags: u32, access: u32, security: *const c_void) -> isize;
        fn SetProcessWindowStation(station: isize) -> i32;
        fn GetProcessWindowStation() -> isize;
        fn CreateDesktopW(name: *const u16, device: *const u16, mode: *const c_void, flags: u32, access: u32, security: *const c_void) -> isize;
        fn SetThreadDesktop(desktop: isize) -> i32;
        fn GetThreadDesktop(thread: u32) -> isize;
        fn GetUserObjectInformationW(of: isize, what: i32, to: *mut c_void, size: u32, needed: *mut u32) -> i32;
    }

    fn name(of: isize) -> String {
        let mut s = [0u16; 128];
        assert_ne!(unsafe { GetUserObjectInformationW(of, 2, s.as_mut_ptr() as *mut c_void, 256, std::ptr::null_mut()) }, 0);
        String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap()])
    }

    /// Moves this thread to a desktop nobody sees. Panics rather than stay where the owner is.
    fn hide(desktop: isize) {
        unsafe {
            assert_ne!(SetThreadDesktop(desktop), 0);
            assert_eq!(name(GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId())), "groundswell-test");
            assert_ne!(name(GetProcessWindowStation()).to_lowercase(), "winsta0");
        }
    }

    /// The whole way through a real clipboard, but not the one of whoever sits here: every
    /// window station has its own. Moves the process there, so it runs alone.
    #[test]
    #[ignore = "run it alone: it moves the process to a window station of its own"]
    fn through_a_clipboard_of_its_own() {
        let desktop = unsafe {
            let station = CreateWindowStationW(std::ptr::null(), 0, 0x37F, std::ptr::null());
            assert!(station != 0 && name(station).to_lowercase() != "winsta0");
            assert_ne!(SetProcessWindowStation(station), 0);
            CreateDesktopW(wide("groundswell-test").ptr().0, std::ptr::null(), std::ptr::null(), 0, 0x1FF, std::ptr::null())
        };
        assert_ne!(desktop, 0);
        hide(desktop);
        let dir = std::env::temp_dir().join(format!("groundswell-clip-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let ask = shots::start_in(tx.clone(), Conf::default(), 1.0, Some(dir.clone()), vec![]);
        std::thread::spawn(move || {
            hide(desktop);
            hear(tx, ask);
        });
        std::thread::sleep(Duration::from_millis(400));
        let next = |what: &str| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(4) {
                match rx.try_recv() {
                    Ok(Event::Copied(text)) => return text,
                    Ok(Event::Shots(News::New(..))) => return "picture".into(),
                    _ => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            panic!("never came: {what}");
        };
        let picture = |v| Picture::new(300, 200, |x, y| [x as u8, y as u8, v]);
        // As Print Screen does it: a picture that nobody owns.
        assert!(write(None, &[(CF_DIB.0 as u32, &picture(1).dib())]));
        assert_eq!(next("the picture"), "picture");
        let words: Vec<u8> = "words\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(write(None, &[(CF_UNICODETEXT.0 as u32, &words)]));
        assert_eq!(next("the text"), "words");
        // What Groundswell copies itself is not new, and secrets are nobody's business.
        assert!(put(None, &picture(2).dib()));
        std::thread::sleep(Duration::from_millis(200));
        assert!(write(None, &[(CF_UNICODETEXT.0 as u32, &words), (super::format("CanIncludeInClipboardHistory"), &[0; 4])]));
        std::thread::sleep(Duration::from_millis(200));
        // Someone else is quicker and holds the clipboard for a while.
        let t = Instant::now();
        assert!(write(None, &[(CF_DIB.0 as u32, &picture(200).dib())]));
        unsafe { super::OpenClipboard(None).unwrap() };
        std::thread::sleep(Duration::from_millis(300));
        unsafe { super::CloseClipboard().unwrap() };
        assert_eq!(next("the last picture"), "picture");
        println!("{} milliseconds until it was free and read", t.elapsed().as_millis());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_pictures_of_the_screen_count() {
        assert!(of_the_screen(Some("snippingtool"), false));
        assert!(of_the_screen(Some("sharex"), true));
        // Print Screen, and a program that ended already.
        assert!(of_the_screen(None, false));
        assert!(!of_the_screen(None, true));
        assert!(!of_the_screen(Some("chrome"), false));
        assert!(!of_the_screen(Some("photoshop"), false));
    }
}
