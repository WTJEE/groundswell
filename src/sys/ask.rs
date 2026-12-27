//! What only the shell of Windows knows: what other programs offer for files, and which of
//! them can open one. We show it in menus of our own. All of it may be slow or load the code of
//! other programs, so each runs on a thread of its own with a window nobody sees.

use super::act::{self, Stop};
use super::{Pixels, com_shell, drag, icons, thread, wide};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCSTR, PCWSTR, PSTR, PWSTR, Result, w};

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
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

/// One line of a menu that other programs made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    pub id: u32,
    pub label: String,
    pub picture: Option<Pixels>,
    pub below: Vec<Extra>,
    /// It can be chosen now.
    pub able: bool,
    /// It has a tick.
    pub on: bool,
    /// Only a line between others.
    pub rule: bool,
}

/// Takes the lines once they are known.
pub type Tell = Box<dyn FnOnce(Vec<Extra>) + Send>;

/// Stands for the choice among all programs, which only Windows can offer.
pub const OTHER: u32 = u32::MAX;

/// Waits for somebody to choose, while the shell goes on working. None if the menu was closed.
fn chosen(from: &mpsc::Receiver<u32>) -> Option<u32> {
    let mut m = MSG::default();
    loop {
        match from.try_recv() {
            Ok(id) => return Some(id),
            Err(mpsc::TryRecvError::Disconnected) => return None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        unsafe {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            _ = MsgWaitForMultipleObjects(None, false, 30, QS_ALLINPUT);
        }
    }
}

/// Without the marks for keys, and without the name of a key behind it.
fn plain(label: &str) -> String {
    let label = label.split('\t').next().unwrap_or_default();
    let mut out = String::new();
    let mut all = label.chars();
    while let Some(c) = all.next() {
        // Two of them stand for one that is meant.
        out.extend(if c == '&' { all.next() } else { Some(c) });
    }
    out.trim().to_string()
}

/// No lines at the ends, and never two in a row.
fn tidy(all: Vec<Extra>) -> Vec<Extra> {
    let mut out: Vec<Extra> = vec![];
    for l in all {
        if !l.rule || out.last().is_some_and(|b| !b.rule) {
            out.push(l);
        }
    }
    if out.last().is_some_and(|l| l.rule) {
        out.pop();
    }
    out
}

/// What our own menu has already, and what would lead into the Explorer.
const OURS: [&str; 16] = ["open", "cut", "copy", "paste", "pastelink", "delete", "rename", "properties", "copyaspath", "opennewwindow", "opennewtab", "opennewprocess", "openas", "pintohome", "pintohomefile", "explore"];

/// Reads a menu that is never shown.
unsafe fn read(menu: &IContextMenu, popup: HMENU, first: u32, deep: usize) -> Vec<Extra> {
    let mut out = vec![];
    unsafe {
        for i in 0..GetMenuItemCount(Some(popup)).max(0) as u32 {
            let mut text = [0u16; 400];
            let mut it = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP, dwTypeData: PWSTR(text.as_mut_ptr()), cch: text.len() as u32 - 1, ..Default::default() };
            if GetMenuItemInfoW(popup, i, true, &mut it).is_err() {
                continue;
            }
            if it.fType.contains(MFT_SEPARATOR) {
                out.push(Extra { rule: true, ..Default::default() });
                continue;
            }
            let has = |s: MENU_ITEM_STATE| it.fState.0 & s.0 != 0;
            let mut verb = [0u16; 128];
            if it.wID >= first && it.hSubMenu.is_invalid() && menu.GetCommandString((it.wID - first) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as *mut u8), verb.len() as u32 - 1).is_ok() {
                let end = verb.iter().position(|c| *c == 0).unwrap_or(0);
                let verb = String::from_utf16_lossy(&verb[..end]).to_lowercase();
                if OURS.contains(&verb.as_str()) {
                    continue;
                }
            }
            let end = text.iter().position(|c| *c == 0).unwrap_or(0);
            let label = plain(&String::from_utf16_lossy(&text[..end]));
            if label.is_empty() {
                continue;
            }
            let below = if it.hSubMenu.is_invalid() || deep == 0 {
                vec![]
            } else {
                // Many fill it only when it is about to be seen.
                let (w, l) = (WPARAM(it.hSubMenu.0 as usize), LPARAM(i as isize));
                if let Ok(third) = menu.cast::<IContextMenu3>() {
                    _ = third.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, None);
                } else if let Ok(second) = menu.cast::<IContextMenu2>() {
                    _ = second.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
                }
                read(menu, it.hSubMenu, first, deep - 1)
            };
            if !it.hSubMenu.is_invalid() && below.is_empty() {
                continue;
            }
            // Small numbers stand for pictures of Windows, and one for a program that draws it itself.
            let picture = (!(-1..=16).contains(&(it.hbmpItem.0 as isize))).then(|| icons::of_bitmap(it.hbmpItem)).flatten();
            out.push(Extra { id: it.wID, label, picture, below, able: !has(MFS_DISABLED), on: has(MFS_CHECKED), rule: false });
        }
    }
    tidy(out)
}

/// What other programs offer for these files. Send the number of the line somebody chooses,
/// or drop the sender.
pub fn extras(owner: isize, files: Vec<PathBuf>, folder: PathBuf, tell: Tell, say: Say) -> mpsc::Sender<u32> {
    let (choose, choice) = mpsc::channel();
    beside(owner, say, move |h| unsafe {
        let items = act::items(&files)?;
        let menu: IContextMenu = items.BindToHandler(None, &BHID_SFUIObject)?;
        let popup = CreatePopupMenu()?;
        let run = || -> Result<()> {
            const FIRST: u32 = 1;
            let more = if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 { CMF_EXTENDEDVERBS } else { CMF_NORMAL };
            menu.QueryContextMenu(popup, 0, FIRST, 0x7FFF, CMF_EXPLORE | more).ok()?;
            tell(read(&menu, popup, FIRST, 3));
            let Some(id) = chosen(&choice).filter(|id| *id >= FIRST) else { return Ok(()) };
            let mut at = POINT::default();
            GetCursorPos(&mut at)?;
            let verb = (id - FIRST) as usize;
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
    choose
}

/// The programs that can open a file, those that are made for it first.
pub fn programs(owner: isize, file: PathBuf, side: u32, tell: Tell, say: Say) -> mpsc::Sender<u32> {
    let (choose, choice) = mpsc::channel();
    beside(owner, say, move |h| unsafe {
        act::items(std::slice::from_ref(&file))?;
        let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut all: Vec<IAssocHandler> = vec![];
        let mut names: Vec<String> = vec![];
        let mut lines = vec![vec![], vec![]];
        for (which, filter) in [ASSOC_FILTER_RECOMMENDED, ASSOC_FILTER_NONE].into_iter().enumerate() {
            let Ok(some) = SHAssocEnumHandlers(wide(&ext).ptr(), filter) else { continue };
            loop {
                let mut one = [None];
                if some.Next(&mut one, None).is_err() {
                    break;
                }
                let Some(one) = one[0].take() else { break };
                let text = |p: Result<PWSTR>| p.ok().map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                });
                let (Some(label), Some(place)) = (text(one.GetUIName()), text(one.GetName())) else { continue };
                if label.is_empty() || names.contains(&label) || all.len() >= 40 {
                    continue;
                }
                let sizes = icons::Sizes(side, side);
                let picture = icons::load(&place, sizes).or_else(|| icons::load(&format!("shell:AppsFolder\\{place}"), sizes)).map(|i| i.small);
                lines[which].push(Extra { id: all.len() as u32, label: label.clone(), picture, able: true, ..Default::default() });
                names.push(label);
                all.push(one);
            }
        }
        let (more, mut first) = (lines.pop().unwrap_or_default(), lines.pop().unwrap_or_default());
        if !more.is_empty() {
            first.push(Extra { label: "More programs".into(), below: more, able: true, ..Default::default() });
        }
        if !first.is_empty() {
            first.push(Extra { rule: true, ..Default::default() });
        }
        first.push(Extra { id: OTHER, label: "Choose what always opens it…".into(), able: true, ..Default::default() });
        tell(first);
        match chosen(&choice) {
            Some(OTHER) => {
                let file = wide(&file.to_string_lossy());
                SHOpenWithDialog(Some(h), &OPENASINFO { pcszFile: file.ptr(), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION })?;
            }
            Some(id) => {
                if let Some(one) = all.get(id as usize) {
                    one.Invoke(&drag::data(std::slice::from_ref(&file))?)?;
                }
            }
            None => {}
        }
        Ok(())
    });
    choose
}

/// Who may do what with a file. This page of Windows is the only one that is not ours, because
/// a mistake in it could lock somebody out.
pub fn permissions(owner: isize, file: PathBuf, say: Say) {
    beside(owner, say, move |h| unsafe {
        act::items(std::slice::from_ref(&file))?;
        SHObjectProperties(Some(h), SHOP_FILEPATH, wide(&file.to_string_lossy()).ptr(), w!("Security")).ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_the_marks_for_keys() {
        assert_eq!([r"&Open with Q&&A", "Cu&t\tCtrl+X", "End&", " 7-Zip "].map(plain), ["Open with Q&A", "Cut", "End", "7-Zip"]);
    }

    #[test]
    fn a_menu_has_no_loose_ends() {
        let (rule, line) = (Extra { rule: true, ..Default::default() }, Extra { label: "a".into(), ..Default::default() });
        let all = vec![rule.clone(), line.clone(), rule.clone(), rule.clone(), line.clone(), rule.clone()];
        assert_eq!(tidy(all), [line.clone(), rule, line]);
        assert_eq!(tidy(vec![Extra { rule: true, ..Default::default() }]), []);
    }

    /// Asks the programs of this computer, which are others everywhere. Chooses nothing.
    #[test]
    #[ignore = "loads what other programs put into the menu"]
    fn what_others_offer() {
        for what in [r"C:\Windows", r"C:\Windows\win.ini"] {
            for with in [false, true] {
                let begun = Instant::now();
                let (tx, rx) = mpsc::channel();
                let tell: Tell = Box::new(move |l| _ = tx.send(l));
                let say: Say = Box::new(|why| println!("{why}"));
                let keep = if with { programs(0, what.into(), 18, tell, say) } else { extras(0, vec![what.into()], r"C:\".into(), tell, say) };
                println!("{what} {:?}", rx.recv_timeout(Duration::from_secs(20)).map(|l| {
                    let show = |l: &Extra| format!("{}{}{}", l.label, if l.picture.is_some() { " *" } else { "" }, if l.below.is_empty() { String::new() } else { format!(" > {}", l.below.len()) });
                    l.iter().map(show).collect::<Vec<_>>()
                }));
                println!("  {:?}", begun.elapsed());
                drop(keep);
            }
        }
    }
}
