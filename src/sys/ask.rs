//! What only the shell of Windows can show: its own menu for files, their properties, and
//! the choice of a program. All of it may be slow or load the code of other programs, so each
//! runs on a thread of its own with a window nobody sees.

use super::act::{self, Stop};
use super::{com_shell, drag, thread, wide};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCSTR, PCWSTR, Result, w};

thread_local! {
    /// The menu that is open; it draws some of its lines by itself.
    static MENU: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) };
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR)
        && let Some(menu) = MENU.with_borrow(Clone::clone)
    {
        unsafe {
            if let Ok(third) = menu.cast::<IContextMenu3>() {
                let mut answer = LRESULT(0);
                if third.HandleMenuMsg2(m, w, l, Some(&mut answer)).is_ok() {
                    return answer;
                }
            } else if menu.HandleMenuMsg(m, w, l).is_ok() {
                return LRESULT(0);
            }
        }
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Keeps the thread listening while something it opened is still alive.
fn listen(least: Duration, busy: impl Fn() -> bool) {
    let begun = Instant::now();
    let mut m = MSG::default();
    unsafe {
        while begun.elapsed() < least || busy() {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            _ = MsgWaitForMultipleObjects(None, false, 250, QS_ALLINPUT);
        }
    }
}

/// Takes the words for what went wrong.
pub type Say = Box<dyn FnOnce(String) + Send>;

/// Runs `f` with a window for the shell to hang its own on, above ours.
fn beside(owner: isize, say: Say, f: impl FnOnce(HWND) -> std::result::Result<(), Stop> + Send + 'static) {
    thread("shell", move || unsafe {
        com_shell();
        // Whatever the shell starts counts itself in here until it is done.
        let mut count = 0;
        let count = &raw mut count;
        let mut life = None;
        if SHCreateThreadRef(count, &mut life).is_ok() {
            _ = SHSetThreadRef(life.as_ref());
        }
        let alone = count.read_volatile();
        let run = || -> std::result::Result<(), Stop> {
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("GroundswellShell"), ..Default::default() };
            RegisterClassW(&class);
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, Some(HWND(owner as *mut _)), None, Some(module.into()), None)?;
            let done = f(h);
            listen(Duration::from_secs(2), || count.read_volatile() > alone);
            _ = DestroyWindow(h);
            done
        };
        if let Some(why) = run().err().and_then(Stop::say) {
            say(why);
        }
        _ = SHSetThreadRef(None);
    });
}

/// The menu of Windows for these files, at the pointer.
pub fn menu(owner: isize, files: Vec<PathBuf>, folder: PathBuf, say: Say) {
    beside(owner, say, move |h| unsafe {
        let items = act::items(&files)?;
        let menu: IContextMenu = items.BindToHandler(None, &BHID_SFUIObject)?;
        let popup = CreatePopupMenu()?;
        let run = || -> Result<()> {
            const FIRST: u32 = 1;
            let more = if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 { CMF_EXTENDEDVERBS } else { CMF_NORMAL };
            menu.QueryContextMenu(popup, 0, FIRST, 0x7FFF, CMF_EXPLORE | more).ok()?;
            MENU.set(menu.cast().ok());
            let mut at = POINT::default();
            GetCursorPos(&mut at)?;
            // Otherwise the menu would stay when somebody clicks elsewhere.
            _ = SetForegroundWindow(h);
            let picked = TrackPopupMenuEx(popup, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, h, None);
            MENU.set(None);
            _ = SetForegroundWindow(HWND(owner as *mut _));
            if picked.0 <= 0 {
                return Ok(());
            }
            let verb = picked.0 as usize - FIRST as usize;
            let dir = wide(&folder.to_string_lossy());
            let call = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                hwnd: h,
                lpVerb: PCSTR(verb as *const u8),
                lpVerbW: PCWSTR(verb as *const u16),
                lpDirectoryW: dir.ptr(),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: at,
                ..Default::default()
            };
            menu.InvokeCommand(&call as *const _ as *const CMINVOKECOMMANDINFO)
        };
        let done = run();
        _ = DestroyMenu(popup);
        Ok(done?)
    });
}

pub fn properties(owner: isize, files: Vec<PathBuf>, say: Say) {
    beside(owner, say, move |h| unsafe {
        act::items(&files)?;
        match &files[..] {
            [one] => SHObjectProperties(Some(h), SHOP_FILEPATH, wide(&one.to_string_lossy()).ptr(), PCWSTR::null()).ok()?,
            all => SHMultiFileProperties(&drag::data(all)?, 0)?,
        }
        Ok(())
    });
}

/// Lets the person choose a program for a file.
pub fn open_with(owner: isize, file: PathBuf, say: Say) {
    beside(owner, say, move |h| unsafe {
        act::items(std::slice::from_ref(&file))?;
        let file = wide(&file.to_string_lossy());
        SHOpenWithDialog(Some(h), &OPENASINFO { pcszFile: file.ptr(), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION })?;
        Ok(())
    });
}

/// Opens a file the way a double click in the Explorer does, in its own folder.
pub fn open(file: PathBuf, say: Say) {
    beside(0, say, move |h| unsafe {
        act::items(std::slice::from_ref(&file))?;
        let folder = wide(&file.parent().unwrap_or(&file).to_string_lossy());
        let done = ShellExecuteW(None, PCWSTR::null(), wide(&file.to_string_lossy()).ptr(), None, folder.ptr(), SW_SHOWNORMAL);
        // Without a program for it, the person may choose one.
        if done.0 as usize == 31 {
            let file = wide(&file.to_string_lossy());
            SHOpenWithDialog(Some(h), &OPENASINFO { pcszFile: file.ptr(), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION })?;
        }
        Ok(())
    });
}

/// A terminal in this folder: the new one of Windows, or the old one where it is missing.
pub fn terminal(folder: PathBuf) {
    thread("terminal", move || {
        let new = std::process::Command::new("wt.exe").args(["-d", "."]).current_dir(&folder).spawn();
        if new.is_err() {
            use std::os::windows::process::CommandExt;
            // A console of its own.
            if let Err(e) = std::process::Command::new("powershell.exe").current_dir(&folder).creation_flags(0x10).spawn() {
                eprintln!("No terminal: {e}");
            }
        }
    });
}
