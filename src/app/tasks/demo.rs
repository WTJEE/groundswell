//! A made-up computer, for pictures. Only programs that come with Windows.

use super::*;
use crate::sys::boot::Entry;
use crate::sys::load::{Disk, Load};

/// Name, file, processes, whether it has a window, processor in thousandths, megabytes,
/// kilobytes a second, graphics in thousandths.
const ALL: [(&str, &str, u32, bool, u32, u64, u32, u32); 22] = [
    ("Photos", r"C:\Windows\System32\mspaint.exe", 4, true, 62, 412, 1800, 84),
    ("Notepad", r"C:\Windows\System32\notepad.exe", 1, true, 1, 48, 0, 0),
    ("Calculator", r"C:\Windows\System32\calc.exe", 1, true, 0, 36, 0, 0),
    ("Terminal", r"C:\Windows\System32\cmd.exe", 5, true, 24, 186, 640, 6),
    ("Character Map", r"C:\Windows\System32\charmap.exe", 1, true, 0, 12, 0, 0),
    ("Remote Desktop", r"C:\Windows\System32\mstsc.exe", 1, true, 9, 134, 220, 31),
    ("Groundswell", r"C:\Program Files\Groundswell\groundswell.exe", 2, false, 3, 41, 0, 2),
    ("Backup", r"C:\Program Files\Backup\backup.exe", 1, false, 18, 96, 24_300, 0),
    ("Sound driver", r"C:\Program Files\Sound\sound.exe", 1, false, 1, 22, 0, 0),
    ("Cloud folder", r"C:\Program Files\Cloud\cloud.exe", 3, false, 4, 158, 310, 0),
    ("Update helper", r"C:\Program Files\Update\update.exe", 1, false, 0, 9, 0, 0),
    ("Printer", r"C:\Program Files\Printer\printer.exe", 1, false, 0, 14, 0, 0),
    ("Services of Windows", r"C:\Windows\System32\svchost.exe", 64, false, 11, 684, 130, 0),
    ("Windows Explorer", r"C:\Windows\explorer.exe", 1, false, 6, 208, 40, 9),
    ("Desktop Window Manager", r"C:\Windows\System32\dwm.exe", 1, false, 14, 96, 0, 72),
    ("System", "", 1, false, 7, 1, 420, 3),
    ("Client Server Runtime Process", r"C:\Windows\System32\csrss.exe", 1, false, 1, 3, 0, 0),
    ("Local Security Authority Process", r"C:\Windows\System32\lsass.exe", 1, false, 0, 12, 0, 0),
    ("Windows Logon Application", r"C:\Windows\System32\winlogon.exe", 1, false, 0, 2, 0, 0),
    ("Search Indexer", r"C:\Windows\System32\SearchIndexer.exe", 1, false, 2, 44, 90, 0),
    ("Shell Infrastructure Host", r"C:\Windows\System32\sihost.exe", 1, false, 0, 9, 0, 0),
    ("Windows Audio", r"C:\Windows\System32\audiodg.exe", 1, false, 3, 18, 0, 0),
];

pub fn fill(t: &mut Tasks) {
    let mut pid = 1000;
    let hour = 36_000_000_000i64;
    for (name, path, n, seen, cpu, memory, disk, gpu) in ALL {
        let born = crate::sys::disk::now() - 5 * hour + pid as i64;
        let lead = Key { pid, born };
        let file = path.rsplit('\\').next().filter(|f| !f.is_empty()).unwrap_or(name);
        // The first of them does most of it.
        let share = |i: u32, all: f32| if n == 1 { all } else if i == 0 { all * 0.55 } else { all * 0.45 / (n - 1) as f32 };
        for i in 0..n {
            let key = Key { pid, born: born + i as i64 };
            let gpu = share(i, gpu as f32) / 1000.;
            t.procs.push(Proc { key, parent: lead.pid, name: file.into(), threads: 6 + pid % 31, handles: 240, memory: share(i, (memory << 20) as f32) as u64, cpu: share(i, cpu as f32) / 1000., disk: share(i, disk as f32 * 1024.), gpu, lead });
            let right = if procs::vital(file, path) { Right::Vital } else if name == "Backup" { Right::Admin } else { Right::Yes };
            t.about.insert(key, About { key, path: path.into(), title: Some(name.into()), right, services: vec![] });
            pid += 4;
        }
        if seen {
            t.windows.insert(lead.pid, vec![1]);
        }
    }
    t.open.insert(t.procs[0].key);
    t.count();
    let wave = |i: usize, base: f32, a: f32, b: f32, s: f32| (base + a * (i as f32 * 0.19 * s).sin() + b * (i as f32 * 0.61 * s + 1.).sin()).clamp(0.005, 1.);
    let gb = |n: f32| (n * (1u64 << 30) as f32) as u64;
    for i in 0..=60 {
        let k = i as f32;
        let cores = (0..12).map(|c| wave(i + c * 17, 0.10 + 0.025 * c as f32, 0.09, 0.07, 1. + 0.13 * c as f32)).collect();
        let disk = |name: &str, base: f32, read: f32, write: f32| Disk { name: name.into(), busy: wave(i, base, base * 0.7, base * 0.5, 1.4), read, write };
        t.load = Load {
            cpu: wave(i, 0.21, 0.07, 0.05, 1.),
            cores,
            memory: gb(13.8 + 0.5 * (k * 0.08).sin()),
            memory_all: gb(31.9),
            cached: gb(9.4),
            promised: gb(18.2),
            promised_most: gb(36.7),
            processes: 93,
            threads: 1846,
            handles: 48_210,
            disks: vec![disk("C:", 0.16, 3.4e6, 24.9e6), disk("D:", 0.03, 1.1e5, 0.)],
            net: Some(("Ethernet".into(), 2.6e6 * wave(i, 0.5, 0.3, 0.2, 0.9), 4.1e5 * wave(i, 0.5, 0.2, 0.2, 1.3))),
            gpu: Some((wave(i, 0.19, 0.08, 0.05, 0.8), gb(2.1))),
        };
        t.past.add(&t.load);
    }
    t.processor = "8-Core Processor".into();
    let start = |name: &str, at: usize, shared, on| Entry::made_up(name, ALL[at].1, shared, on);
    t.starts = Some(vec![start("Cloud folder", 9, false, true), start("Groundswell", 6, false, true), start("Notepad", 1, false, false), start("Remote Desktop", 5, false, false), start("Backup", 7, true, true), start("Printer", 11, true, false), start("Sound driver", 8, true, true)]);
    t.ready = true;
}
