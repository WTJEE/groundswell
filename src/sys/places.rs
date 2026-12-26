//! The folders everybody has, and the drives.

use super::{com_shell, thread, wide};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub symbol: &'static str,
    pub path: PathBuf,
}

/// Home and the folders in it, wherever they were moved to.
pub fn usual() -> Vec<Place> {
    [
        (&FOLDERID_Profile, "Home", "home"),
        (&FOLDERID_Desktop, "Desktop", "desktop"),
        (&FOLDERID_Documents, "Documents", "file"),
        (&FOLDERID_Downloads, "Downloads", "download"),
        (&FOLDERID_Pictures, "Pictures", "image"),
        (&FOLDERID_Music, "Music", "songs"),
        (&FOLDERID_Videos, "Videos", "film"),
    ]
    .into_iter()
    .filter_map(|(id, name, symbol)| unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_hstring().to_os_string().into();
        CoTaskMemFree(Some(p.0 as *const _));
        Some(Place { name: name.into(), symbol, path })
    })
    .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub name: String,
    pub path: PathBuf,
    pub free: u64,
    pub total: u64,
    /// It can be pulled out.
    pub loose: bool,
}

/// All drives with something in them. May wait for a sleeping disk or a far computer.
pub fn drives() -> Vec<Drive> {
    let there = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| there >> i & 1 == 1)
        .filter_map(|i| unsafe {
            let letter = (b'A' + i) as char;
            let root = wide(&format!("{letter}:\\"));
            let (mut label, mut free, mut total) = ([0u16; 64], 0, 0);
            GetDiskFreeSpaceExW(root.ptr(), Some(&mut free), Some(&mut total), None).ok()?;
            _ = GetVolumeInformationW(root.ptr(), Some(&mut label), None, None, None, None);
            let end = label.iter().position(|c| *c == 0).unwrap_or(0);
            let label = String::from_utf16_lossy(&label[..end]);
            // 2 is a stick or a card, 5 a disc.
            let loose = matches!(GetDriveTypeW(root.ptr()), 2 | 5);
            let name = if label.is_empty() { format!("{} ({letter}:)", if loose { "Removable" } else { "Disk" }) } else { format!("{label} ({letter}:)") };
            Some(Drive { name, path: format!("{letter}:\\").into(), free, total, loose })
        })
        .collect()
}

thread_local! {
    static TELL: RefCell<Option<Box<dyn Fn(Vec<Drive>)>>> = const { RefCell::new(None) };
}

/// Look again; sent by `refresh`.
const AGAIN: u32 = WM_APP + 1;

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        // Something came (0x8000) or went (0x8004). Several of these come at once.
        WM_DEVICECHANGE if matches!(w.0, 0x8000 | 0x8004) => unsafe { _ = SetTimer(Some(h), 1, 400, None) },
        AGAIN => unsafe { _ = SetTimer(Some(h), 1, 50, None) },
        WM_TIMER => {
            unsafe { _ = KillTimer(Some(h), 1) };
            TELL.with_borrow(|t| t.as_ref().map(|t| t(drives())));
        }
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
}

/// Tells about the drives now, when one comes or goes, and after `refresh`. Windows sends word
/// of them to windows only, so there is one that nobody sees.
pub fn watch(tell: impl Fn(Vec<Drive>) + Send + 'static) {
    thread("drives", move || unsafe {
        com_shell();
        tell(drives());
        TELL.set(Some(Box::new(tell)));
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("GroundswellDrives"), ..Default::default() };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None) else { return };
        WINDOW.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Free space may have changed.
pub fn refresh() {
    let h = WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    if h != 0 {
        unsafe { _ = PostMessageW(Some(HWND(h as *mut _)), AGAIN, WPARAM(0), LPARAM(0)) };
    }
}
