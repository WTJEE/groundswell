//! Hands a folder to a window of Files that is open already, which is quicker than a new one
//! and takes no more memory.

use super::{apps, thread};
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

const KIND: usize = 0x6E5_F01D;
/// No path is longer than that.
const LONGEST: usize = 32 << 10;

static TELL: OnceLock<Box<dyn Fn(PathBuf) + Send + Sync>> = OnceLock::new();

/// Hangs on the window of Files and says where its letter box is. Tests have their own.
fn sign() -> PCWSTR {
    if std::env::var_os("GROUNDSWELL_HOME").is_some() { w!("GroundswellFilesTest") } else { w!("GroundswellFiles") }
}

unsafe extern "system" fn got(h: HWND, m: u32, a: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_COPYDATA {
        return unsafe { DefWindowProcW(h, m, a, l) };
    }
    // SAFETY: Windows copied it here and says how long it is.
    let path = unsafe {
        let c = &*(l.0 as *const COPYDATASTRUCT);
        let n = c.cbData as usize / 2;
        if c.dwData != KIND || n == 0 || n > LONGEST || c.lpData.is_null() {
            return LRESULT(0);
        }
        PathBuf::from(OsString::from_wide(&(0..n).map(|i| (c.lpData as *const u16).add(i).read_unaligned()).collect::<Vec<_>>()))
    };
    if let Some(tell) = TELL.get() {
        tell(path);
    }
    LRESULT(1)
}

/// Takes folders for this window from now on.
pub fn listen(window: isize, tell: impl Fn(PathBuf) + Send + Sync + 'static) {
    if TELL.set(Box::new(tell)).is_err() {
        return;
    }
    thread("mail", move || unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(got), lpszClassName: w!("GroundswellMail"), ..Default::default() };
        RegisterClassW(&class);
        let Ok(b) = CreateWindowExW(Default::default(), class.lpszClassName, None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return };
        if SetPropW(HWND(window as *mut c_void), sign(), Some(HANDLE(b.0))).is_err() {
            return;
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

/// Windows of Files on this desktop with their letter boxes, the one used last first.
fn boxes() -> Vec<(HWND, HWND)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let b = GetPropW(h, sign());
            let mut cloaked = 0u32;
            _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &raw mut cloaked as *mut c_void, 4);
            if !b.0.is_null() && IsWindowVisible(h).as_bool() && cloaked == 0 {
                (*(l.0 as *mut Vec<(HWND, HWND)>)).push((h, HWND(b.0)));
            }
        }
        true.into()
    }
    let mut all: Vec<(HWND, HWND)> = vec![];
    unsafe { _ = EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Shows this folder in a window that is open. False if there is none.
pub fn give(path: &Path) -> bool {
    let mut text: Vec<u16> = path.as_os_str().encode_wide().collect();
    let letter = COPYDATASTRUCT { dwData: KIND, cbData: text.len() as u32 * 2, lpData: text.as_mut_ptr() as *mut c_void };
    boxes().into_iter().any(|(h, b)| {
        let mut taken = 0;
        unsafe { SendMessageTimeoutW(b, WM_COPYDATA, WPARAM(0), LPARAM(&raw const letter as isize), SMTO_ABORTIFHUNG, 1000, Some(&mut taken)) };
        if taken == 1 && !crate::app::away() {
            apps::show(h.0 as isize);
        }
        taken == 1
    })
}
