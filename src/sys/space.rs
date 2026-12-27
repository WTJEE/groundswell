//! What takes the space on a drive or in a folder.

use super::disk;
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Storage::FileSystem::*;

/// A folder. All of them lie in one list, a folder's own folders next to each other, so that
/// half a million of them take little memory.
#[derive(Clone, Copy, Default)]
struct Dir {
    parent: u32,
    /// Where its name is in the long string of all names.
    name: u32,
    letters: u16,
    /// Windows did not let us look.
    closed: bool,
    /// It or something in it was not read, so it holds more than its size says.
    part: bool,
    first: u32,
    folders: u32,
    /// Everything below it, too.
    files: u32,
    size: u64,
}

pub struct Big {
    pub size: u64,
    pub name: String,
    pub folder: u32,
}

/// What a scan found.
pub struct Tree {
    pub root: PathBuf,
    dirs: Vec<Dir>,
    names: Vec<u16>,
    /// The largest files, the largest first.
    pub big: Vec<Big>,
    /// Folders Windows did not let us look into.
    pub closed: u32,
    /// Someone stopped before all of it was read.
    pub cut: bool,
    pub time: std::time::Duration,
}

/// How far a scan is.
#[derive(Clone, Default)]
pub struct Way {
    pub files: u64,
    pub size: u64,
    /// The folders at the top, by name.
    pub top: Vec<(String, u64)>,
}

/// How many of the largest files are remembered.
const BIG: usize = 200;
/// Files with several names are only looked for from this size on, and in the folder of
/// Windows, where most of them are. To remember every file would take too much memory.
const TWICE: u64 = 1 << 20;

/// One folder as read from the disk.
#[derive(Default)]
struct Look {
    size: u64,
    files: u32,
    closed: bool,
    /// Nobody looked.
    left: bool,
    folders: Vec<(u32, u16)>,
    names: Vec<u16>,
    /// Files that may have more names, and files that may be among the largest.
    twice: Vec<(u64, u64)>,
    big: Vec<(u64, u64, String)>,
}

fn look(path: &[u16], room: &mut disk::Room, every: bool, floor: u64) -> Look {
    let mut l = Look::default();
    let read = disk::list(path, room, |e| {
        if e.link {
            return;
        }
        if e.folder {
            if !e.cloud {
                l.folders.push((l.names.len() as u32, e.name.len() as u16));
                l.names.extend_from_slice(e.name);
            }
            return;
        }
        l.files += 1;
        l.size += e.size;
        // Some file systems number nothing.
        if e.id != 0 && (e.size >= TWICE || every && e.size > 0) {
            l.twice.push((e.id, e.size));
        }
        if e.size > floor {
            l.big.push((e.size, e.id, String::from_utf16_lossy(e.name)));
        }
    });
    l.closed = read.is_err();
    l
}

fn windows_folder() -> Option<String> {
    super::safe::known(&windows::Win32::UI::Shell::FOLDERID_Windows).map(|p| p.to_string_lossy().to_lowercase())
}

/// Reads everything below `root`. Tells `tell` now and then how far it is, and ends early if
/// `stop` is set, with what it has.
pub fn scan(root: &Path, stop: &AtomicBool, mut tell: impl FnMut(Way) + Send) -> Tree {
    let begun = std::time::Instant::now();
    let mut told = begun;
    let mut t = Tree { root: root.to_path_buf(), dirs: vec![Dir::default()], names: vec![], big: vec![], closed: 0, cut: false, time: Default::default() };
    let windows = windows_folder().unwrap_or_default();
    // Which folder at the top each one belongs to, and whether it is part of Windows.
    let (mut top, mut system): (Vec<u32>, Vec<bool>) = (vec![0], vec![!windows.is_empty() && root.to_string_lossy().to_lowercase().starts_with(&windows)]);
    let mut tops: Vec<u64> = vec![];
    let mut way = Way::default();
    let mut seen: HashSet<u64> = HashSet::new();
    let mut big: BinaryHeap<Reverse<(u64, u32, String)>> = BinaryHeap::new();
    let mut floor = TWICE;
    // A few cores are left for whoever is using the computer, and the rest whenever they are wanted.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads((cores * 3 / 4).max(2)).thread_name(|i| format!("space {i}")).start_handler(|_| step_back()).build() else { return t };
    let mut next = 0;
    pool.install(|| {
        // Outwards from the root, some thousand folders at a time.
        while next < t.dirs.len() && !stop.load(Relaxed) {
            let to = t.dirs.len().min(next + 4096);
            let one = |room: &mut disk::Room, i: usize| if stop.load(Relaxed) { Look { left: true, ..Default::default() } } else { look(&t.wide(i as u32), room, system[i], floor) };
            let found: Vec<Look> = (next..to).into_par_iter().map_init(disk::room, one).collect();
            for (i, l) in (next as u32..).zip(found) {
                let mut size = l.size;
                let mut again = vec![];
                for (id, s) in l.twice {
                    if !seen.insert(id) {
                        size -= s;
                        again.push(id);
                    }
                }
                let base = t.names.len() as u32;
                t.names.extend_from_slice(&l.names);
                let first = t.dirs.len() as u32;
                let d = &mut t.dirs[i as usize];
                (d.size, d.files, d.closed, d.first, d.folders) = (size, l.files, l.closed, first, l.folders.len() as u32);
                d.part = l.closed || l.left;
                t.closed += l.closed as u32;
                t.cut |= l.left;
                for (at, letters) in l.folders {
                    t.dirs.push(Dir { parent: i, name: base + at, letters, ..Default::default() });
                    top.push(if i == 0 { tops.len() as u32 } else { top[i as usize] });
                    let is_windows = || root.join(String::from_utf16_lossy(&l.names[at as usize..][..letters as usize])).to_string_lossy().to_lowercase() == windows;
                    system.push(system[i as usize] || i == 0 && is_windows());
                    if i == 0 {
                        tops.push(0);
                    }
                }
                for (size, id, name) in l.big {
                    if id != 0 && again.contains(&id) {
                        continue;
                    }
                    big.push(Reverse((size, i, name)));
                    if big.len() > BIG {
                        big.pop();
                        floor = big.peek().map_or(floor, |b| b.0.0);
                    }
                }
                way.files += l.files as u64;
                way.size += size;
                if i > 0 {
                    tops[top[i as usize] as usize] += size;
                }
            }
            next = to;
            if told.elapsed().as_millis() > 150 {
                told = std::time::Instant::now();
                way.top = t.folders(0).map(|i| t.name(i)).zip(tops.iter().copied()).collect();
                tell(way.clone());
            }
        }
    });
    // What is still in the list was found, but not read.
    let read = next.min(t.dirs.len());
    t.cut |= read < t.dirs.len();
    t.dirs[read..].iter_mut().for_each(|d| d.part = true);
    // From the outside in, every folder adds what it has to the one it is in.
    for i in (1..t.dirs.len()).rev() {
        let d = t.dirs[i];
        let p = &mut t.dirs[d.parent as usize];
        p.size += d.size;
        p.files += d.files;
        p.part |= d.part;
    }
    t.big = big.into_iter().map(|Reverse((size, folder, name))| Big { size, name, folder }).collect();
    t.big.sort_by_key(|b| Reverse(b.size));
    t.dirs.shrink_to_fit();
    t.names.shrink_to_fit();
    t.time = begun.elapsed();
    t
}

impl Tree {
    fn letters(&self, i: u32) -> &[u16] {
        let d = &self.dirs[i as usize];
        &self.names[d.name as usize..][..d.letters as usize]
    }

    pub fn name(&self, i: u32) -> String {
        if i == 0 { self.root.to_string_lossy().into() } else { String::from_utf16_lossy(self.letters(i)) }
    }

    fn line(&self, mut i: u32) -> Vec<u32> {
        let mut out = vec![];
        while i != 0 {
            out.push(i);
            i = self.dirs[i as usize].parent;
        }
        out.reverse();
        out
    }

    /// The path as Windows wants it.
    fn wide(&self, i: u32) -> Vec<u16> {
        let mut out = disk::verbatim(&self.root);
        for i in self.line(i) {
            out = disk::below(&out, self.letters(i));
        }
        out
    }

    pub fn path(&self, i: u32) -> PathBuf {
        self.line(i).into_iter().fold(self.root.clone(), |p, i| p.join(self.name(i)))
    }

    /// The folder and all it is in, from the root down.
    pub fn trail(&self, i: u32) -> Vec<u32> {
        [0].into_iter().chain(self.line(i)).collect()
    }

    pub fn size(&self, i: u32) -> u64 {
        self.dirs[i as usize].size
    }

    pub fn files(&self, i: u32) -> u32 {
        self.dirs[i as usize].files
    }

    pub fn is_closed(&self, i: u32) -> bool {
        self.dirs[i as usize].closed
    }

    /// Whether everything in it was read.
    pub fn is_whole(&self, i: u32) -> bool {
        !self.dirs[i as usize].part
    }

    pub fn folders(&self, i: u32) -> impl Iterator<Item = u32> + use<> {
        let d = self.dirs[i as usize];
        d.first..d.first + d.folders
    }

    /// Takes something out that is not there any more: a folder, or a file in it.
    pub fn forget(&mut self, folder: u32, name: Option<&str>, size: u64, files: u32) {
        let gone: Vec<bool> = self.big.iter().map(|b| name.map_or_else(|| self.trail(b.folder).contains(&folder), |n| b.folder == folder && b.name == n)).collect();
        let mut gone = gone.into_iter();
        self.big.retain(|_| !gone.next().unwrap_or(false));
        let mut i = folder;
        loop {
            let d = &mut self.dirs[i as usize];
            d.size = d.size.saturating_sub(size);
            d.files = d.files.saturating_sub(files);
            if i == 0 {
                return;
            }
            i = d.parent;
        }
    }

    /// A made-up one, for pictures. Folders come before what is in them.
    pub fn made_up(root: &str, all: &[(&str, u64, u32)], big: &[(&str, &str, u64)]) -> Self {
        let mut t = Tree { root: root.into(), dirs: vec![Dir::default()], names: vec![], big: vec![], closed: 0, cut: false, time: std::time::Duration::from_millis(5400) };
        let mut paths = vec![String::new()];
        let mut at = 0;
        while at < t.dirs.len() {
            let first = t.dirs.len() as u32;
            for (p, size, files) in all {
                let (above, name) = p.rsplit_once('\\').unwrap_or(("", p));
                if above == paths[at] {
                    let start = t.names.len();
                    t.names.extend(name.encode_utf16());
                    t.dirs.push(Dir { parent: at as u32, name: start as u32, letters: (t.names.len() - start) as u16, size: *size, files: *files, ..Default::default() });
                    paths.push(p.to_string());
                }
            }
            (t.dirs[at].first, t.dirs[at].folders) = (first, t.dirs.len() as u32 - first);
            at += 1;
        }
        let (size, files) = t.folders(0).map(|i| (t.size(i), t.files(i))).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        (t.dirs[0].size, t.dirs[0].files) = (size, files);
        t.big = big.iter().map(|(folder, name, size)| Big { size: *size, name: name.to_string(), folder: paths.iter().position(|p| p == folder).unwrap_or(0) as u32 }).collect();
        t
    }
}

/// The files of one folder, the largest first.
pub fn files(folder: &Path) -> Vec<(String, u64)> {
    let mut out = vec![];
    _ = disk::list(&disk::verbatim(folder), &mut disk::room(), |e| {
        if !e.folder && !e.link {
            out.push((String::from_utf16_lossy(e.name), e.size));
        }
    });
    out.sort_by(|a: &(String, u64), b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// `C:\`.
    pub root: String,
    pub name: String,
    pub total: u64,
    pub free: u64,
}

/// The drives in this computer. Others, such as those of a network, may let one wait.
pub fn drives() -> Vec<Drive> {
    use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
    // An empty card reader is no reason to ask for a card.
    _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    let letters = unsafe { GetLogicalDrives() };
    let one = |i: u32| {
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let w = super::wide(&root);
        let (mut total, mut free, mut name) = (0, 0, [0u16; 64]);
        unsafe {
            // Removable and fixed.
            if !(2..=3).contains(&GetDriveTypeW(w.ptr())) {
                return None;
            }
            GetDiskFreeSpaceExW(w.ptr(), None, Some(&mut total), Some(&mut free)).ok()?;
            _ = GetVolumeInformationW(w.ptr(), Some(&mut name), None, None, None, None);
        }
        let end = name.iter().position(|c| *c == 0).unwrap_or(0);
        Some(Drive { root, name: String::from_utf16_lossy(&name[..end]), total, free })
    };
    (0..26).filter(|i| letters & (1 << i) != 0).filter_map(one).collect()
}

pub type Stop = Arc<AtomicBool>;

/// Lets everything else on the computer go first.
pub fn step_back() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

#[cfg(test)]
mod tests {
    use super::super::safe::tests::{Yard, junction};
    use super::*;

    #[test]
    fn everything_is_counted_once() {
        let y = Yard::new("space");
        let big = y.0.join(r"a\big.bin");
        y.file(r"a\1");
        y.file(r"a\deep\2");
        y.file(r"b\3");
        std::fs::write(&big, vec![1u8; 3 << 20]).unwrap();
        // A second name, and a way round in a circle.
        std::fs::hard_link(&big, y.0.join(r"b\again.bin")).unwrap();
        junction(&y.0.join(r"b\round"), &y.0);
        let mut t = scan(&y.0, &AtomicBool::new(false), |_| ());
        assert_eq!((t.files(0), t.dirs.len(), t.closed, t.big.len()), (5, 4, 0, 1));
        assert_eq!(t.size(0), (3 << 20) + 3 * 12288);
        let names: Vec<_> = t.folders(0).map(|i| t.name(i)).collect();
        assert_eq!(names, ["a", "b"]);
        let a = t.folders(0).next().unwrap();
        let deep = t.folders(a).next().unwrap();
        assert_eq!((t.path(deep), t.size(deep), t.trail(deep)), (y.0.join(r"a\deep"), 12288, vec![0, a, deep]));
        assert_eq!(t.big[0].name, "big.bin");
        t.forget(a, Some("big.bin"), 3 << 20, 1);
        assert_eq!((t.size(0), t.files(a), t.big.len()), (3 * 12288, 2, 0));
        assert_eq!(files(&y.0.join("a")).len(), 2);
    }

    #[test]
    fn what_was_stopped_says_so() {
        let y = Yard::new("cut");
        y.file(r"a\deep\1");
        let whole = scan(&y.0, &AtomicBool::new(false), |_| ());
        assert!(!whole.cut && whole.is_whole(0));
        let t = scan(&y.0, &AtomicBool::new(true), |_| ());
        assert!(t.cut && !t.is_whole(0));
    }

    #[test]
    fn a_made_up_one_looks_the_same() {
        let t = Tree::made_up("C:\\", &[("Users", 50, 5), ("Windows", 20, 2), (r"Users\Public", 50, 5)], &[("Users", "a", 9)]);
        assert_eq!((t.size(0), t.files(0)), (70, 7));
        assert_eq!(t.path(3), PathBuf::from(r"C:\Users\Public"));
        assert_eq!(t.path(t.big[0].folder), PathBuf::from(r"C:\Users"));
    }

    #[test]
    #[ignore = "reads the names of all files on a drive"]
    fn how_fast() {
        let root = std::env::var("GROUNDSWELL_SCAN").unwrap_or("C:\\".into());
        for _ in 0..2 {
            let t = scan(Path::new(&root), &AtomicBool::new(false), |_| ());
            let kept = t.dirs.len() * size_of::<Dir>() + t.names.len() * 2;
            println!("{} files, {} folders, {} closed, {}, {:?}, kept {}", t.files(0), t.dirs.len(), t.closed, disk::bytes(t.size(0)), t.time, disk::bytes(kept as u64));
        }
        for d in drives() {
            println!("used {} of {}", disk::bytes(d.total - d.free), disk::bytes(d.total));
        }
    }
}
