//! Everything that runs, read with one question to Windows and without opening anything.
#![allow(non_snake_case, reason = "Windows' own names")]

use super::{disk, wide};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::Instant;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// What Windows writes about each process, followed by its threads.
#[repr(C)]
struct Raw {
    NextEntryOffset: u32,
    NumberOfThreads: u32,
    WorkingSetPrivateSize: i64,
    HardFaultCount: u32,
    NumberOfThreadsHighWatermark: u32,
    CycleTime: u64,
    CreateTime: i64,
    UserTime: i64,
    KernelTime: i64,
    ImageName: UNICODE_STRING,
    BasePriority: i32,
    UniqueProcessId: usize,
    InheritedFromUniqueProcessId: usize,
    HandleCount: u32,
    SessionId: u32,
    UniqueProcessKey: usize,
    PeakVirtualSize: usize,
    VirtualSize: usize,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
    PrivatePageCount: usize,
    ReadOperationCount: i64,
    WriteOperationCount: i64,
    OtherOperationCount: i64,
    ReadTransferCount: i64,
    WriteTransferCount: i64,
    OtherTransferCount: i64,
}

/// Asks Windows a question whose answer may be of any length.
pub fn ask(class: i32, room: &mut Vec<u64>) -> bool {
    for _ in 0..6 {
        let mut n = 0;
        let r = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(class), room.as_mut_ptr() as *mut c_void, (room.len() * 8) as u32, &mut n) };
        if r != STATUS_INFO_LENGTH_MISMATCH && r != STATUS_BUFFER_TOO_SMALL {
            return r.is_ok();
        }
        // More may have started until the next try.
        room.resize(n as usize / 8 + 8 * 1024, 0);
    }
    false
}

fn each(room: &mut Vec<u64>, mut f: impl FnMut(&Raw, &[u16])) {
    const PROCESSES: i32 = 5;
    if !ask(PROCESSES, room) {
        return;
    }
    let mut at = room.as_ptr() as *const u8;
    loop {
        // The names lie in the same room.
        let r = unsafe { &*(at as *const Raw) };
        let name = if r.ImageName.Buffer.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(r.ImageName.Buffer.0, r.ImageName.Length as usize / 2) } };
        f(r, name);
        if r.NextEntryOffset == 0 {
            return;
        }
        at = unsafe { at.add(r.NextEntryOffset as usize) };
    }
}

/// The file names of all running programs, in small letters.
pub fn names() -> HashSet<String> {
    let mut out = HashSet::new();
    each(&mut vec![0; 64 * 1024], |_, name| _ = out.insert(String::from_utf16_lossy(name).to_lowercase()));
    out
}

/// A process for as long as it lives: Windows gives numbers to new ones again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub pid: u32,
    pub born: i64,
}

#[derive(Clone, Debug)]
pub struct Proc {
    pub key: Key,
    pub parent: u32,
    pub name: Arc<str>,
    pub threads: u32,
    /// What it alone holds, in bytes.
    pub memory: u64,
    /// Part of the whole processor, 0..1.
    pub cpu: f32,
    /// Bytes read and written each second.
    pub disk: f32,
    /// Part of the graphics card, 0..1.
    pub gpu: f32,
    /// The process that stands for the whole program.
    pub lead: Key,
}

struct Past {
    name: Arc<str>,
    time: i64,
    bytes: i64,
}

/// Remembers the last look, because Windows only knows sums since the start.
pub struct Sampler {
    room: Vec<u64>,
    past: HashMap<Key, Past>,
    at: Instant,
    cores: f32,
}

impl Sampler {
    pub fn new() -> Self {
        let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1) as f32;
        Self { room: vec![0; 128 * 1024], past: HashMap::new(), at: Instant::now(), cores }
    }

    /// `windows` are the processes that have some.
    pub fn look(&mut self, windows: &HashMap<u32, Vec<isize>>) -> Vec<Proc> {
        let now = Instant::now();
        // In the units of Windows.
        let span = now.duration_since(self.at).as_secs_f32().max(0.01);
        self.at = now;
        let mut out = Vec::with_capacity(self.past.len() + 8);
        let past = std::mem::take(&mut self.past);
        self.past.reserve(past.len() + 8);
        let (next, cores) = (&mut self.past, self.cores);
        each(&mut self.room, |r, name| {
            // The first one stands for doing nothing.
            if r.UniqueProcessId == 0 {
                return;
            }
            let key = Key { pid: r.UniqueProcessId as u32, born: r.CreateTime };
            let (time, bytes) = (r.UserTime + r.KernelTime, r.ReadTransferCount + r.WriteTransferCount);
            let before = past.get(&key);
            let name = before.map_or_else(|| String::from_utf16_lossy(name).into(), |p| p.name.clone());
            let (cpu, rate) = before.map_or((0., 0.), |p| (((time - p.time) as f32 / 1e7 / span / cores).clamp(0., 1.), ((bytes - p.bytes) as f32 / span).max(0.)));
            next.insert(key, Past { name: name.clone(), time, bytes });
            out.push(Proc { key, parent: r.InheritedFromUniqueProcessId as u32, name, threads: r.NumberOfThreads, memory: r.WorkingSetPrivateSize.max(0) as u64, cpu, disk: rate, gpu: 0., lead: key });
        });
        group(&mut out, windows);
        out
    }

    /// Forgets the last look, because too much time went by.
    pub fn forget(&mut self) {
        self.past.clear();
    }
}

/// Programs that start others without having anything to do with them.
const STARTERS: [&str; 16] = ["explorer.exe", "services.exe", "svchost.exe", "wininit.exe", "winlogon.exe", "userinit.exe", "sihost.exe", "taskhostw.exe", "runtimebroker.exe", "smss.exe", "csrss.exe", "system", "applicationframehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "groundswell.exe"];

pub fn starter(name: &str) -> bool {
    STARTERS.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Finds out what belongs together: whatever a program started belongs to it, unless that is
/// a program with a window of its own.
fn group(all: &mut [Proc], windows: &HashMap<u32, Vec<isize>>) {
    let by_pid: HashMap<u32, usize> = all.iter().enumerate().map(|(i, p)| (p.key.pid, i)).collect();
    let above = |i: usize| -> Option<usize> {
        let p = &all[i];
        let up = *by_pid.get(&p.parent)?;
        let q = &all[up];
        // The number of one that ended may belong to a younger one now.
        let related = up != i && q.key.born <= p.key.born && !(starter(&q.name) || starter(&p.name));
        let own = windows.contains_key(&p.key.pid) && !p.name.eq_ignore_ascii_case(&q.name);
        (related && !own).then_some(up)
    };
    let up: Vec<Option<usize>> = (0..all.len()).map(above).collect();
    // The many hosts of services are one thing to people.
    let host = all.iter().filter(|p| p.name.eq_ignore_ascii_case("svchost.exe")).map(|p| p.key).min_by_key(|k| (k.born, k.pid));
    for i in 0..all.len() {
        let mut top = i;
        // Nobody can be their own ancestor, but numbers from Windows are not to be trusted blindly.
        for _ in 0..64 {
            match up[top] {
                Some(next) => top = next,
                None => break,
            }
        }
        all[i].lead = match host {
            Some(h) if all[i].name.eq_ignore_ascii_case("svchost.exe") => h,
            _ => all[top].key,
        };
    }
}

/// The windows on the desktop by the process they belong to. Who has some only on other
/// desktops is in it, too, with none.
pub fn windows() -> HashMap<u32, Vec<isize>> {
    unsafe extern "system" fn one(h: HWND, out: LPARAM) -> BOOL {
        let shown = super::apps::shown(h);
        if shown || super::apps::elsewhere(h) {
            let out = unsafe { &mut *(out.0 as *mut HashMap<u32, Vec<isize>>) };
            let owner = |h: HWND| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                pid
            };
            let mut pid = owner(h);
            // Programs from the store live in a frame that belongs to Windows.
            if super::apps::class(h) == "ApplicationFrameWindow"
                && let Ok(inner) = unsafe { FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) }
            {
                pid = owner(inner);
            }
            let own = out.entry(pid).or_default();
            if shown {
                own.push(h.0 as isize);
            }
        }
        true.into()
    }
    let mut out = HashMap::new();
    unsafe { _ = EnumWindows(Some(one), LPARAM(&mut out as *mut _ as isize)) };
    out
}

/// Whether we may end a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    Yes,
    /// Only an administrator may.
    Admin,
    /// Windows would stop working without it.
    Vital,
}

/// What does not change while a process lives. Looked up once.
#[derive(Clone, Debug)]
pub struct About {
    pub key: Key,
    pub path: String,
    /// What the makers call it.
    pub title: Option<String>,
    pub right: Right,
    /// The services in it.
    pub services: Vec<String>,
}

/// Processes Windows cannot do without, if they are the real ones.
const VITAL: [&str; 24] = [
    "system", "registry", "secure system", "memory compression", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "logonui.exe", "sihost.exe", "ctfmon.exe", "audiodg.exe", "ntoskrnl.exe", "vmmem", "vmmemwsl",
    "wudfhost.exe", "spoolsv.exe", "msmpeng.exe",
];

/// Something else may call itself like a part of Windows, and that has to be possible to end.
pub fn vital(name: &str, path: &str) -> bool {
    let ours = path.is_empty() || !path.contains('\\') || path.to_lowercase().starts_with(&format!("{}\\", windows_folder())) || name.eq_ignore_ascii_case("msmpeng.exe");
    ours && VITAL.iter().any(|v| v.eq_ignore_ascii_case(name))
}

/// `c:\windows`.
pub fn windows_folder() -> &'static str {
    static AT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    AT.get_or_init(|| std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()).to_lowercase())
}

/// Finds out about processes.
pub struct Finder {
    /// `\Device\HarddiskVolume3` and the letter for it.
    drives: Vec<(String, String)>,
    titles: HashMap<String, Option<String>>,
}

impl Finder {
    pub fn new() -> Self {
        let mut drives = vec![];
        for l in b'A'..=b'Z' {
            let letter = format!("{}:", l as char);
            let mut b = [0u16; 260];
            let n = unsafe { QueryDosDeviceW(wide(&letter).ptr(), Some(&mut b)) } as usize;
            if n > 0 {
                let end = b.iter().position(|c| *c == 0).unwrap_or(0);
                drives.push((String::from_utf16_lossy(&b[..end]), letter));
            }
        }
        Self { drives, titles: HashMap::new() }
    }

    /// The file it was started from. Windows tells this for every process, even for those we
    /// may not open.
    fn path(&self, pid: u32) -> String {
        const PROCESS_ID: i32 = 88;
        #[repr(C)]
        struct Named {
            id: usize,
            name: UNICODE_STRING,
        }
        let mut b = [0u16; 1024];
        let mut n = Named { id: pid as usize, name: UNICODE_STRING { Length: 0, MaximumLength: 2046, Buffer: windows::core::PWSTR(b.as_mut_ptr()) } };
        let r = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(PROCESS_ID), &mut n as *mut _ as *mut c_void, size_of::<Named>() as u32, std::ptr::null_mut()) };
        if r.is_err() {
            return String::new();
        }
        let s = String::from_utf16_lossy(&b[..n.name.Length as usize / 2]);
        let on = |(device, letter): &(String, String)| s.strip_prefix(device.as_str()).filter(|r| r.starts_with('\\')).map(|r| format!("{letter}{r}"));
        self.drives.iter().find_map(on).unwrap_or(s)
    }

    pub fn about(&mut self, p: &Proc, services: &HashMap<u32, Vec<String>>) -> About {
        let path = self.path(p.key.pid);
        let title = self.titles.entry(path.clone()).or_insert_with(|| title(&path)).clone();
        About { key: p.key, right: right(p.key, &p.name, &path), title, services: services.get(&p.key.pid).cloned().unwrap_or_default(), path }
    }
}

/// What a file calls itself.
pub fn title(path: &str) -> Option<String> {
    if !path.contains(":\\") {
        return None;
    }
    let file = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(file.ptr(), None);
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(file.ptr(), None, n, b.as_mut_ptr() as *mut c_void).ok()?;
        let ask = |what: &str| {
            let (mut at, mut n) = (std::ptr::null_mut(), 0);
            VerQueryValueW(b.as_ptr() as *const c_void, wide(what).ptr(), &mut at, &mut n).as_bool().then_some((at as *const u16, n as usize)).filter(|a| !a.0.is_null() && a.1 > 0)
        };
        let (codes, n) = ask(r"\VarFileInfo\Translation")?;
        let codes = std::slice::from_raw_parts(codes, (n / 2).max(2));
        // Some name a language and then write in another.
        [(codes[0], codes[1]), (0x0409, 1200), (0x0409, 1252)].iter().find_map(|(l, c)| {
            let (s, n) = ask(&format!(r"\StringFileInfo\{l:04x}{c:04x}\FileDescription"))?;
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            Some(s.trim_end_matches('\0').trim().to_string()).filter(|s| !s.is_empty())
        })
    }
}

struct Opened(HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// Opens a process, if it is still the same.
fn open(key: Key, access: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Opened> {
    unsafe {
        let h = Opened(OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, false, key.pid)?);
        let mut t = [FILETIME::default(); 4];
        let [born, a, b, c] = &mut t;
        GetProcessTimes(h.0, born, a, b, c)?;
        if ((born.dwHighDateTime as i64) << 32) | born.dwLowDateTime as i64 != key.born {
            return Err(ERROR_NOT_FOUND.into());
        }
        Ok(h)
    }
}

fn critical(h: &Opened) -> bool {
    let mut yes = BOOL(0);
    unsafe { IsProcessCritical(h.0, &mut yes) }.is_ok() && yes.as_bool()
}

fn right(key: Key, name: &str, path: &str) -> Right {
    if vital(name, path) {
        return Right::Vital;
    }
    match open(key, PROCESS_TERMINATE) {
        Ok(h) if critical(&h) => Right::Vital,
        Err(e) if e.code() == E_ACCESSDENIED => match open(key, PROCESS_QUERY_LIMITED_INFORMATION) {
            Ok(h) if critical(&h) => Right::Vital,
            _ => Right::Admin,
        },
        _ => Right::Yes,
    }
}

/// Ends a process at once. Asks again whether that is allowed.
pub fn end(key: Key, name: &str, path: &str) -> Result<(), String> {
    if vital(name, path) || key.pid < 8 {
        return Err("Windows needs it".into());
    }
    let h = open(key, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE).map_err(say)?;
    if critical(&h) {
        return Err("Windows needs it".into());
    }
    // Windows refuses for one that has just ended by itself. Then all is well.
    unsafe { TerminateProcess(h.0, 1).or_else(|e| if WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0 { Ok(()) } else { Err(e) }) }.map_err(say)
}

fn say(e: windows::core::Error) -> String {
    match e.code() {
        E_ACCESSDENIED => "it needs administrator rights".into(),
        c if c == ERROR_NOT_FOUND.to_hresult() || c == ERROR_INVALID_PARAMETER.to_hresult() => "it has ended already".into(),
        _ => e.message().trim_end_matches('.').to_string(),
    }
}

/// Which share of the processor a process gets when there is not enough.
pub const PRIORITIES: [(&str, PROCESS_CREATION_FLAGS); 5] = [("Low", IDLE_PRIORITY_CLASS), ("Below normal", BELOW_NORMAL_PRIORITY_CLASS), ("Normal", NORMAL_PRIORITY_CLASS), ("Above normal", ABOVE_NORMAL_PRIORITY_CLASS), ("High", HIGH_PRIORITY_CLASS)];

/// How a process is treated: its place in `PRIORITIES`, and whether it saves energy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Manner {
    pub priority: Option<usize>,
    pub calm: bool,
}

pub fn manner(key: Key) -> Option<Manner> {
    let h = open(key, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut t = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    unsafe {
        let class = GetPriorityClass(h.0);
        _ = GetProcessInformation(h.0, ProcessPowerThrottling, &mut t as *mut _ as *mut c_void, size_of_val(&t) as u32);
        let calm = t.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0 && class == IDLE_PRIORITY_CLASS.0;
        Some(Manner { priority: PRIORITIES.iter().position(|p| p.1.0 == class), calm })
    }
}

pub fn set_priority(key: Key, to: usize) -> Result<(), String> {
    let h = open(key, PROCESS_SET_INFORMATION).map_err(say)?;
    unsafe { SetPriorityClass(h.0, PRIORITIES[to.min(4)].1) }.map_err(say)
}

/// Efficiency mode, the same way the Task Manager does it: slow and cool, and behind all others.
pub fn set_calm(key: Key, on: bool) -> Result<(), String> {
    let h = open(key, PROCESS_SET_INFORMATION).map_err(say)?;
    let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    // Off means that Windows decides again.
    let t = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: if on { bit } else { 0 }, StateMask: if on { bit } else { 0 } };
    unsafe {
        SetProcessInformation(h.0, ProcessPowerThrottling, &t as *const _ as *const c_void, size_of_val(&t) as u32).map_err(say)?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(say)
    }
}

/// The names of the services that run, by process.
pub fn services() -> HashMap<u32, Vec<String>> {
    #[repr(C)]
    struct One {
        name: *const u16,
        title: *const u16,
        kind: u32,
        state: u32,
        accepts: u32,
        exit: u32,
        own_exit: u32,
        check: u32,
        wait: u32,
        pid: u32,
        flags: u32,
    }
    windows::core::link!("advapi32.dll" "system" fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> *mut c_void);
    windows::core::link!("advapi32.dll" "system" fn CloseServiceHandle(h: *mut c_void) -> i32);
    windows::core::link!("advapi32.dll" "system" fn EnumServicesStatusExW(h: *mut c_void, level: i32, kind: u32, state: u32, out: *mut u8, size: u32, needed: *mut u32, count: *mut u32, resume: *mut u32, group: *const u16) -> i32);
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe {
        // To connect and to list.
        let h = OpenSCManagerW(std::ptr::null(), std::ptr::null(), 1 | 4);
        if h.is_null() {
            return out;
        }
        let (mut need, mut n, mut resume) = (0, 0, 0);
        let mut room = vec![0u64; 32 * 1024];
        // Services of Windows and of others that are running, at most a few hundred.
        let ok = EnumServicesStatusExW(h, 0, 0x30, 1, room.as_mut_ptr() as *mut u8, (room.len() * 8) as u32, &mut need, &mut n, &mut resume, std::ptr::null());
        if ok != 0 || n > 0 {
            for s in std::slice::from_raw_parts(room.as_ptr() as *const One, n as usize) {
                out.entry(s.pid).or_default().push(windows::core::PCWSTR(s.title).to_string().unwrap_or_default());
            }
        }
        CloseServiceHandle(h);
    }
    out
}

/// Shows a file in its folder, in our Files or in the Explorer.
pub fn reveal(path: &str) {
    if super::desk::looking_only() {
        return;
    }
    let path = path.to_string();
    if crate::keep::Keep::load().win_e {
        crate::app::start(&format!("groundswell:--files --front {path}"));
        return;
    }
    super::thread("reveal", move || {
        super::com_shell();
        unsafe {
            let id = windows::Win32::UI::Shell::ILCreateFromPathW(wide(&path).ptr());
            if id.is_null() {
                return eprintln!("{path} is not there");
            }
            if let Err(e) = windows::Win32::UI::Shell::SHOpenFolderAndSelectItems(id, None, 0) {
                eprintln!("{path}: {e}");
            }
            windows::Win32::UI::Shell::ILFree(Some(id));
        }
    });
}

/// How long something has been running, in words.
pub fn since(born: i64) -> String {
    let s = ((disk::now() - born) / 10_000_000).max(0);
    match (s / 86400, s / 3600 % 24, s / 60 % 60) {
        (0, 0, 0) => "less than a minute".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, h, _) => format!("1 day {h} h"),
        (d, h, _) => format!("{d} days {h} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    fn p(pid: u32, parent: u32, name: &str) -> Proc {
        let key = Key { pid, born: pid as i64 };
        Proc { key, parent, name: name.into(), threads: 1, memory: 0, cpu: 0., disk: 0., gpu: 0., lead: key }
    }

    fn leads(mut all: Vec<Proc>, windows: &[u32]) -> Vec<u32> {
        group(&mut all, &windows.iter().map(|w| (*w, vec![1])).collect());
        all.iter().map(|p| p.lead.pid).collect()
    }

    #[test]
    fn what_a_program_starts_belongs_to_it() {
        let all = vec![p(10, 4, "explorer.exe"), p(20, 10, "editor.exe"), p(30, 20, "editor.exe"), p(40, 30, "shell.exe"), p(50, 20, "game.exe"), p(60, 50, "helper.exe")];
        // The game has a window, the shell has not.
        assert_eq!(leads(all.clone(), &[20, 30, 50]), [10, 20, 20, 20, 50, 50]);
        // Its window may be on another desktop, and then nothing of it is to be seen here.
        let mut all = all;
        group(&mut all, &HashMap::from([(20, vec![1]), (50, vec![])]));
        assert_eq!(all[5].lead.pid, 50);
    }

    #[test]
    fn who_ended_already_is_no_trouble() {
        let mut child = waiting();
        let mut s = Sampler::new();
        let key = s.look(&HashMap::new()).iter().find(|p| p.key.pid == child.id()).unwrap().key;
        child.kill().unwrap();
        child.wait().unwrap();
        // Our handle keeps its number in use, so Windows still finds it.
        assert_eq!(end(key, "ping.exe", r"C:\ping.exe"), Ok(()));
    }

    #[test]
    fn numbers_that_were_given_again_mean_nothing() {
        // The parent is younger than its child, so it cannot be its parent.
        assert_eq!(leads(vec![p(90, 1, "late.exe"), p(20, 90, "early.exe")], &[]), [90, 20]);
        // A circle ends, too.
        let mut all = vec![p(1, 2, "a.exe"), p(2, 1, "b.exe")];
        all[1].key.born = 1;
        leads(all, &[]);
    }

    #[test]
    fn hosts_of_services_are_one() {
        assert_eq!(leads(vec![p(5, 1, "services.exe"), p(20, 5, "svchost.exe"), p(30, 5, "SvcHost.exe"), p(40, 30, "child.exe")], &[]), [5, 20, 20, 40]);
    }

    #[test]
    fn only_the_real_ones_are_vital() {
        let w = windows_folder();
        assert!(vital("lsass.exe", &format!(r"{w}\System32\lsass.exe")) && vital("LSASS.EXE", "") && vital("Registry", ""));
        assert!(!vital("svchost.exe", r"C:\Users\Public\svchost.exe") && !vital("notepad.exe", ""));
        assert!(end(Key { pid: 4, born: 0 }, "x", "x").is_err());
    }

    /// A process of our own that waits.
    fn waiting() -> Child {
        Command::new("ping").creation_flags(0x0800_0000).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap()
    }

    #[test]
    fn a_process_is_found_changed_and_ended() {
        let mut child = waiting();
        let mut s = Sampler::new();
        s.look(&HashMap::new());
        std::thread::sleep(std::time::Duration::from_millis(100));
        let all = s.look(&HashMap::new());
        let one = all.iter().find(|p| p.key.pid == child.id()).unwrap();
        assert!(one.name.eq_ignore_ascii_case("ping.exe") && one.memory > 0 && one.threads > 0);
        assert!(all.iter().map(|p| p.cpu).sum::<f32>() < 1.5);
        let about = Finder::new().about(one, &HashMap::new());
        assert!(about.path.to_lowercase().ends_with(r"\system32\ping.exe") && about.path.as_bytes()[1] == b':' && about.right == Right::Yes && about.title.is_some(), "{about:?}");

        // It got ours, whatever that is.
        let first = manner(one.key).unwrap();
        assert!(!first.calm && first.priority.is_some());
        set_calm(one.key, true).unwrap();
        assert_eq!(manner(one.key), Some(Manner { priority: Some(0), calm: true }));
        set_calm(one.key, false).unwrap();
        assert_eq!(manner(one.key), Some(Manner { priority: Some(2), calm: false }));
        set_priority(one.key, 1).unwrap();
        assert_eq!(manner(one.key), Some(Manner { priority: Some(1), calm: false }));

        // Another one with the same number is not meant.
        assert!(end(Key { born: 1, ..one.key }, &one.name, &about.path).is_err());
        assert!(child.try_wait().unwrap().is_none());
        end(one.key, &one.name, &about.path).unwrap();
        assert!(!child.wait().unwrap().success());
        assert_eq!(end(one.key, &one.name, &about.path), Ok(()));
    }

    #[test]
    fn windows_itself_cannot_be_ended() {
        let (all, mut f) = (Sampler::new().look(&HashMap::new()), Finder::new());
        for name in ["csrss.exe", "lsass.exe", "services.exe", "System"] {
            let p = all.iter().find(|p| p.name.eq_ignore_ascii_case(name)).unwrap();
            let a = f.about(p, &HashMap::new());
            assert_eq!(a.right, Right::Vital, "{a:?}");
            assert_eq!(end(p.key, &p.name, &a.path), Err("Windows needs it".into()));
        }
    }

    #[test]
    #[ignore = "only measures"]
    fn how_cheap() {
        let mut s = Sampler::new();
        let w = windows();
        s.look(&w);
        let time = |name: &str, mut f: Box<dyn FnMut() + '_>| {
            let t = Instant::now();
            (0..50).for_each(|_| f());
            println!("{name}: {:?}", t.elapsed() / 50);
        };
        time("windows", Box::new(|| _ = windows()));
        time("processes", Box::new(|| _ = s.look(&w)));
        let all = s.look(&w);
        println!("{} processes, {} KB", all.len(), s.room.len() / 128);
        let t = Instant::now();
        let (services, mut f) = (services(), Finder::new());
        println!("services {}: {:?}", services.len(), t.elapsed());
        let t = Instant::now();
        let about: Vec<_> = all.iter().map(|p| f.about(p, &services)).collect();
        println!("about all: {:?}, {} need rights, {} vital", t.elapsed(), about.iter().filter(|a| a.right == Right::Admin).count(), about.iter().filter(|a| a.right == Right::Vital).count());
    }
}
