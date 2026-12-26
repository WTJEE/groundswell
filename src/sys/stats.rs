//! How busy the computer is.

use super::{Event, Tx, com, thread, wide};
use std::time::Duration;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// 0..1.
    pub cpu: f32,
    pub memory: f32,
    /// Gigabytes.
    pub memory_used: f32,
    pub disk: f32,
    pub disk_free: f32,
    /// Part that is left, whether it charges, and the seconds that remain.
    pub battery: Option<(f32, bool, Option<u32>)>,
    /// Name of the network and whether it comes through the air.
    pub network: Option<(String, bool)>,
}

fn ticks() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = Default::default();
    unsafe { _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let n = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    (n(idle), n(kernel) + n(user))
}

fn network() -> Option<(String, bool)> {
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    Some((p.ProfileName().ok()?.to_string(), p.IsWlanConnectionProfile().unwrap_or(false)))
}

pub fn read(before: &mut (u64, u64)) -> Stats {
    let now = ticks();
    let (idle, all) = (now.0 - before.0, (now.1 - before.1).max(1));
    *before = now;
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let (mut free, mut total) = (0, 0);
    let mut p = SYSTEM_POWER_STATUS::default();
    unsafe {
        _ = GlobalMemoryStatusEx(&mut m);
        _ = GetDiskFreeSpaceExW(wide("C:\\").ptr(), Some(&mut free), Some(&mut total), None);
        _ = GetSystemPowerStatus(&mut p);
    }
    const GB: f32 = (1u64 << 30) as f32;
    let used = (m.ullTotalPhys - m.ullAvailPhys) as f32;
    Stats {
        cpu: 1.0 - (idle as f32 / all as f32).min(1.0),
        memory: used / m.ullTotalPhys.max(1) as f32,
        memory_used: used / GB,
        disk: 1.0 - free as f32 / total.max(1) as f32,
        disk_free: free as f32 / GB,
        battery: (p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100).then(|| (p.BatteryLifePercent as f32 / 100.0, p.ACLineStatus == 1, (p.BatteryLifeTime != u32::MAX).then_some(p.BatteryLifeTime))),
        network: network(),
    }
}

pub fn start(tx: Tx) {
    thread("stats", move || {
        com();
        let mut before = ticks();
        loop {
            std::thread::sleep(Duration::from_millis(2000));
            if tx.send_blocking(Event::Stats(read(&mut before))).is_err() {
                return;
            }
        }
    });
}

/// Year, month, day, hour, minute, second here.
pub fn clock() -> [u32; 6] {
    let t = unsafe { GetLocalTime() };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond].map(u32::from)
}
