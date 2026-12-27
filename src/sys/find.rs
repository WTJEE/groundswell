//! Finds files by name on all drives at once.
//!
//! The names of a drive stand one after the other in one file, which is looked through as it
//! lies in memory. Windows writes down in which folders something changed, and tells so without
//! special rights. Only those folders are read again, so the names are never old and nothing
//! has to watch the disk in the meantime.

use super::disk::{self, SHARED};
use super::folder::{self, DIR, Folder, HIDDEN, Wanted};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, w};

/// No name on Windows has letters like these, so they stand behind each one and say what it is.
/// Before a name with marks stands the same one without them, for searching.
const FILE: u8 = 1;
const FOLDER: u8 = 2;
/// Added for hidden ones.
const VEILED: u8 = 2;
const BARE: u8 = 5;

/// In `Dir::up`: programs keep their own things in here.
const JUNK: u32 = 1 << 31;
const NONE: u32 = JUNK - 1;
const MAGIC: u64 = u64::from_le_bytes(*b"gswnam01");
const HEAD: usize = 64;

/// A folder. Its number is its place in the list.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Dir {
    /// The number Windows knows it by.
    id: u64,
    up: u32,
    /// Where its name is, and from where to where the names in it are.
    name: u32,
    begin: u32,
    end: u32,
}

/// A folder that has to be read.
struct Todo {
    up: u32,
    id: u64,
    name: u32,
    path: Vec<u16>,
}

/// What is in one folder, not yet in its place.
#[derive(Default)]
struct Part {
    text: Vec<u8>,
    /// The folders in it that can be read: where the name is, the number, the path.
    below: Vec<(u32, u64, Vec<u16>)>,
}

/// Names that are being collected. They go on where others end.
#[derive(Default)]
struct Names {
    text: Vec<u8>,
    dirs: Vec<Dir>,
    text_from: u32,
    dirs_from: u32,
}

fn is_end(b: u8) -> bool {
    matches!(b, 1..=4)
}

/// Whether this folder only holds what programs keep for themselves.
pub fn is_junk(name: &[u8], up: u32) -> bool {
    const ALL: [&str; 12] = ["appdata", "programdata", "windows", "windows.old", "node_modules", "site-packages", "__pycache__", "target", "winsxs", "system volume information", "windowsapps", "vendor"];
    up & JUNK != 0 || matches!(name.first(), Some(b'.' | b'$')) || ALL.iter().any(|a| name.eq_ignore_ascii_case(a.as_bytes()))
}

fn list(path: &[u16], room: &mut disk::Room) -> Option<Part> {
    let mut p = Part::default();
    let mut small = vec![];
    disk::list(path, room, |e| {
        let at = p.text.len();
        if e.name.iter().all(|c| (6..128).contains(c)) {
            p.text.extend(e.name.iter().map(|c| *c as u8));
        } else {
            let name = OsString::from_wide(e.name);
            let name = name.as_encoded_bytes();
            if name.iter().any(|b| *b <= BARE) {
                return;
            }
            folder::bare(name, &mut small);
            p.text.extend_from_slice(&small);
            p.text.push(BARE);
            p.text.extend_from_slice(name);
        }
        p.text.push(if e.folder { FOLDER } else { FILE } + if e.hidden { VEILED } else { 0 });
        // What leads elsewhere is found there, and nothing is fetched only to know its name.
        if e.folder && !e.link && !e.cloud {
            p.below.push((at as u32, e.id, disk::below(path, e.name)));
        }
    })
    .ok()?;
    Some(p)
}

/// The name that begins here, as it is written.
fn written(text: &[u8]) -> &[u8] {
    let end = text.iter().position(|b| is_end(*b)).unwrap_or(text.len());
    let name = &text[..end];
    name.iter().position(|b| *b == BARE).map_or(name, |i| &name[i + 1..])
}

impl Names {
    /// Puts the contents of a folder behind all others. None if there is no more room.
    fn put(&mut self, p: &Part) -> Option<(u32, u32)> {
        let begin = self.text_from.checked_add(u32::try_from(self.text.len()).ok()?)?;
        let end = begin.checked_add(u32::try_from(p.text.len()).ok()?)?;
        self.text.extend_from_slice(&p.text);
        Some((begin, end))
    }

    /// Reads these folders and everything below them.
    fn grow(&mut self, first: Vec<Todo>, workers: usize, stop: &AtomicBool) {
        let state = Mutex::new((self, first, 0));
        let more = Condvar::new();
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut room = disk::room();
                    let mut all = state.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if stop.load(Relaxed) || all.1.is_empty() && all.2 == 0 {
                            return more.notify_all();
                        }
                        let Some(t) = all.1.pop() else {
                            all = more.wait(all).unwrap_or_else(|e| e.into_inner());
                            continue;
                        };
                        all.2 += 1;
                        drop(all);
                        let part = list(&t.path, &mut room);
                        all = state.lock().unwrap_or_else(|e| e.into_inner());
                        all.2 -= 1;
                        if let Some(p) = part
                            && let Some((begin, end)) = all.0.put(&p)
                        {
                            let n = all.0.dirs_from + all.0.dirs.len() as u32;
                            all.0.dirs.push(Dir { id: t.id, up: t.up, name: t.name, begin, end });
                            let up = n | t.up & JUNK;
                            all.1.extend(p.below.into_iter().map(|(at, id, path)| {
                                let junk = if is_junk(written(&p.text[at as usize..]), up) { JUNK } else { 0 };
                                Todo { up: n | junk, id, name: begin + at, path }
                            }));
                        }
                        more.notify_all();
                    }
                });
            }
        });
    }
}

// ---------------------------------------------------------------- the journal

/// What Windows writes down about the changes on a drive.
struct Journal {
    drive: disk::Held,
    id: u64,
    first: i64,
    next: i64,
}

impl Journal {
    fn open(root: &str) -> Option<Self> {
        let drive: Vec<u16> = format!(r"\\.\{}", root.get(..2)?).encode_utf16().chain([0]).collect();
        let drive = unsafe { CreateFileW(PCWSTR(drive.as_ptr()), FILE_TRAVERSE.0, SHARED, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }.map(disk::Held).ok()?;
        let (mut d, mut got) = (USN_JOURNAL_DATA_V0::default(), 0);
        unsafe { DeviceIoControl(drive.0, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&raw mut d as *mut c_void), size_of_val(&d) as u32, Some(&mut got), None) }.ok()?;
        Some(Self { drive, id: d.UsnJournalID, first: d.FirstUsn, next: d.NextUsn })
    }

    /// Adds the numbers of all folders in which something came, went or got another name, and
    /// says how far it read. None if some of it is no longer there.
    fn since(&self, mut at: i64, seen: &mut HashSet<u64>) -> Option<i64> {
        let mut room = vec![0u64; 32 << 10];
        while at < self.next {
            let ask = READ_USN_JOURNAL_DATA_V1 {
                StartUsn: at,
                ReasonMask: USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_OLD_NAME | USN_REASON_RENAME_NEW_NAME | USN_REASON_HARD_LINK_CHANGE,
                UsnJournalID: self.id,
                MinMajorVersion: 2,
                MaxMajorVersion: 3,
                ..Default::default()
            };
            let mut got = 0;
            unsafe { DeviceIoControl(self.drive.0, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, Some(&raw const ask as *const c_void), size_of_val(&ask) as u32, Some(room.as_mut_ptr() as *mut c_void), (room.len() * 8) as u32, Some(&mut got), None) }.ok()?;
            // SAFETY: the room is that large, and Windows filled this much of it.
            let bytes = unsafe { std::slice::from_raw_parts(room.as_ptr() as *const u8, (got as usize).min(room.len() * 8)) };
            let number = |i: usize| Some(u64::from_le_bytes(bytes.get(i..i + 8)?.try_into().ok()?));
            let to = number(0)? as i64;
            let mut i = 8;
            while let Some(head) = number(i) {
                let (long, version) = (head as u32 as usize, (head >> 32) as u16);
                // The number of the folder comes behind the one of the file, which is longer in the new kind.
                seen.insert(number(i + if version == 2 { 16 } else { 24 })?);
                if long < 60 {
                    break;
                }
                i += long;
            }
            if to <= at {
                break;
            }
            at = to;
        }
        Some(at.max(self.next))
    }
}

// ---------------------------------------------------------------- files

/// A file as it lies in memory. It costs nothing that Windows could not take back.
struct Map(*const u8, usize);

// SAFETY: nobody writes to it.
unsafe impl Send for Map {}
unsafe impl Sync for Map {}

impl Drop for Map {
    fn drop(&mut self) {
        unsafe { _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.0 as *mut c_void }) };
    }
}

impl Map {
    fn open(path: &Path) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        // Others may read it, too, and take it away when it is old.
        let file = std::fs::File::open(path).ok()?;
        let long = file.metadata().ok()?.len();
        unsafe {
            let map = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).map(disk::Held).ok()?;
            let at = MapViewOfFile(map.0, FILE_MAP_READ, 0, 0, 0).Value;
            (!at.is_null()).then_some(Self(at as *const u8, long as usize))
        }
    }

    fn part<T>(&self, at: usize, n: usize) -> &[T] {
        assert!(at + n * size_of::<T>() <= self.1 && (self.0 as usize + at).is_multiple_of(align_of::<T>()));
        // SAFETY: just checked, and only used for plain numbers.
        unsafe { std::slice::from_raw_parts(self.0.add(at) as *const T, n) }
    }
}

/// Where the names of a drive are kept. Files in use cannot be replaced, so each has its own name.
fn kept(root: &str) -> Vec<PathBuf> {
    let start = format!("names-{}-", mark(root));
    let mut all: Vec<PathBuf> = std::fs::read_dir(home()).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&start)).map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "idx")).collect();
    // The names hold the time, so the last one is the newest.
    all.sort();
    all
}

fn mark(root: &str) -> String {
    root.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn home() -> PathBuf {
    if cfg!(test) { std::env::temp_dir().join("groundswell-names-test") } else { crate::keep::local().unwrap_or_default().join("Names") }
}

fn write(path: &Path, parts: &[&[u8]], small: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::windows::io::AsRawHandle;
    let new = path.with_extension("new");
    let done = (|| {
        let mut f = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&new)?;
        parts.iter().try_for_each(|p| f.write_all(p))?;
        if small {
            // Windows packs it, to about a third, and unpacks what is read by itself. The numbers
            // say: a file of its own, packed with XPRESS8K. Where that cannot be done it stays large.
            let how: [u32; 5] = [1, 2, 1, 2, 0];
            unsafe { _ = DeviceIoControl(HANDLE(f.as_raw_handle()), FSCTL_SET_EXTERNAL_BACKING, Some(how.as_ptr() as *const c_void), size_of_val(&how) as u32, None, 0, None, None) };
        }
        f.sync_all()?;
        drop(f);
        std::fs::rename(&new, path)
    })();
    if done.is_err() {
        _ = std::fs::remove_file(&new);
    }
    done
}

fn raw<T: Copy>(all: &[T]) -> &[u8] {
    // SAFETY: only used for numbers and for `Dir`, which has no gaps.
    unsafe { std::slice::from_raw_parts(all.as_ptr() as *const u8, size_of_val(all)) }
}

fn serial(root: &str) -> Option<u32> {
    let wide: Vec<u16> = root.get(..3)?.encode_utf16().chain([0]).collect();
    let mut n = 0;
    unsafe { GetVolumeInformationW(PCWSTR(wide.as_ptr()), None, Some(&mut n), None, None, None) }.ok()?;
    Some(n)
}

fn save(root: &str, names: &Names, journal: u64, next: i64) -> Option<()> {
    let made = disk::now();
    let mut order: Vec<u32> = (0..names.dirs.len() as u32).collect();
    order.par_sort_unstable_by_key(|n| names.dirs[*n as usize].id);
    let head: [u64; HEAD / 8] = [MAGIC, made as u64, journal, next as u64, names.dirs.len() as u64, names.text.len() as u64, serial(root)? as u64, 0];
    std::fs::create_dir_all(home()).ok()?;
    let old = kept(root);
    write(&home().join(format!("names-{}-{made:020}.idx", mark(root))), &[raw(&head), raw(&names.dirs), raw(&order), &names.text], true).ok()?;
    // One that is still in use goes the next time.
    old.iter().for_each(|p| {
        _ = std::fs::remove_file(p.with_extension("log"));
        _ = std::fs::remove_file(p);
    });
    Some(())
}

// ---------------------------------------------------------------- a drive

/// The names of one drive, and what changed since they were written down.
struct Volume {
    root: String,
    file: PathBuf,
    map: Map,
    dirs: usize,
    text: usize,
    made: i64,
    journal: u64,
    next: i64,
    /// Folders that were read again, or are new.
    late: Names,
    /// Where the names of `late` belong, in order.
    parts: Vec<(u32, u32)>,
    changed: HashMap<u32, Dir>,
    ids: HashMap<u64, u32>,
    gone: HashSet<u32>,
    /// The journal was read to its end, so everything in here is as it is now.
    fresh: bool,
}

/// One name that fits. The smallest is the best.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
    key: u32,
    at: u32,
    dir: u32,
}

impl Volume {
    fn open(root: &str) -> Option<Self> {
        kept(root).into_iter().rev().find_map(|p| Self::of(root, p))
    }

    fn of(root: &str, file: PathBuf) -> Option<Self> {
        let map = Map::open(&file)?;
        if map.1 < HEAD {
            return None;
        }
        let h: [u64; HEAD / 8] = map.part::<u64>(0, HEAD / 8).try_into().ok()?;
        let (dirs, text) = (h[4] as usize, h[5] as usize);
        let whole = dirs.checked_mul(size_of::<Dir>() + 4)?.checked_add(HEAD)?.checked_add(text)?;
        if h[0] != MAGIC || whole != map.1 || dirs == 0 || dirs >= NONE as usize || text > u32::MAX as usize || serial(root).map(u64::from) != Some(h[6]) {
            return None;
        }
        let late = Names { text_from: text as u32, dirs_from: dirs as u32, ..Default::default() };
        Some(Self { root: root.into(), file, map, dirs, text, made: h[1] as i64, journal: h[2], next: h[3] as i64, late, parts: vec![], changed: HashMap::new(), ids: HashMap::new(), gone: HashSet::new(), fresh: false })
    }

    fn old_dirs(&self) -> &[Dir] {
        self.map.part(HEAD, self.dirs)
    }

    fn old_text(&self) -> &[u8] {
        self.map.part(HEAD + self.dirs * (size_of::<Dir>() + 4), self.text)
    }

    fn dir(&self, n: u32) -> Dir {
        if !self.changed.is_empty()
            && let Some(d) = self.changed.get(&n)
        {
            return *d;
        }
        let n = n as usize;
        if n < self.dirs { self.old_dirs()[n] } else { self.late.dirs[n - self.dirs] }
    }

    fn number(&self, id: u64) -> Option<u32> {
        if let Some(n) = self.ids.get(&id) {
            return Some(*n);
        }
        let (order, dirs) = (self.map.part::<u32>(HEAD + self.dirs * size_of::<Dir>(), self.dirs), self.old_dirs());
        order.binary_search_by_key(&id, |n| dirs[*n as usize].id).ok().map(|i| order[i])
    }

    fn at(&self, at: u32) -> &[u8] {
        let at = at as usize;
        if at < self.text { &self.old_text()[at..] } else { &self.late.text[at - self.text..] }
    }

    /// The folders from this one up to the root.
    fn chain(&self, n: u32) -> impl Iterator<Item = (u32, Dir)> + '_ {
        let mut next = Some(n);
        // Two folders that were swapped may stand in each other for a moment.
        std::iter::from_fn(move || {
            let n = next?;
            let d = self.dir(n);
            next = Some(d.up & !JUNK).filter(|u| *u != NONE);
            Some((n, d))
        })
        .take(512)
    }

    /// Whether it is still there, and below another one if that is asked.
    fn stands(&self, n: u32, below: Option<u32>) -> bool {
        if self.gone.is_empty() && below.is_none() {
            return true;
        }
        let mut found = below.is_none();
        for (n, _) in self.chain(n) {
            if self.gone.contains(&n) {
                return false;
            }
            found |= below == Some(n);
            if found && self.gone.is_empty() {
                break;
            }
        }
        found
    }

    /// The path of a folder, the root written as it was given and without a stroke at the end.
    fn path(&self, n: u32) -> OsString {
        let names: Vec<&[u8]> = self.chain(n).filter(|(_, d)| d.up & !JUNK != NONE).map(|(_, d)| written(self.at(d.name))).collect();
        let mut out = OsString::from(self.root.trim_end_matches('\\'));
        for name in names.into_iter().rev() {
            out.push("\\");
            // SAFETY: the bytes came from an OsStr and were cut where it began and ended.
            out.push(unsafe { OsStr::from_encoded_bytes_unchecked(name) });
        }
        out
    }

    fn wide(&self, n: u32) -> Vec<u16> {
        let mut p = self.path(n);
        if n == 0 {
            p.push("\\");
        }
        disk::verbatim(Path::new(&p))
    }

    /// The number of a folder, by its path.
    fn seek(&self, path: &Path) -> Option<u32> {
        let path = path.to_str()?.trim_end_matches('\\');
        let root = self.root.trim_end_matches('\\');
        let rest = path.get(root.len()..).filter(|_| path[..root.len()].eq_ignore_ascii_case(root))?;
        if !rest.is_empty() && !rest.starts_with('\\') {
            return None;
        }
        let mut n = 0;
        for name in rest.split('\\').filter(|p| !p.is_empty()) {
            let name = name.to_lowercase();
            let d = self.dir(n);
            n = (0..(self.dirs + self.late.dirs.len()) as u32).into_par_iter().find_any(|c| {
                let c_dir = self.dir(*c);
                c_dir.up & !JUNK == n && (d.begin..d.end).contains(&c_dir.name) && !self.gone.contains(c) && String::from_utf8_lossy(written(self.at(c_dir.name))).to_lowercase() == name
            })?;
        }
        Some(n)
    }

    /// Reads what changed since. False if Windows no longer knows, so all has to be read anew.
    fn refresh(&mut self) -> bool {
        self.fresh = false;
        let Some(j) = Journal::open(&self.root).filter(|j| j.id == self.journal && j.first <= self.next) else { return false };
        let mut ids = if self.changed.is_empty() && self.late.dirs.is_empty() { self.noted(&j).unwrap_or_default() } else { HashSet::new() };
        let Some(next) = j.since(self.next, &mut ids) else { return false };
        self.next = next;
        let list = ids.iter().filter_map(|id| self.number(*id)).filter(|n| !self.gone.contains(n)).collect();
        self.again(list);
        self.fresh = true;
        true
    }

    /// Numbers of changed folders that somebody wrote down before Windows forgot them.
    fn noted(&mut self, j: &Journal) -> Option<HashSet<u64>> {
        let all = std::fs::read(self.file.with_extension("log")).ok()?;
        let all: Vec<u64> = all.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or_default())).collect();
        let [magic, journal, next, ref ids @ ..] = all[..] else { return None };
        if magic != MAGIC || journal != j.id || (next as i64) < self.next {
            return None;
        }
        self.next = next as i64;
        Some(ids.iter().copied().collect())
    }

    /// Reads these folders again, and all new ones in them.
    fn again(&mut self, mut list: Vec<u32>) {
        let (mut read, mut seen, mut fresh) = (HashSet::new(), HashSet::new(), vec![]);
        // Some can only be found once the folder above them has its new name.
        for _ in 0..3 {
            if list.is_empty() {
                break;
            }
            let mut by_depth: Vec<(usize, u32)> = list.iter().map(|n| (self.chain(*n).count(), *n)).collect();
            by_depth.sort_unstable();
            list.clear();
            for same in by_depth.chunk_by(|a, b| a.0 == b.0) {
                let parts: Vec<(u32, Option<Part>)> = same.par_iter().map_init(disk::room, |room, (_, n)| (*n, self::list(&self.wide(*n), room))).collect();
                for (n, part) in parts {
                    let Some(p) = part else {
                        list.push(n);
                        continue;
                    };
                    let Some((begin, end)) = self.late.put(&p) else { return };
                    let d = self.dir(n);
                    self.parts.push((begin, n));
                    self.changed.insert(n, Dir { begin, end, ..d });
                    read.insert(n);
                    for (at, id, path) in p.below {
                        let junk = if is_junk(written(&p.text[at as usize..]), d.up) { JUNK } else { 0 };
                        match self.number(id) {
                            Some(c) if c != n => {
                                let old = self.dir(c);
                                self.changed.insert(c, Dir { up: n | junk, name: begin + at, ..old });
                                self.gone.remove(&c);
                                seen.insert(c);
                            }
                            _ => fresh.push(Todo { up: n | junk, id, name: begin + at, path }),
                        }
                    }
                }
            }
        }
        if read.is_empty() {
            return;
        }
        let total = (self.dirs + self.late.dirs.len()) as u32;
        let gone: Vec<u32> = (1..total).into_par_iter().filter(|n| read.contains(&(self.dir(*n).up & !JUNK)) && !seen.contains(n)).collect();
        self.gone.extend(gone);
        let from = self.late.dirs.len();
        self.late.grow(fresh, 8, &AtomicBool::new(false));
        for (i, d) in self.late.dirs.iter().enumerate().skip(from) {
            let n = (self.dirs + i) as u32;
            self.parts.push((d.begin, n));
            self.ids.insert(d.id, n);
        }
    }

    /// Everything that is there now, in one piece again.
    fn joined(&self) -> Names {
        let total = (self.dirs + self.late.dirs.len()) as u32;
        let all: Vec<u32> = (0..total).into_par_iter().filter(|n| self.stands(*n, None)).collect();
        let (mut out, mut new) = (Names::default(), vec![NONE; total as usize]);
        for n in &all {
            let d = self.dir(*n);
            let begin = out.text.len() as u32;
            out.text.extend_from_slice(&self.at(d.begin)[..(d.end - d.begin) as usize]);
            new[*n as usize] = out.dirs.len() as u32;
            out.dirs.push(Dir { begin, end: out.text.len() as u32, ..d });
        }
        for n in &all {
            let d = self.dir(*n);
            let up = d.up & !JUNK;
            if up != NONE {
                let to = new[up as usize];
                let name = out.dirs[to as usize].begin + (d.name - self.dir(up).begin);
                let mine = &mut out.dirs[new[*n as usize] as usize];
                (mine.up, mine.name) = (to | d.up & JUNK, name);
            }
        }
        out
    }

    /// The best names that fit.
    fn find(&self, wanted: &Wanted, below: Option<u32>, hidden: bool, most: usize, stop: &AtomicBool) -> Vec<Hit> {
        let search = Search { v: self, wanted, below, hidden, most, letter: Letter::of(wanted), worst: AtomicU32::new(u32::MAX) };
        let pieces = |text: &[u8]| {
            const LONG: usize = 1 << 20;
            let mut cuts = vec![0];
            while let Some(from) = cuts.last().map(|c| c + LONG).filter(|c| *c < text.len()) {
                cuts.push(text[from..].iter().position(|b| is_end(*b)).map_or(text.len(), |i| from + i + 1));
            }
            cuts.push(text.len());
            cuts.windows(2).map(|w| w[0]..w[1]).collect::<Vec<_>>()
        };
        let old = self.old_text();
        let mut all: Vec<Hit> = pieces(old).into_par_iter().map(|r| if stop.load(Relaxed) { vec![] } else { search.look(&old[r.clone()], r.start as u32) }).flatten_iter().collect();
        all.par_extend(pieces(&self.late.text).into_par_iter().map(|r| search.look(&self.late.text[r.clone()], (self.text + r.start) as u32)).flatten_iter());
        best(&mut all, most);
        all
    }
}

fn best(all: &mut Vec<Hit>, most: usize) {
    if all.len() > most {
        all.select_nth_unstable(most);
        all.truncate(most);
    }
}

/// The rarest letter of what is wanted. Looking for it alone passes over nearly everything.
struct Letter {
    word: Vec<u8>,
    at: usize,
}

impl Letter {
    fn of(wanted: &Wanted) -> Option<Self> {
        // The usual letters in names of files, the most frequent one first.
        const OFTEN: &[u8] = b"etaionsrlcdmpu.gh_f-by01vk2w3x546879jzq";
        let seldom = |b: u8| if b >= 128 { 0 } else { OFTEN.iter().position(|o| *o == b).unwrap_or(OFTEN.len()) };
        let (_, _, word, at) = wanted.parts().into_iter().flat_map(|w| (0..w.len()).map(move |i| (seldom(w[i]), w.len(), w.clone(), i))).max()?;
        Some(Self { word, at })
    }
}

struct Search<'a> {
    v: &'a Volume,
    wanted: &'a Wanted,
    below: Option<u32>,
    hidden: bool,
    most: usize,
    letter: Option<Letter>,
    /// So many are at least this good already that nothing worse is needed.
    worst: AtomicU32,
}

impl Search<'_> {
    /// Looks through whole names, of which the first begins at `from`.
    fn look(&self, text: &[u8], from: u32) -> Vec<Hit> {
        let (mut out, mut small, mut dir) = (vec![], vec![], None);
        // The end of the last name that was looked at.
        let mut past = 0;
        let only_files = !self.wanted.filter.exts.is_empty();
        let mut see = |begin: usize, end: usize| {
            let kind = text[end];
            if kind > VEILED && !self.hidden || matches!(kind, FOLDER | 4) && only_files {
                return;
            }
            let name = &text[begin..end];
            let marked = memchr::memchr(BARE, name);
            let bare = match marked {
                Some(i) => &name[..i],
                None => {
                    small.clear();
                    small.extend(name.iter().map(u8::to_ascii_lowercase));
                    &small[..]
                }
            };
            let Some(rank) = self.rank(bare) else { return };
            let at = from + begin as u32;
            let own = (name.len() - marked.map_or(0, |i| i + 1)).min(0xFF) as u32;
            // One letter is in nearly every name, and to know the folder of each takes longest.
            if rank << 16 | own << 8 > self.worst.load(Relaxed) {
                return;
            }
            let Some((d, deep)) = self.dir_of(at, &mut dir) else { return };
            let junk = self.v.dir(d).up & JUNK != 0;
            // Of two that fit alike the shorter one is first, and then what is not so far down.
            out.push(Hit { key: (rank + if junk { 8 } else { 0 }) << 16 | own << 8 | deep, at, dir: d });
            if out.len() > self.most * 2 + 1024 {
                best(&mut out, self.most);
                self.worst.fetch_min(out.iter().map(|h| h.key).max().unwrap_or(u32::MAX), Relaxed);
            }
        };
        let end_of = |i: usize| text[i..].iter().position(|b| is_end(*b)).map(|n| i + n);
        match &self.letter {
            Some(Letter { word, at }) => {
                let b = word[*at];
                let mut check = |i: usize| {
                    if i < past + at || i - at + word.len() > text.len() || !text[i - at..][..word.len()].eq_ignore_ascii_case(word) {
                        return;
                    }
                    let begin = text[past..i].iter().rposition(|b| is_end(*b)).map_or(past, |n| past + n + 1);
                    let Some(end) = end_of(i) else { return };
                    past = end + 1;
                    see(begin, end);
                };
                if b.is_ascii_alphabetic() { memchr::memchr2_iter(b, b.to_ascii_uppercase(), text).for_each(&mut check) } else { memchr::memchr_iter(b, text).for_each(&mut check) }
            }
            None => {
                while let Some(end) = text.get(past).and_then(|_| end_of(past)) {
                    see(past, end);
                    past = end + 1;
                }
            }
        }
        best(&mut out, self.most);
        out
    }

    /// How well it fits, 0 being best: it is the whole name, the name begins with it, a word
    /// in it does, it is somewhere, or its words are.
    fn rank(&self, name: &[u8]) -> Option<u32> {
        if !self.wanted.fits_bare(name) {
            return None;
        }
        let text = &self.wanted.text;
        if self.wanted.pattern || text.is_empty() {
            return Some(1);
        }
        let Some(first) = folder::place(text, name, 0) else { return Some(4) };
        if first == 0 {
            return Some(if name.len() == text.len() || name[text.len()] == b'.' && !name[text.len() + 1..].contains(&b'.') { 0 } else { 1 });
        }
        let mut at = Some(first);
        while let Some(i) = at {
            if !name[i - 1].is_ascii_alphanumeric() && name[i - 1] < 128 {
                return Some(2);
            }
            at = folder::place(text, name, i + 1);
        }
        Some(3)
    }

    /// The folder a name is in, if it still is, and how far down that is. Remembers the last one, as most come in rows.
    fn dir_of(&self, at: u32, last: &mut Option<(u32, u32, Option<(u32, u32)>)>) -> Option<(u32, u32)> {
        if let Some((from, to, d)) = last
            && (*from..*to).contains(&at)
        {
            return *d;
        }
        let v = self.v;
        let (from, to, n) = if (at as usize) < v.text {
            let dirs = v.old_dirs();
            let i = dirs.partition_point(|d| d.begin <= at).checked_sub(1)?;
            // Empty folders begin where the next one does; the last of them has the names.
            (dirs[i].begin, dirs[i].end, i as u32)
        } else {
            let i = v.parts.partition_point(|p| p.0 <= at).checked_sub(1)?;
            (v.parts[i].0, v.parts.get(i + 1).map_or(u32::MAX, |p| p.0), v.parts[i].1)
        };
        let now = v.dir(n);
        let ok = (now.begin..now.end).contains(&at) && v.stands(n, self.below);
        let d = ok.then(|| (n, v.chain(n).take(0xFF).count() as u32));
        *last = Some((from, to, d));
        d
    }
}

// ---------------------------------------------------------------- all drives

/// All drives in this computer, as "C:\".
pub fn drives() -> Vec<String> {
    let all = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| all >> i & 1 == 1)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|root| {
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) == 3 }
        })
        .collect()
}

/// The one of this program, while somebody searches.
pub static OPEN: Mutex<Option<Finder>> = Mutex::new(None);

/// Gives back what the search needed.
pub fn forget() {
    super::thread("forget", || *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = None);
}

pub struct Finder {
    volumes: Vec<Volume>,
    read: Option<Instant>,
}

impl Finder {
    /// None if no names were ever collected.
    pub fn open() -> Option<Self> {
        Self::of(&drives())
    }

    fn of(roots: &[String]) -> Option<Self> {
        let volumes: Vec<_> = roots.iter().filter_map(|r| Volume::open(r)).collect();
        (!volumes.is_empty()).then_some(Self { volumes, read: None })
    }

    /// Drives nobody has read yet.
    pub fn missing() -> Vec<String> {
        drives().into_iter().filter(|r| kept(r).is_empty()).collect()
    }

    /// Whether it knows as many drives as there are names for.
    pub fn whole(&self) -> bool {
        drives().iter().all(|r| kept(r).is_empty() || self.volumes.iter().any(|v| v.root == *r))
    }

    /// Reads what changed, unless that was only just done. True if it looked.
    pub fn refresh(&mut self) -> bool {
        if self.read.is_some_and(|r| r.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        self.volumes.iter_mut().for_each(|v| _ = v.refresh());
        self.read = Some(Instant::now());
        true
    }

    /// Whether everything on this drive is known as it is now.
    pub fn knows(&self, path: &Path) -> bool {
        self.volumes.iter().any(|v| v.fresh && v.seek(path).is_some())
    }

    /// The best finds on all drives, or below one folder, whose path is then left out. Sizes
    /// and times are not known yet.
    pub fn find(&self, typed: &str, below: Option<&Path>, hidden: bool, most: usize, stop: &AtomicBool) -> Folder {
        let wanted = Wanted::new(typed);
        let mut out = Folder::new(below.unwrap_or(Path::new("")).into());
        if wanted.text.is_empty() && wanted.filter.exts.is_empty() {
            return out;
        }
        let each = wanted.each();
        let mut all: Vec<(Hit, usize)> = vec![];
        for (i, v) in self.volumes.iter().enumerate() {
            let root = match below {
                Some(p) => match v.seek(p) {
                    Some(n) => Some(n),
                    None => continue,
                },
                None => None,
            };
            each.iter().for_each(|w| all.extend(v.find(w, root, hidden, most, stop).into_iter().map(|h| (h, i))));
        }
        all.par_sort_unstable();
        all.truncate(most);
        let cut = below.map_or(0, |p| p.to_string_lossy().trim_end_matches('\\').len() + 1);
        let mut paths: HashMap<(usize, u32), OsString> = HashMap::new();
        for (h, i) in all {
            let v = &self.volumes[i];
            let path = paths.entry((i, h.dir)).or_insert_with(|| v.path(h.dir));
            let text = v.at(h.at);
            let (name, kind) = (written(text), text.iter().find(|b| is_end(**b)).copied().unwrap_or(FILE));
            let flags = if kind == FOLDER || kind == FOLDER + VEILED { DIR } else { 0 } | if kind > VEILED { HIDDEN } else { 0 };
            // SAFETY: both were cut at a stroke or where a name begins and ends.
            let (path, name) = unsafe { (OsStr::from_encoded_bytes_unchecked(path.as_encoded_bytes().get(cut..).unwrap_or_default()), OsStr::from_encoded_bytes_unchecked(name)) };
            out.push(path, name, flags, 0, 0);
        }
        out
    }
}

// ---------------------------------------------------------------- keeping the names

/// What a drive needs.
#[derive(Debug, PartialEq)]
enum Need {
    Nothing,
    /// The names are good, but there were many changes.
    Join,
    Read,
}

/// Changed folders are read again for each first question, so there should not be too many.
const CHANGES: usize = 20_000;

fn need(root: &str) -> Need {
    let Some(v) = Volume::open(root) else { return Need::Read };
    let Some(j) = Journal::open(root) else {
        // Nobody tells what changes on this drive.
        return if disk::now() - v.made > 12 * 3600 * 10_000_000 { Need::Read } else { Need::Nothing };
    };
    note(v, &j)
}

/// Writes down what Windows would soon forget.
fn note(mut v: Volume, j: &Journal) -> Need {
    if j.id != v.journal {
        return Need::Read;
    }
    let mut ids = v.noted(j).unwrap_or_default();
    if j.first > v.next {
        return Need::Read;
    }
    if j.next - v.next < (j.next - j.first) / 4 {
        return Need::Nothing;
    }
    let Some(next) = j.since(v.next, &mut ids) else { return Need::Read };
    ids.retain(|id| v.number(*id).is_some());
    if ids.len() > CHANGES {
        return Need::Join;
    }
    let all: Vec<u64> = [MAGIC, j.id, next as u64].into_iter().chain(ids).collect();
    _ = write(&v.file.with_extension("log"), &[raw(&all)], false);
    Need::Nothing
}

const HURRY: PCWSTR = w!("Local\\GroundswellNamesHurry");

/// Collects the names of all drives that need it. Runs as a program of its own, which gives
/// everything back when it is done.
pub fn collect(hurry: bool) {
    unsafe {
        // If another one is at work already, it hears that somebody waits now.
        let bell = CreateEventW(None, true, false, HURRY);
        if let Ok(b) = bell
            && hurry
        {
            _ = SetEvent(b);
        }
        let Ok(one) = CreateMutexW(None, false, w!("Local\\GroundswellNames")) else { return };
        if !matches!(WaitForSingleObject(one, 0), WAIT_OBJECT_0 | WAIT_ABANDONED) {
            return;
        }
        let bell = bell.map_or(0, |b| b.0 as isize);
        let waited = || bell != 0 && WaitForSingleObject(HANDLE(bell as *mut c_void), 0) == WAIT_OBJECT_0;
        // Everyone else goes first, at the disk, too.
        if !waited() {
            _ = SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN);
        }
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Relaxed) {
                    if waited() {
                        _ = SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_END);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
            for root in drives() {
                match need(&root) {
                    Need::Nothing => {}
                    Need::Join => {
                        if let Some(mut v) = Volume::open(&root)
                            && v.refresh()
                        {
                            _ = save(&root, &v.joined(), v.journal, v.next);
                        }
                    }
                    Need::Read => _ = read(&root, if waited() { 8 } else { 3 }),
                }
            }
            done.store(true, Relaxed);
        });
    }
}

/// Reads the names of a whole drive.
fn read(root: &str, workers: usize) -> Option<()> {
    let wide: Vec<u16> = home().ancestors().find(|p| p.exists())?.to_string_lossy().encode_utf16().chain([0]).collect();
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }.ok()?;
    // A full disk has other worries.
    if free < 1 << 30 {
        return None;
    }
    // Whatever changes from here on is read again later.
    let j = Journal::open(root);
    let mut names = Names::default();
    let path = disk::verbatim(Path::new(root));
    let room = &mut disk::room();
    list(&path, room)?;
    names.grow(vec![Todo { up: NONE, id: number_of(&path)?, name: 0, path }], workers, &AtomicBool::new(false));
    save(root, &names, j.as_ref().map_or(0, |j| j.id), j.map_or(0, |j| j.next))
}

fn number_of(path: &[u16]) -> Option<u64> {
    let held = disk::open(path, FILE_READ_ATTRIBUTES.0, SHARED).ok()?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(held.0, &mut i) }.ok()?;
    Some((i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64)
}

/// Starts a program that collects the names. `hurry` if somebody waits for them.
pub fn start(hurry: bool) {
    if super::desk::looking_only() || cfg!(test) {
        return;
    }
    use std::os::windows::process::CommandExt;
    if let Ok(me) = std::env::current_exe() {
        _ = std::process::Command::new(me).args(["--names"]).args(hurry.then_some("now")).creation_flags(CREATE_NO_WINDOW.0).spawn();
    }
}

/// Sees to it now and then that the names stay good.
pub fn tend() {
    super::thread("names", || {
        std::thread::sleep(Duration::from_secs(90));
        let mut wait = 0;
        loop {
            if wait == 0 && !super::desk::playing() && drives().iter().any(|r| need(r) != Need::Nothing) {
                start(false);
                // If it cannot be done, trying all the time makes nothing better.
                wait = 6;
            }
            wait = if wait > 0 { wait - 1 } else { 0 };
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn found(f: &Finder, typed: &str, below: Option<&Path>) -> Vec<String> {
        let f = f.find(typed, below, true, 1000, &AtomicBool::new(false));
        (0..f.items.len()).map(|i| f.path(i).to_string_lossy().into_owned()).collect()
    }

    struct Place(PathBuf, String);

    impl Place {
        fn new(name: &str) -> Self {
            let at = std::env::temp_dir().join(format!("groundswell-find-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&at);
            fs::create_dir_all(&at).unwrap();
            // As Windows itself writes it, without short names.
            let at = PathBuf::from(fs::canonicalize(&at).unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
            let root = at.to_string_lossy().into_owned();
            Self(at, root)
        }

        fn has(&self, all: &[&str]) {
            for p in all {
                let p = self.0.join(p);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, "x").unwrap();
            }
        }

        fn short(&self, all: Vec<String>) -> Vec<String> {
            let mut all: Vec<_> = all.iter().map(|p| p.strip_prefix(&self.1).unwrap().trim_start_matches('\\').to_string()).collect();
            all.sort();
            all
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
            for p in kept(&self.1) {
                _ = fs::remove_file(p.with_extension("log"));
                _ = fs::remove_file(p);
            }
        }
    }

    #[test]
    fn names_are_found_in_all_ways() {
        let p = Place::new("ways");
        p.has(&["Łódź plan.txt", "a/Report.pdf", "a/old report.pdf", "a/b/reporter.txt", "a/node_modules/report.pdf", "a/xreport", "2024/taxes final.xlsx", "empty/漢字.txt"]);
        fs::create_dir_all(p.0.join("nothing")).unwrap();
        read(&p.1, 3).unwrap();
        let f = Finder::of(std::slice::from_ref(&p.1)).unwrap();
        let first = found(&f, "report", None);
        let names: Vec<_> = first.iter().map(|x| x.strip_prefix(&p.1).unwrap().trim_start_matches('\\')).collect();
        // The best one first, and last what programs keep for themselves.
        assert_eq!(names, [r"a\Report.pdf", r"a\b\reporter.txt", r"a\old report.pdf", r"a\xreport", r"a\node_modules\report.pdf"]);
        assert_eq!(p.short(found(&f, "LODZ", None)), ["Łódź plan.txt"]);
        assert_eq!(p.short(found(&f, "łódź", None)), ["Łódź plan.txt"]);
        assert_eq!(p.short(found(&f, "漢", None)), [r"empty\漢字.txt"]);
        assert_eq!(p.short(found(&f, "final taxes", None)), [r"2024\taxes final.xlsx"]);
        assert_eq!(p.short(found(&f, "*.xlsx", None)), [r"2024\taxes final.xlsx"]);
        assert_eq!(p.short(found(&f, "node_m", None)), [r"a\node_modules"]);
        assert_eq!(p.short(found(&f, "ext:xlsx,TXT", None)), [r"2024\taxes final.xlsx", r"a\b\reporter.txt", r"empty\漢字.txt", "Łódź plan.txt"]);
        assert_eq!(p.short(found(&f, "report ext:.txt size:", None)), [r"a\b\reporter.txt"]);
        assert_eq!(p.short(found(&f, "noth", None)), ["nothing"]);
        assert_eq!(p.short(found(&f, "*", Some(&p.0.join("A").join("b")))), [r"A\b\reporter.txt"]);
        assert_eq!(found(&f, "", None).len(), 0);
        assert_eq!(found(&f, "none like it", None).len(), 0);
        // A folder that only begins alike is another one.
        assert!(!f.knows(&p.0.join("nothin")));
    }

    #[test]
    fn changes_are_heard_of() {
        let p = Place::new("changes");
        p.has(&["one/kept.txt", "one/goes.txt", "one/deep/er/inside.txt", "two/other.txt", "three/lost/away.txt"]);
        read(&p.1, 3).unwrap();
        let mut f = Finder::of(std::slice::from_ref(&p.1)).unwrap();
        if Journal::open(&p.1).is_none() {
            return;
        }
        fs::remove_file(p.0.join("one/goes.txt")).unwrap();
        p.has(&["one/new.txt", "fresh/below/born.txt"]);
        fs::rename(p.0.join("one/deep"), p.0.join("two/moved")).unwrap();
        fs::rename(p.0.join("one"), p.0.join("uno")).unwrap();
        fs::remove_dir_all(p.0.join("three")).unwrap();
        assert!(f.refresh() && f.volumes[0].fresh);
        let all = [r"fresh", r"fresh\below", r"fresh\below\born.txt", r"two", r"two\moved", r"two\moved\er", r"two\moved\er\inside.txt", r"two\other.txt", r"uno", r"uno\kept.txt", r"uno\new.txt"];
        assert_eq!(p.short(found(&f, "*", None)), all);
        assert_eq!(p.short(found(&f, "*", Some(&p.0.join("two")))), all[3 + 1..8]);
        assert!(f.knows(&p.0.join("fresh/below".replace('/', "\\"))) && !f.knows(&p.0.join("one")));
        // Again, on top of what was just read.
        fs::rename(p.0.join("fresh"), p.0.join("uno/fresh")).unwrap();
        fs::remove_dir_all(p.0.join("two/moved/er")).unwrap();
        assert!(f.volumes[0].refresh());
        let all = [r"two", r"two\moved", r"two\other.txt", r"uno", r"uno\fresh", r"uno\fresh\below", r"uno\fresh\below\born.txt", r"uno\kept.txt", r"uno\new.txt"];
        assert_eq!(p.short(found(&f, "*", None)), all);
        // The same in one piece, and once more from the disk.
        let v = &f.volumes[0];
        save(&p.1, &v.joined(), v.journal, v.next).unwrap();
        let mut f = Finder::of(std::slice::from_ref(&p.1)).unwrap();
        assert!(f.volumes[0].changed.is_empty());
        assert_eq!(p.short(found(&f, "*", None)), all);
        p.has(&["two/last.txt"]);
        assert!(f.refresh());
        assert_eq!(p.short(found(&f, "last", None)), [r"two\last.txt"]);
    }

    #[test]
    fn changes_are_written_down_in_time() {
        let p = Place::new("noted");
        p.has(&["a/1.txt"]);
        read(&p.1, 2).unwrap();
        let (v, Some(j)) = (Volume::open(&p.1).unwrap(), Journal::open(&p.1)) else { return };
        p.has(&["a/2.txt"]);
        let mut late = Journal::open(&p.1).unwrap();
        // As if nearly all of the journal were newer.
        (late.first, late.next) = (v.next.min(j.next), late.next);
        assert_eq!(note(v, &late), Need::Nothing);
        assert!(kept(&p.1)[0].with_extension("log").exists());
        let mut f = Finder::of(std::slice::from_ref(&p.1)).unwrap();
        assert!(f.refresh());
        assert_eq!(p.short(found(&f, "*.txt", None)), [r"a\1.txt", r"a\2.txt"]);
        // Broken files are no names.
        fs::write(&kept(&p.1)[0], b"gswnam01 and nothing more, but long enough to be looked at closely").unwrap_or(());
    }

    /// GROUNDSWELL_ROOTS says which drives; what was collected stays until the next time.
    #[test]
    #[ignore = "reads the names of whole drives"]
    fn how_fast_names_are_found() {
        let roots: Vec<String> = std::env::var("GROUNDSWELL_ROOTS").map_or_else(|_| drives(), |r| r.split(',').map(str::to_string).collect());
        for r in &roots {
            let t = Instant::now();
            if kept(r).is_empty() {
                println!("{r} {:?} in {:?}", read(r, 6), t.elapsed());
            }
        }
        let t = Instant::now();
        let mut f = Finder::of(&roots).unwrap();
        println!("opened in {:?}", t.elapsed());
        for v in &f.volumes {
            println!("{} {} folders, {} of names", v.root, v.dirs, disk::bytes(v.text as u64));
        }
        let ask = |f: &Finder| {
            for q in ["groundswell", "readme.md", "*.pdf", "img", "e", "faktura 2024", "zzqx", "łódź"] {
                for most in [5, 100_000] {
                    let t = Instant::now();
                    let found = f.find(q, None, false, most, &AtomicBool::new(false));
                    println!("  {q:14} {:6} found of at most {most:6} in {:?}", found.items.len(), t.elapsed());
                }
            }
        };
        ask(&f);
        let t = Instant::now();
        f.refresh();
        println!("changes read in {:?}: {:?}", t.elapsed(), f.volumes.iter().map(|v| (v.root.clone(), v.fresh, v.changed.len(), v.late.dirs.len(), v.gone.len())).collect::<Vec<_>>());
        let mut whose: HashMap<String, usize> = HashMap::new();
        for v in &f.volumes {
            for n in v.changed.keys() {
                *whose.entry(v.path(*n).to_string_lossy().split('\\').take(7).collect::<Vec<_>>().join("\\")).or_default() += 1;
            }
        }
        let mut whose: Vec<_> = whose.into_iter().collect();
        whose.sort_by_key(|w| std::cmp::Reverse(w.1));
        println!("most changes in {:#?}", &whose[..whose.len().min(6)]);
        ask(&f);
        let t = Instant::now();
        println!("home known: {} in {:?}", f.knows(Path::new(&std::env::var("USERPROFILE").unwrap())), t.elapsed());
    }
}
