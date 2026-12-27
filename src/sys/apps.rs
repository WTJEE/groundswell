//! Programs and their windows.
#![allow(non_snake_case, reason = "interfaces of Windows keep their names")]

use super::{Event, Tx, com_shell, thread, wide};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// A program that can be started.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// What Windows groups windows by.
    pub id: String,
    pub name: String,
    /// What to open to start it.
    pub open: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub id: String,
    pub title: String,
    pub exe: String,
    pub minimized: bool,
}

/// Everything that is open right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desktop {
    pub windows: Vec<Win>,
    pub front: isize,
    /// Screens that a film or a game fills completely.
    pub full: Vec<isize>,
}

impl Desktop {
    /// Whether nothing but titles differs.
    pub fn looks_like(&self, o: &Self) -> bool {
        let win = |a: &Win, b: &Win| (a.hwnd, a.minimized, &a.id) == (b.hwnd, b.minimized, &b.id);
        self.front == o.front && self.full == o.full && self.windows.len() == o.windows.len() && self.windows.iter().zip(&o.windows).all(|(a, b)| win(a, b))
    }
}

/// Tells which program a window or a shortcut belongs to, exactly as the taskbar does.
#[interface("de25675a-72de-44b4-9373-05170450c140")]
unsafe trait IApplicationResolver: IUnknown {
    unsafe fn GetAppIDForShortcut(&self, item: *mut c_void, id: *mut PWSTR) -> HRESULT;
    unsafe fn GetAppIDForShortcutObject(&self, link: *mut c_void, id: *mut PWSTR) -> HRESULT;
    unsafe fn GetAppIDForWindow(&self, hwnd: HWND, id: *mut PWSTR, a: *mut BOOL, b: *mut BOOL, c: *mut BOOL) -> HRESULT;
}

const RESOLVER: GUID = GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b);

fn resolver() -> Option<IApplicationResolver> {
    unsafe { CoCreateInstance(&RESOLVER, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER).ok() }
}

unsafe fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

pub fn exe_of(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buffer = [0u16; 1024];
        let mut n = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut n).is_ok();
        _ = CloseHandle(process);
        if ok { String::from_utf16_lossy(&buffer[..n as usize]) } else { String::new() }
    }
}

fn title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

pub fn class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

/// Whether the window belongs on a taskbar.
pub fn shown(hwnd: HWND) -> bool {
    cloak(hwnd) == Some(0)
}

/// Whether Windows itself keeps it out of sight, as it does with those on other desktops.
pub fn elsewhere(hwnd: HWND) -> bool {
    cloak(hwnd) == Some(DWM_CLOAKED_SHELL)
}

/// Who hides a window of a program, or nothing if it is another kind of window.
fn cloak(hwnd: HWND) -> Option<u32> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        let wanted = style.contains(WS_EX_APPWINDOW);
        if !wanted && (style.contains(WS_EX_TOOLWINDOW) || style.contains(WS_EX_NOACTIVATE) || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
            return None;
        }
        let mut hidden = 0u32;
        _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut hidden as *mut _ as *mut c_void, 4);
        (GetWindowTextLengthW(hwnd) > 0).then_some(hidden)
    }
}

/// A trial can be told to show only windows of some programs, so that nobody else is in its
/// pictures. Those may hide from every other taskbar.
fn only() -> Option<&'static [u32]> {
    static ONLY: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    ONLY.get_or_init(|| std::env::var("GROUNDSWELL_ONLY").ok().filter(|_| super::desk::looking_only()).map(|v| v.split(',').filter_map(|p| p.parse().ok()).collect())).as_deref()
}

/// Whether the window has a place on our bar.
fn listed(hwnd: HWND) -> bool {
    let Some(only) = only() else { return shown(hwnd) };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        only.contains(&pid) && IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0
    }
}

/// The windows that were used, the latest first, and all of them from top to bottom.
static USED: Mutex<Vec<isize>> = Mutex::new(vec![]);
static STACK: Mutex<Vec<isize>> = Mutex::new(vec![]);

/// The window that a dialog belongs to, or the window itself.
fn owner(h: HWND) -> isize {
    unsafe { GetAncestor(h, GA_ROOTOWNER) }.0 as isize
}

fn used(h: HWND) {
    let h = owner(h);
    let mut all = USED.lock().unwrap();
    all.retain(|u| *u != h);
    all.insert(0, h);
    all.truncate(300);
}

/// The open windows in the order in which they were used, and the one in use.
pub fn latest(windows: &[Win]) -> (Vec<isize>, isize) {
    let front = unsafe { GetForegroundWindow() };
    let there: Vec<isize> = windows.iter().map(|w| w.hwnd).filter(|h| unsafe { IsWindow(Some(hwnd(*h))) }.as_bool()).collect();
    if there.contains(&owner(front)) {
        used(front);
    }
    (crate::turns::order(&there, &USED.lock().unwrap(), &STACK.lock().unwrap()), owner(front))
}

struct Watcher {
    resolver: Option<IApplicationResolver>,
    known: HashMap<isize, (String, String)>,
}

impl Watcher {
    fn look(&mut self) -> Desktop {
        unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> BOOL {
            if listed(hwnd) {
                unsafe { &mut *(list.0 as *mut Vec<HWND>) }.push(hwnd);
            }
            true.into()
        }
        let mut found: Vec<HWND> = vec![];
        unsafe { _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)) };
        *STACK.lock().unwrap() = found.iter().map(|h| h.0 as isize).collect();
        // Top to bottom would change all the time; the handle stays.
        found.sort_by_key(|h| h.0 as isize);
        self.known.retain(|h, _| found.iter().any(|f| f.0 as isize == *h));
        let windows = found
            .iter()
            .map(|&h| {
                let (id, exe) = self.known.entry(h.0 as isize).or_insert_with(|| identify(self.resolver.as_ref(), h)).clone();
                Win { hwnd: h.0 as isize, id, exe, title: title(h), minimized: unsafe { IsIconic(h).as_bool() } }
            })
            .collect();
        let front = unsafe { GetForegroundWindow() };
        // What the user of the computer plays is no matter of a trial with windows of its own.
        let full = fills_screen(front).filter(|_| only().is_none());
        super::tab::FULL.store(full.is_some(), std::sync::atomic::Ordering::SeqCst);
        Desktop { windows, front: front.0 as isize, full: full.into_iter().collect() }
    }
}

fn identify(resolver: Option<&IApplicationResolver>, hwnd: HWND) -> (String, String) {
    let exe = exe_of(hwnd);
    let id = resolver.map_or(String::new(), |r| unsafe {
        let mut id = PWSTR::null();
        let mut no = [BOOL(0); 3];
        let [a, b, c] = &mut no;
        _ = r.GetAppIDForWindow(hwnd, &mut id, a, b, c);
        take(id)
    });
    (if id.is_empty() { exe.to_lowercase() } else { id }, exe)
}

/// The screen a window covers from edge to edge, if it does.
fn fills_screen(hwnd: HWND) -> Option<isize> {
    unsafe {
        if hwnd.is_invalid() || matches!(class(hwnd).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "XamlExplorerHostIslandWindow" | "ForegroundStaging") {
            return None;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        _ = GetMonitorInfoW(monitor, &mut info);
        GetWindowRect(hwnd, &mut r).ok()?;
        let m = info.rcMonitor;
        // The desktop shell's own surfaces cover the screen without being in the way.
        let own = exe_of(hwnd).to_lowercase();
        let shell = own.ends_with("\\explorer.exe") || own.ends_with("host.exe") && own.contains("\\systemapps\\");
        (!shell && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom).then_some(monitor.0 as isize)
    }
}

thread_local! {
    static TIMER: Cell<bool> = const { Cell::new(false) };
    static WATCHER: RefCell<Option<(Watcher, Desktop, Tx)>> = const { RefCell::new(None) };
}

const SOON: usize = 7;

unsafe extern "system" fn changed(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if (object != 0 || child != 0) && event != EVENT_SYSTEM_FOREGROUND || hwnd.is_invalid() {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        used(hwnd);
    }
    // Only windows of their own matter, not the parts inside them.
    if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd && event != EVENT_OBJECT_DESTROY {
        return;
    }
    if !TIMER.replace(true) {
        unsafe { SetTimer(None, SOON, 45, Some(due)) };
    }
}

unsafe extern "system" fn due(_: HWND, _: u32, id: usize, _: u32) {
    unsafe { _ = KillTimer(None, id) };
    TIMER.set(false);
    look();
}

fn look() {
    WATCHER.with(|w| {
        // Windows may deliver the timer while it still answers the look before.
        let Ok(mut w) = w.try_borrow_mut() else { return };
        let Some((watcher, last, tx)) = &mut *w else { return };
        let now = watcher.look();
        if now != *last {
            *last = now.clone();
            _ = tx.send_blocking(Event::Windows(now));
        }
    });
}

/// Reports windows as they come, go and change.
pub fn watch(tx: Tx) {
    thread("windows", move || unsafe {
        com_shell();
        WATCHER.set(Some((Watcher { resolver: resolver(), known: HashMap::new() }, Desktop::default(), tx)));
        look();
        for (from, to) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            SetWinEventHook(from, to, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
        // A film can go full screen without telling anyone.
        SetTimer(None, 0, 1500, Some(regular));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

unsafe extern "system" fn regular(_: HWND, _: u32, _: usize, _: u32) {
    look();
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

/// Brings a window to the front.
pub fn show(h: isize) {
    if super::desk::looking_only() {
        return;
    }
    unsafe {
        let h = hwnd(h);
        if IsIconic(h).as_bool() {
            // Windows of programs that run as administrator only listen to Windows itself.
            if !ShowWindowAsync(h, SW_RESTORE).as_bool() {
                SwitchToThisWindow(h, true);
            }
        }
        // One with an open question gets that to the front.
        let top = GetLastActivePopup(h);
        let h = if IsWindowVisible(top).as_bool() { top } else { h };
        if !SetForegroundWindow(h).as_bool() {
            // Windows only lets the program that got the last key do this.
            let key = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: flags, dwExtraInfo: super::keys::OWN, ..Default::default() } } };
            SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
            _ = SetForegroundWindow(h);
        }
    }
}

pub fn minimize(h: isize) {
    if super::desk::looking_only() {
        return;
    }
    unsafe { _ = ShowWindowAsync(hwnd(h), SW_MINIMIZE) };
}

/// Asks a window to close, as its own close button does.
pub fn close(h: isize) {
    if super::desk::looking_only() {
        return;
    }
    unsafe { _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Opens a program, a file or a page without making anyone wait.
pub fn open(what: &str, elevated: bool) {
    if super::desk::looking_only() {
        return;
    }
    let what = what.to_string();
    thread("open", move || {
        // The Explorer and the Task Manager mean ours, if that is wanted.
        let ours = match crate::app::instead(&what).filter(|_| !elevated) {
            Some("Groundswell.Files") => "groundswell:--files --front",
            Some(_) => "groundswell:--tasks --front",
            None => &what,
        };
        if crate::app::start(ours) {
            return;
        }
        com_shell();
        let (what, verb) = (wide(&what), wide(if elevated { "runas" } else { "open" }));
        unsafe { ShellExecuteW(None, verb.ptr(), what.ptr(), None, None, SW_SHOWNORMAL) };
    });
}

/// Finds everything that is installed, then keeps nothing running.
pub fn list(tx: Tx) {
    thread("apps", move || {
        com_shell();
        _ = tx.send_blocking(Event::Apps(installed().unwrap_or_default()));
    });
}

fn installed() -> Result<Vec<App>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut out = vec![];
        loop {
            let mut next = [None];
            _ = items.Next(&mut next, None);
            let Some(item) = next[0].take() else { break };
            let text = |kind| item.GetDisplayName(kind).map(|p| take(p)).unwrap_or_default();
            let (name, id) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING));
            let low = name.to_lowercase();
            // Links to manuals and uninstallers are not programs.
            if name.is_empty() || id.starts_with("http") || ["uninstall", "readme", "release notes", "documentation", "website"].iter().any(|w| low.contains(w)) {
                continue;
            }
            out.push(App { open: format!("shell:AppsFolder\\{id}"), id, name });
        }
        out.sort_by_cached_key(|a| a.name.to_lowercase());
        out.dedup_by(|a, b| a.name == b.name);
        Ok(out)
    }
}

/// What is pinned to the Windows taskbar, in its order. Used once, for the first start.
pub fn pinned() -> Vec<App> {
    com_shell();
    let Some(base) = std::env::var_os("APPDATA") else { return vec![] };
    let folder = std::path::Path::new(&base).join("Microsoft/Internet Explorer/Quick Launch/User Pinned/TaskBar");
    let order = favourites();
    let resolver = resolver();
    let mut out: Vec<(usize, App)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .map(|f| {
            let open = f.path().to_string_lossy().replace('/', "\\");
            let name = f.path().file_stem().unwrap_or_default().to_string_lossy().to_string();
            let file: Vec<u8> = f.file_name().to_string_lossy().encode_utf16().flat_map(u16::to_le_bytes).collect();
            let at = order.windows(file.len()).position(|w| w == file).unwrap_or(usize::MAX);
            let id = resolver.as_ref().map_or(String::new(), |r| unsafe {
                let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(wide(&open).ptr(), None) else { return String::new() };
                let mut id = PWSTR::null();
                _ = r.GetAppIDForShortcut(item.as_raw(), &mut id);
                take(id)
            });
            (at, App { id: if id.is_empty() { open.to_lowercase() } else { id }, name, open })
        })
        .collect();
    out.sort_by_key(|a| a.0);
    out.into_iter().map(|a| a.1).collect()
}

fn favourites() -> Vec<u8> {
    let (key, value) = (wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband"), wide("Favorites"));
    let mut n = 0u32;
    unsafe {
        _ = RegGetValueW(HKEY_CURRENT_USER, key.ptr(), value.ptr(), RRF_RT_REG_BINARY, None, None, Some(&mut n));
        let mut out = vec![0u8; n as usize];
        _ = RegGetValueW(HKEY_CURRENT_USER, key.ptr(), value.ptr(), RRF_RT_REG_BINARY, None, Some(out.as_mut_ptr() as *mut c_void), Some(&mut n));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_title_changes_nothing_on_the_bar() {
        let win = |title: &str, minimized| Win { hwnd: 1, id: "a".into(), title: title.into(), exe: String::new(), minimized };
        let with = |w, front| Desktop { windows: vec![w], front, full: vec![] };
        let now = with(win("1 %", false), 1);
        assert!(now.looks_like(&with(win("2 %", false), 1)));
        assert!(!now.looks_like(&with(win("1 %", true), 1)));
        assert!(!now.looks_like(&with(win("1 %", false), 2)));
        assert!(!now.looks_like(&Desktop::default()));
    }
}
