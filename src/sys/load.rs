//! How busy the parts of this computer are, in numbers that cost next to nothing to read.

use super::{procs, wide};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Instant;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    /// The letters on it, such as `C: D:`.
    pub name: String,
    /// Part of the time it was busy.
    pub busy: f32,
    /// Bytes each second.
    pub read: f32,
    pub write: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Load {
    pub cpu: f32,
    pub cores: Vec<f32>,
    /// Bytes.
    pub memory: u64,
    pub memory_all: u64,
    pub cached: u64,
    pub promised: u64,
    pub promised_most: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub disks: Vec<Disk>,
    /// Name, and bytes each second in and out.
    pub net: Option<(String, f32, f32)>,
    /// Part that is busy, and bytes of its memory in use.
    pub gpu: Option<(f32, u64)>,
}

/// One answer of Windows about a core.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Core {
    idle: i64,
    /// Contains the time it was idle.
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupts: u32,
}

struct Drive {
    name: String,
    number: u32,
    handle: super::disk::Held,
    last: DISK_PERFORMANCE,
}

/// The counters of the graphics card. They are the only ones that also tell programs apart.
struct Gpu {
    query: PDH_HQUERY,
    load: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    room: Vec<u64>,
}

pub struct Meter {
    room: Vec<u64>,
    cores: Vec<Core>,
    drives: Vec<Drive>,
    net: Option<(MIB_IF_ROW2, u64, u64)>,
    gpu: Option<Gpu>,
    at: Instant,
    looks: u32,
}

fn control<T: Default>(h: &super::disk::Held, code: u32) -> Option<T> {
    let mut out = T::default();
    unsafe { DeviceIoControl(h.0, code, None, 0, Some(&mut out as *mut _ as *mut c_void), size_of::<T>() as u32, None, None) }.ok()?;
    Some(out)
}

/// The disks in this computer with the letters on them.
fn drives() -> Vec<Drive> {
    let mut out: Vec<Drive> = vec![];
    for d in super::space::drives() {
        let letter = &d.root[..2];
        // Without any right it can still be asked, and never wakes up.
        let open = |path: &str| unsafe { CreateFileW(wide(path).ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(super::disk::Held);
        let Some(number) = open(&format!(r"\\.\{letter}")).and_then(|h| control::<STORAGE_DEVICE_NUMBER>(&h, IOCTL_STORAGE_GET_DEVICE_NUMBER)).map(|n| n.DeviceNumber) else { continue };
        if let Some(o) = out.iter_mut().find(|o| o.number == number) {
            o.name = format!("{} {letter}", o.name);
            continue;
        }
        let Some(handle) = open(&format!(r"\\.\PhysicalDrive{number}")) else { continue };
        if let Some(last) = control(&handle, IOCTL_DISK_PERFORMANCE) {
            out.push(Drive { name: letter.into(), number, handle, last });
        }
    }
    out
}

/// The connection that is up and moved the most.
fn net() -> Option<(MIB_IF_ROW2, u64, u64)> {
    unsafe {
        let mut table = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().ok()?;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // The first bit says that it is a real device.
        let best = rows.iter().filter(|r| r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0).max_by_key(|r| r.InOctets + r.OutOctets).copied();
        FreeMibTable(table as *const c_void);
        best.map(|r| (r, r.InOctets, r.OutOctets))
    }
}

impl Gpu {
    fn new() -> Option<Self> {
        let mut g = Self { query: Default::default(), load: Default::default(), memory: Default::default(), room: vec![] };
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut g.query) != 0 {
                return None;
            }
            let add = |path: &str, c: &mut PDH_HCOUNTER| PdhAddEnglishCounterW(g.query, wide(path).ptr(), 0, c) == 0;
            if !add(r"\GPU Engine(*)\Utilization Percentage", &mut g.load) || !add(r"\GPU Adapter Memory(*)\Dedicated Usage", &mut g.memory) {
                return None;
            }
            PdhCollectQueryData(g.query);
        }
        Some(g)
    }

    fn each(&mut self, counter: PDH_HCOUNTER, mut f: impl FnMut(&str, f64)) {
        let (mut size, mut n) = ((self.room.len() * 8) as u32, 0);
        unsafe {
            let mut r = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut n, Some(self.room.as_mut_ptr() as *mut _));
            if r == PDH_MORE_DATA {
                self.room.resize(size as usize / 8 + 1024, 0);
                size = (self.room.len() * 8) as u32;
                r = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut n, Some(self.room.as_mut_ptr() as *mut _));
            }
            if r != 0 {
                return;
            }
            for i in std::slice::from_raw_parts(self.room.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, n as usize) {
                if i.FmtValue.CStatus <= 1 {
                    f(&i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue);
                }
            }
        }
    }

    /// The busiest engine counts, as in the Task Manager, for the card and for each process.
    fn look(&mut self) -> ((f32, u64), HashMap<u32, f32>) {
        unsafe { PdhCollectQueryData(self.query) };
        let (mut all, mut each): (HashMap<String, f64>, HashMap<u32, f32>) = Default::default();
        self.each(self.load, |name, v| {
            // pid_1234_luid_0x0_0x1_phys_0_eng_3_engtype_3D
            let Some((pid, engine)) = name.strip_prefix("pid_").and_then(|n| n.split_once('_')) else { return };
            if v > 0. {
                *all.entry(engine.to_string()).or_default() += v;
                if let Ok(pid) = pid.parse() {
                    let e = each.entry(pid).or_default();
                    *e = e.max(v as f32 / 100.);
                }
            }
        });
        let mut memory = 0.;
        self.each(self.memory, |_, v| memory = v.max(memory));
        ((all.values().fold(0., |a: f64, b| a.max(*b)).min(100.) as f32 / 100., memory as u64), each)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Meter {
    pub fn new() -> Self {
        let mut m = Self { room: vec![0; 1024], cores: vec![], drives: drives(), net: net(), gpu: Gpu::new(), at: Instant::now(), looks: 0 };
        m.look();
        m
    }

    fn cores(&mut self) -> Vec<f32> {
        const CORES: i32 = 8;
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        // The answer has to be exactly as long as there are cores.
        self.room.resize(n * size_of::<Core>() / 8, 0);
        if !procs::ask(CORES, &mut self.room) {
            return vec![];
        }
        let now = unsafe { std::slice::from_raw_parts(self.room.as_ptr() as *const Core, n) }.to_vec();
        let one = |(a, b): (&Core, &Core)| {
            let all = (b.kernel - a.kernel + b.user - a.user).max(1);
            (1. - (b.idle - a.idle) as f32 / all as f32).clamp(0., 1.)
        };
        let out = self.cores.iter().zip(&now).map(one).collect();
        self.cores = now;
        out
    }

    /// The second part is what each process asks of the graphics card.
    pub fn look(&mut self) -> (Load, HashMap<u32, f32>) {
        let span = self.at.elapsed().as_secs_f32().max(0.01);
        self.at = Instant::now();
        self.looks += 1;
        let cores = self.cores();
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let mut p = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        unsafe {
            _ = GlobalMemoryStatusEx(&mut m);
            _ = GetPerformanceInfo(&mut p, p.cb);
        }
        // Drives and networks come and go, though not often.
        if self.looks % 30 == 0 {
            self.drives = drives();
            self.net = net();
        }
        let disks = self.drives.iter_mut().filter_map(|d| {
            let now: DISK_PERFORMANCE = control(&d.handle, IOCTL_DISK_PERFORMANCE)?;
            let last = std::mem::replace(&mut d.last, now);
            let time = (now.QueryTime - last.QueryTime).max(1) as f32;
            let rate = |a: i64, b: i64| ((b - a) as f32 / span).max(0.);
            Some(Disk { name: d.name.clone(), busy: (1. - (now.IdleTime - last.IdleTime) as f32 / time).clamp(0., 1.), read: rate(last.BytesRead, now.BytesRead), write: rate(last.BytesWritten, now.BytesWritten) })
        });
        let disks = disks.collect();
        let net = self.net.as_mut().and_then(|(row, down, up)| {
            unsafe { GetIfEntry2(row) }.ok().ok()?;
            let rate = |a: u64, b: u64| b.saturating_sub(a) as f32 / span;
            let out = (rate(*down, row.InOctets), rate(*up, row.OutOctets));
            (*down, *up) = (row.InOctets, row.OutOctets);
            let end = row.Alias.iter().position(|c| *c == 0).unwrap_or(0);
            Some((String::from_utf16_lossy(&row.Alias[..end]), out.0, out.1))
        });
        let (gpu, each) = self.gpu.as_mut().map(|g| g.look()).map_or((None, HashMap::new()), |(all, each)| (Some(all), each));
        let page = p.PageSize as u64;
        let load = Load {
            cpu: cores.iter().sum::<f32>() / cores.len().max(1) as f32,
            cores,
            memory: m.ullTotalPhys - m.ullAvailPhys,
            memory_all: m.ullTotalPhys,
            cached: p.SystemCache as u64 * page,
            promised: p.CommitTotal as u64 * page,
            promised_most: p.CommitLimit as u64 * page,
            processes: p.ProcessCount,
            threads: p.ThreadCount,
            handles: p.HandleCount,
            disks,
            net,
            gpu,
        };
        (load, each)
    }
}

/// What the maker calls the processor.
pub fn processor() -> String {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let (mut b, mut n) = ([0u16; 128], 256);
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").ptr(), wide("ProcessorNameString").ptr(), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut c_void), Some(&mut n)) };
    if r.is_err() { "Processor".into() } else { String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]).replace("(R)", "").replace("(TM)", "").split_whitespace().collect::<Vec<_>>().join(" ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_make_sense() {
        let mut m = Meter::new();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let (l, _) = m.look();
        assert_eq!(l.cores.len(), std::thread::available_parallelism().unwrap().get());
        assert!((0. ..=1.).contains(&l.cpu) && l.memory > 0 && l.memory < l.memory_all && l.processes > 10 && l.threads > l.processes);
        assert!(l.disks.iter().all(|d| (0. ..=1.).contains(&d.busy) && d.name.ends_with(':')));
    }

    #[test]
    #[ignore = "only measures"]
    fn how_cheap() {
        let t = Instant::now();
        let mut m = Meter::new();
        println!("start: {:?}, {}", t.elapsed(), processor());
        for with in [true, false] {
            if !with {
                m.gpu = None;
            }
            let (l, g) = m.look();
            let t = Instant::now();
            (0..29).for_each(|_| _ = m.look());
            println!("graphics {with}: {:?}, {} busy there, {:?}", t.elapsed() / 29, g.len(), l.gpu);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        let mut l = m.look().0;
        l.net = l.net.map(|n| (String::new(), n.1, n.2));
        println!("{l:?}");
    }
}
