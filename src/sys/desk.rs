//! The desktop itself: the Windows taskbar, the screens, and the switches in quick settings.

use super::{Event, Tx, com, thread, wide};
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, mpsc};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABM_NEW, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Whether the Windows taskbar should be out of sight.
static AWAY: AtomicBool = AtomicBool::new(false);

/// For trials with the real programs and numbers: the bar stands far outside of every
/// screen, takes no keys and leaves the taskbar alone.
pub static TRIAL: AtomicBool = AtomicBool::new(false);

/// A trial shows what is really there, but nothing that is clicked in it may do anything to
/// the computer: start programs, move their windows, change settings or music, or end Windows.
pub fn looking_only() -> bool {
    TRIAL.load(SeqCst)
}

/// Tells a trial where the pointer is supposed to be, so that a test needs nobody's mouse.
pub const PRETEND: u32 = WM_APP + 0x51;
pub const HANG: u32 = WM_APP + 0x53;
static POINTER: Mutex<Option<(i32, i32)>> = Mutex::new(None);

pub fn pretend(x: i32, y: i32) {
    *POINTER.lock().unwrap() = Some((x, y));
}

pub fn pretends() -> bool {
    looking_only() && POINTER.lock().unwrap().is_some()
}

/// Where the pointer is, in pixels of the screen.
pub fn pointer() -> POINT {
    let mut p = POINT::default();
    match looking_only().then(|| *POINTER.lock().unwrap()).flatten() {
        Some((x, y)) => p = POINT { x, y },
        None => unsafe { _ = GetCursorPos(&mut p) },
    }
    p
}

/// The screen a window is on, or the main one.
pub fn screen_of(window: isize) -> Option<Screen> {
    let on = unsafe { MonitorFromWindow(HWND(window as *mut c_void), MONITOR_DEFAULTTOPRIMARY) }.0 as isize;
    let all = screens();
    all.iter().find(|s| s.monitor == on).or(all.first()).copied()
}

/// Whether the pointer is over one of our bars.
pub fn on_bar() -> bool {
    let p = pointer();
    OURS.lock().unwrap().iter().any(|h| unsafe {
        let mut r = RECT::default();
        let h = HWND(*h as *mut c_void);
        IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    })
}

/// Whether a game or a film has the whole screen, or somebody gives a talk.
pub fn playing() -> bool {
    use windows::Win32::UI::Shell::*;
    matches!(unsafe { SHQueryUserNotificationState() }, Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE))
}

/// How high the bar should be, in points.
pub static HIGH: AtomicU32 = AtomicU32::new(48);

/// The taskbars of Windows, the main one first.
fn taskbars() -> Vec<HWND> {
    let mut out = vec![];
    unsafe {
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut last = None;
            while let Ok(h) = FindWindowExW(None, last, class, None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                // The one in `tray` only listens.
                if pid != GetCurrentProcessId() {
                    out.push(h);
                }
                last = Some(h);
            }
        }
    }
    out
}

/// Start buttons that float above a taskbar in a window of their own, as StartAllBack's do.
fn start_buttons(of: &[HWND]) -> Vec<HWND> {
    let (mut out, mut last) = (vec![], None);
    unsafe {
        while let Ok(h) = FindWindowExW(None, last, w!("Button"), None) {
            if GetWindow(h, GW_OWNER).is_ok_and(|o| of.contains(&o)) {
                out.push(h);
            }
            last = Some(h);
        }
    }
    out
}

fn show(bars: &[HWND], visible: bool) {
    for h in bars.iter().copied().chain(start_buttons(bars)) {
        unsafe {
            if IsWindowVisible(h).as_bool() != visible {
                _ = ShowWindowAsync(h, if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }
}

/// Takes the Windows taskbar off the screen or puts it back. Nothing is changed in its
/// settings, and the room it reserves stays reserved.
pub fn taskbar(visible: bool) {
    if TRIAL.load(SeqCst) {
        return;
    }
    AWAY.store(!visible, SeqCst);
    show(&taskbars(), visible);
}

/// Shows only the main one for a while, or hides it again.
pub fn reveal(on: bool) {
    if !TRIAL.load(SeqCst) {
        AWAY.store(!on, SeqCst);
        show(&taskbars()[..1.min(taskbars().len())], on);
    }
}

/// Our own bars, which nothing of the taskbar may cover.
static OURS: Mutex<Vec<isize>> = Mutex::new(vec![]);

pub fn ours(all: Vec<isize>) {
    *OURS.lock().unwrap() = all;
}

/// Puts our bars above everything again. The taskbar may come back in front of them.
fn raise() {
    for h in OURS.lock().unwrap().iter().map(|h| HWND(*h as *mut c_void)) {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
            }
        }
    }
}

/// Hides a taskbar that came back. True if there was one. Only Explorer can take it away, and
/// it may be busy, so our bars go in front of it in the meantime.
fn keep_away() -> bool {
    if !AWAY.load(SeqCst) {
        return false;
    }
    let bars = taskbars();
    let back = bars.iter().any(|h| unsafe { IsWindowVisible(*h) }.as_bool());
    if back {
        raise();
    }
    show(&bars, false);
    back
}

/// Explorer shows its bar again after a restart and with some of its panels.
unsafe extern "system" fn shown_again(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == 0 && matches!(super::apps::class(h).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Button") && keep_away() {
        unsafe { SetTimer(None, 0, 40, Some(still_there)) };
    }
}

/// Looks after a moment whether Explorer has listened.
unsafe extern "system" fn still_there(_: HWND, _: u32, timer: usize, _: u32) {
    if !keep_away() {
        unsafe { _ = KillTimer(None, timer) };
    }
}

/// Keeps the taskbar away, on a thread that has nothing else to do.
pub fn watch_taskbar() {
    if TRIAL.load(SeqCst) {
        return;
    }
    thread("taskbar", || unsafe {
        let (mut of, mut hook) = (0, HWINEVENTHOOK::default());
        SetTimer(None, 0, 1000, None);
        loop {
            // Explorer may have been started anew, and then it is another process.
            let mut pid = 0;
            if let Some(h) = taskbars().first() {
                GetWindowThreadProcessId(*h, Some(&mut pid));
            }
            if pid != 0 && pid != of {
                if !hook.is_invalid() {
                    _ = UnhookWinEvent(hook);
                }
                hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown_again), pid, 0, WINEVENT_OUTOFCONTEXT);
                of = pid;
            }
            keep_away();
            loop {
                let mut m = MSG::default();
                if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                    return;
                }
                DispatchMessageW(&m);
                // The one without a function of its own is the slow one.
                if m.message == WM_TIMER && m.lParam.0 == 0 {
                    break;
                }
            }
        }
    });
}

/// Whether a window of ours stands somewhere else than it should.
pub fn is_moved(h: isize, to: [i32; 4]) -> bool {
    let mut r = RECT::default();
    unsafe { GetWindowRect(HWND(h as *mut c_void), &mut r) }.is_ok() && [r.left, r.top, r.right, r.bottom] != to
}

/// Whether someone still uses the Windows taskbar or something that opened from it.
pub fn taskbar_in_use() -> bool {
    unsafe {
        let mut p = POINT::default();
        _ = GetCursorPos(&mut p);
        let near = taskbars().iter().any(|&h| {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).is_ok() && p.x >= r.left && p.x < r.right && p.y >= r.top - 8 && p.y < r.bottom
        });
        near || matches!(super::apps::class(GetForegroundWindow()).as_str(), "TopLevelWindowForOverflowXamlIsland" | "NotifyIconOverflowWindow" | "#32768" | "ControlCenterWindow")
    }
}

/// Watches over the program that hid the taskbar and brings it back should that program
/// end in any way at all. It also keeps the room for the bar, because Windows does not
/// listen to the program that has the tray.
pub fn guard(pid: u32) {
    let mut kept: Vec<isize> = vec![];
    // One bar in each line. The last one is followed by the end of the other program.
    for line in std::io::stdin().lines().map_while(|l| l.ok()) {
        match line.split(' ').filter_map(|n| n.parse().ok()).collect::<Vec<isize>>()[..] {
            [h] => {
                kept.retain(|k| *k != h);
                release(h);
            }
            [h, l, t, r, b] => {
                if !kept.contains(&h) {
                    kept.push(h);
                }
                keep(h, RECT { left: l as i32, top: t as i32, right: r as i32, bottom: b as i32 });
            }
            _ => {}
        }
    }
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, INFINITE);
            _ = CloseHandle(p);
        }
    }
    kept.into_iter().for_each(release);
    super::doors::after(Some(pid));
    // Another bar may have started in the meantime.
    if !another_bar() {
        taskbar(true);
    }
}

/// The name under which a bar is known to all processes. Tests with a home of their own do not count.
pub fn known_as() -> PCWSTR {
    if std::env::var_os("GROUNDSWELL_HOME").is_some() { w!("Local\\GroundswellTest") } else { w!("Local\\GroundswellBar") }
}

fn another_bar() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), false, known_as()).map(|h| _ = CloseHandle(h)).is_ok() }
}

static GUARD: Mutex<Option<std::process::ChildStdin>> = Mutex::new(None);

pub fn start_guard() -> std::io::Result<()> {
    const DETACHED_PROCESS: u32 = 8;
    let mut child = std::process::Command::new(std::env::current_exe()?).args(["--guard", &std::process::id().to_string()]).stdin(std::process::Stdio::piped()).creation_flags(DETACHED_PROCESS).spawn()?;
    *GUARD.lock().unwrap() = child.stdin.take();
    Ok(())
}

fn tell_guard(line: String) {
    use std::io::Write;
    if let Some(g) = GUARD.lock().unwrap().as_mut() {
        _ = writeln!(g, "{line}").and_then(|_| g.flush());
    }
}

/// Windows that keep room free, and where.
static KEPT: Mutex<Vec<(isize, Screen)>> = Mutex::new(vec![]);

fn room(h: isize) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: HWND(h as *mut c_void), uCallbackMessage: WM_USER + 77, uEdge: ABE_BOTTOM, ..Default::default() }
}

/// Where the room for windows ends on the screen with this place.
fn room_ends(r: &RECT) -> i32 {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { _ = GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut i) };
    i.rcWork.bottom
}

fn keep(h: isize, r: RECT) {
    // Explorer can be busy for seconds, above all when many programs answer to a new tray.
    for i in 0..20 {
        let mut a = room(h);
        unsafe {
            SHAppBarMessage(ABM_NEW, &mut a);
            a.rc = r;
            SHAppBarMessage(ABM_SETPOS, &mut a);
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        // Too much room may also be that of another bar, so that is not insisted on for long.
        let end = room_ends(&r);
        if end == r.top || end < r.top && i >= 8 {
            return;
        }
    }
}

fn release(h: isize) {
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut room(h)) };
}

fn ask_for_room(h: isize, s: &Screen) {
    // Right above the room of the Windows taskbar.
    tell_guard(format!("{h} {} {} {} {}", s.all[0], s.top, s.all[2], s.top + s.more));
}

/// Keeps the part of the bar free that is higher than the Windows taskbar, so that no
/// window ends up behind it. Windows does this for every bar that asks. A bar that has room
/// already and asks again gets the new room in place of the old.
pub fn reserve(h: isize, s: &Screen) {
    if TRIAL.load(SeqCst) {
        return;
    }
    let mut kept = KEPT.lock().unwrap();
    let before = kept.len();
    kept.retain(|k| k.0 != h);
    if s.more > 0 {
        kept.push((h, *s));
        ask_for_room(h, s);
    } else if kept.len() < before {
        tell_guard(h.to_string());
    }
}

/// Asks again where the room got lost, as it does when Explorer starts anew.
pub fn keep_room() {
    for (h, s) in KEPT.lock().unwrap().iter() {
        if room_ends(&RECT { left: s.all[0], top: s.all[1], right: s.all[2], bottom: s.all[3] }) > s.top {
            ask_for_room(*h, s);
        }
    }
}

/// Gives back all the room that was kept.
pub fn release_all() {
    for (h, _) in KEPT.lock().unwrap().drain(..) {
        tell_guard(h.to_string());
    }
}

/// Seconds since a key or the mouse was last touched.
pub fn idle() -> u32 {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { if GetLastInputInfo(&mut i).as_bool() { windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(i.dwTime) / 1000 } else { 0 } }
}

/// A place for a bar, in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub scale: f32,
    /// Left, top, right, bottom of the whole screen.
    pub all: [i32; 4],
    /// Where the bar starts.
    pub top: i32,
    /// How much higher it is than the Windows taskbar.
    pub more: i32,
    pub main: bool,
}

/// How high the taskbar of Windows is on this screen. One that hides itself or stands on
/// another side keeps nothing free at the bottom.
fn taskbar_high(m: &RECT) -> i32 {
    let high = |h: HWND| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).ok()? };
        let here = r.left < m.right && r.right > m.left && r.bottom == m.bottom && r.right - r.left > (m.right - m.left) / 2;
        here.then_some(r.bottom - r.top)
    };
    taskbars().into_iter().filter_map(high).max().unwrap_or(0)
}

/// The screens, each with the room for a bar at the bottom.
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe {
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(m, &mut i).as_bool() {
                let (mut x, mut y) = (96, 96);
                _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                let scale = x as f32 / 96.0;
                let r = i.rcMonitor;
                let theirs = taskbar_high(&r).min(r.bottom - i.rcWork.bottom);
                let high = ((HIGH.load(SeqCst) as f32 * scale) as i32).max(theirs);
                (*(list.0 as *mut Vec<Screen>)).push(Screen { monitor: m.0 as isize, scale, all: [r.left, r.top, r.right, r.bottom], top: r.bottom - high, more: high - theirs, main: i.dwFlags & 1 == 1 });
            }
            true.into()
        }
    }
    if TRIAL.load(SeqCst) {
        // As many as wanted, side by side.
        let many = std::env::var("GROUNDSWELL_SCREENS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
        let high = HIGH.load(SeqCst) as i32;
        return (0..many).map(|i| Screen { monitor: i as isize, scale: 1.0, all: [-9000 - 1920 * i, 0, -7080 - 1920 * i, 1080], top: 1080 - high, more: high, main: i == 0 }).collect();
    }
    let mut out: Vec<Screen> = vec![];
    unsafe { _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize)) };
    out.sort_by_key(|s| (!s.main, s.all[0]));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Mode {
    Saving,
    #[default]
    Balanced,
    Fast,
}

const SAVING: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const FAST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

#[link(name = "powrprof", kind = "raw-dylib")]
unsafe extern "system" {
    fn PowerGetEffectiveOverlayScheme(scheme: *mut GUID) -> u32;
    fn PowerSetActiveOverlayScheme(scheme: GUID) -> u32;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub dark: bool,
    pub mode: Mode,
    /// Whether it is on, or none if the computer has none.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// 0..1, or none if no screen lets itself be asked.
    pub light: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub enum Do {
    Look,
    Dark(bool),
    Mode(Mode),
    Wifi(bool),
    Bluetooth(bool),
    Light(f32),
}

/// Quick settings on a thread of their own, for screens and radios take their time.
pub fn start(tx: Tx) -> mpsc::Sender<Do> {
    let (send, orders) = mpsc::channel::<Do>();
    thread("settings", move || {
        com();
        let mut told = None;
        while let Ok(mut order) = orders.recv() {
            // Of a whole swipe on the slider only the end counts.
            while let Do::Light(_) = order
                && let Ok(next) = orders.try_recv()
            {
                order = next;
            }
            match order {
                Do::Look => {}
                _ if looking_only() => {}
                Do::Dark(on) => set_dark(on),
                Do::Mode(m) => _ = unsafe { PowerSetActiveOverlayScheme(match m { Mode::Saving => SAVING, Mode::Balanced => GUID::zeroed(), Mode::Fast => FAST }) },
                Do::Wifi(on) => radio(RadioKind::WiFi, on),
                Do::Bluetooth(on) => radio(RadioKind::Bluetooth, on),
                Do::Light(v) => {
                    set_light(v);
                    continue;
                }
            }
            let now = read();
            if told.as_ref() != Some(&now) {
                told = Some(now.clone());
                if tx.send_blocking(Event::Settings(now)).is_err() {
                    return;
                }
            }
        }
    });
    send
}

pub fn read() -> Settings {
    let radios: Vec<Radio> = Radio::GetRadiosAsync().and_then(|r| r.join()).map(|l| l.into_iter().collect()).unwrap_or_default();
    let on = |kind| radios.iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)).map(|r| r.State().is_ok_and(|s| s == RadioState::On)).reduce(|a, b| a || b);
    let mut scheme = GUID::zeroed();
    unsafe { PowerGetEffectiveOverlayScheme(&mut scheme) };
    Settings {
        dark: number(PERSONALIZE, "AppsUseLightTheme") == Some(0),
        mode: if scheme == SAVING { Mode::Saving } else if scheme == FAST { Mode::Fast } else { Mode::Balanced },
        wifi: on(RadioKind::WiFi),
        bluetooth: on(RadioKind::Bluetooth),
        light: light(),
    }
}

fn radio(kind: RadioKind, on: bool) {
    _ = Radio::RequestAccessAsync().and_then(|r| r.join());
    for r in Radio::GetRadiosAsync().and_then(|r| r.join()).into_iter().flatten() {
        if r.Kind().is_ok_and(|k| k == kind) {
            _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|r| r.join());
        }
    }
}

const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

fn number(key: &str, name: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).ptr(), wide(name).ptr(), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut c_void), Some(&mut n)).is_ok().then_some(v) }
}

fn set_dark(on: bool) {
    let v = u32::from(!on);
    unsafe {
        for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
            _ = RegSetKeyValueW(HKEY_CURRENT_USER, wide(PERSONALIZE).ptr(), wide(name).ptr(), REG_DWORD.0, Some(&v as *const _ as *const c_void), 4);
        }
        let what = wide("ImmersiveColorSet");
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.ptr().0 as isize), SMTO_ABORTIFHUNG, 200, None);
    }
}

/// Whether Groundswell starts together with Windows.
pub fn starts_with_windows() -> bool {
    let mut n = 0;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).ptr(), w!("Groundswell"), RRF_RT_REG_SZ, None, None, Some(&mut n)).is_ok() }
}

pub fn start_with_windows(on: bool) {
    if looking_only() {
        return;
    }
    unsafe {
        if !on {
            _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).ptr(), w!("Groundswell"));
        } else if let Ok(exe) = std::env::current_exe() {
            let line: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            _ = RegSetKeyValueW(HKEY_CURRENT_USER, wide(RUN).ptr(), w!("Groundswell"), REG_SZ.0, Some(line.as_ptr() as *const c_void), line.len() as u32 * 2);
        }
    }
}

/// Runs `f` for each screen that can be asked through its cable.
fn monitors(mut f: impl FnMut(HANDLE)) {
    for s in screens() {
        unsafe {
            let m = HMONITOR(s.monitor as *mut c_void);
            let mut n = 0;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).is_err() || n == 0 {
                continue;
            }
            let mut all = vec![PHYSICAL_MONITOR::default(); n as usize];
            if GetPhysicalMonitorsFromHMONITOR(m, &mut all).is_ok() {
                all.iter().for_each(|p| f(p.hPhysicalMonitor));
                _ = DestroyPhysicalMonitors(&all);
            }
        }
    }
}

/// The screen of a laptop has a driver instead of a cable.
fn lcd(code: u32, input: Option<&mut [u8; 3]>, output: &mut [u8]) -> Option<usize> {
    unsafe {
        let h = CreateFileW(w!("\\\\.\\LCD"), GENERIC_READ.0 | GENERIC_WRITE.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let mut n = 0;
        let (at, len) = input.map_or((None, 0), |i| (Some(i.as_ptr() as *const c_void), 3));
        let room = (!output.is_empty()).then_some(output.as_mut_ptr() as *mut c_void);
        let ok = DeviceIoControl(h, code, at, len, room, output.len() as u32, Some(&mut n), None).is_ok();
        _ = CloseHandle(h);
        ok.then_some(n as usize)
    }
}

const QUERY_LCD: u32 = 0x23_0498;
const SET_LCD: u32 = 0x23_049C;

fn light() -> Option<f32> {
    let mut now = [0u8; 3];
    if lcd(QUERY_LCD, None, &mut now).is_some_and(|n| n >= 3) {
        return Some(now[if now[0] == 1 { 1 } else { 2 }] as f32 / 100.0);
    }
    let mut out = None;
    monitors(|h| unsafe {
        let (mut low, mut at, mut high) = (0, 0, 0);
        if out.is_none() && GetMonitorBrightness(h, &mut low, &mut at, &mut high) != 0 && high > low {
            out = Some((at - low) as f32 / (high - low) as f32);
        }
    });
    out
}

fn set_light(v: f32) {
    let v = v.clamp(0.0, 1.0);
    let level = (v * 100.0).round() as u8;
    if lcd(SET_LCD, Some(&mut [3, level, level]), &mut []).is_some() {
        return;
    }
    monitors(|h| unsafe {
        let (mut low, mut at, mut high) = (0, 0, 0);
        if GetMonitorBrightness(h, &mut low, &mut at, &mut high) != 0 && high > low {
            SetMonitorBrightness(h, low + ((high - low) as f32 * v).round() as u32);
        }
    });
}

/// Keeps the computer and its screens from falling asleep. Must be called on a thread that stays.
pub fn stay_awake(on: bool) {
    if looking_only() {
        return;
    }
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS }) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leave {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

pub fn leave(how: Leave) {
    if looking_only() {
        return;
    }
    const NO_WINDOW: u32 = 0x0800_0000;
    let run = |args: &[&str]| _ = std::process::Command::new("shutdown.exe").args(args).creation_flags(NO_WINDOW).spawn();
    match how {
        Leave::Lock => _ = unsafe { LockWorkStation() },
        Leave::Sleep => thread("sleep", || unsafe { _ = SetSuspendState(false, false, false) }),
        Leave::SignOut => run(&["/l"]),
        Leave::Restart => run(&["/r", "/t", "0"]),
        Leave::ShutDown => run(&["/s", "/t", "0"]),
    }
}

/// The short sound for a timer or an appointment.
pub fn chime() {
    unsafe { _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK) };
}

pub fn user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}
