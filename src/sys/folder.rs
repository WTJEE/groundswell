//! What is in a folder, read as fast as Windows gives it and kept in as little memory as
//! it needs: all names in one piece, and 32 bytes for each file.

use super::filter::Filter;
use super::{thread, wide};
use rayon::prelude::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;

pub const DIR: u8 = 1;
pub const HIDDEN: u8 = 2;
/// Points to somewhere else, so nobody should look for files below it.
pub const LINK: u8 = 4;
/// Its contents are not on this computer yet; reading them would download them.
pub const CLOUD: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    at: u32,
    len: u16,
    /// Where the last part of the name begins. Only finds have folders before it.
    leaf: u16,
    /// Which of the endings of the folder it has.
    pub ext: u16,
    pub flags: u8,
    pub size: u64,
    /// When it was changed, as Windows counts: 100 ns since 1601.
    pub time: u64,
}

impl Item {
    pub fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// A line in a file, for finds inside of files.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub number: u32,
    pub text: Arc<str>,
}

/// A folder and everything in it, or finds from many folders below it.
#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub path: PathBuf,
    /// In the encoding Rust uses for names of Windows, which holds every name there can be.
    names: Vec<u8>,
    pub items: Vec<Item>,
    /// All endings in here, in small letters. The first one is none.
    pub exts: Vec<Box<str>>,
    /// For finds inside of files: the line each item stands for. A file may come several times.
    pub lines: Vec<Line>,
    known: HashMap<Box<str>, u16>,
}

/// Only what can be seen counts.
impl PartialEq for Folder {
    fn eq(&self, o: &Self) -> bool {
        self.path == o.path && self.items == o.items && self.names == o.names && self.lines == o.lines
    }
}

impl Folder {
    pub fn new(path: PathBuf) -> Self {
        Self { path, exts: vec!["".into()], ..Default::default() }
    }

    fn ending(&mut self, name: &[u8]) -> u16 {
        let Some(dot) = name.iter().rposition(|b| *b == b'.').filter(|i| *i > 0 && name.len() - i <= 16) else { return 0 };
        let Ok(ext) = std::str::from_utf8(&name[dot + 1..]) else { return 0 };
        // Most files have the ending of the one before them.
        if let Some(last) = self.items.last().map(|l| l.ext).filter(|l| self.exts[*l as usize].eq_ignore_ascii_case(ext)) {
            return last;
        }
        let ext = ext.to_lowercase().into_boxed_str();
        if let Some(i) = self.known.get(&ext) {
            return *i;
        }
        let Ok(i) = u16::try_from(self.exts.len()) else { return 0 };
        self.known.insert(ext.clone(), i);
        self.exts.push(ext);
        i
    }

    /// `below` is the way from the path of this folder to the one the item is in.
    pub fn push(&mut self, below: &OsStr, name: &OsStr, flags: u8, size: u64, time: u64) {
        let (below, name) = (below.as_encoded_bytes(), name.as_encoded_bytes());
        let leaf = if below.is_empty() { 0 } else { below.len() + 1 };
        let (Ok(at), Ok(leaf), Ok(len)) = (u32::try_from(self.names.len()), u16::try_from(leaf), u16::try_from(leaf + name.len())) else { return };
        if leaf > 0 {
            self.names.extend_from_slice(below);
            self.names.push(b'\\');
        }
        self.names.extend_from_slice(name);
        let ext = if flags & DIR != 0 { 0 } else { self.ending(name) };
        self.items.push(Item { at, len, leaf, ext, flags, size, time });
    }

    fn bytes(&self, i: usize) -> &[u8] {
        let it = &self.items[i];
        &self.names[it.at as usize..][..it.len as usize]
    }

    fn leaf(&self, i: usize) -> &[u8] {
        &self.bytes(i)[self.items[i].leaf as usize..]
    }

    /// The name with the folders before it, for telling items apart.
    pub fn key(&self, i: usize) -> &[u8] {
        self.bytes(i)
    }

    /// The same, and which line of it.
    pub fn whose(&self, i: usize) -> (&[u8], u32) {
        (self.bytes(i), self.lines.get(i).map_or(0, |l| l.number))
    }

    pub fn name(&self, i: usize) -> Cow<'_, str> {
        String::from_utf8_lossy(self.leaf(i))
    }

    pub fn os_name(&self, i: usize) -> &OsStr {
        // SAFETY: the bytes came from an OsStr and were only cut where one began or ended.
        unsafe { OsStr::from_encoded_bytes_unchecked(self.leaf(i)) }
    }

    fn os_below(&self, i: usize) -> &OsStr {
        // SAFETY: as in `os_name`.
        unsafe { OsStr::from_encoded_bytes_unchecked(&self.bytes(i)[..(self.items[i].leaf as usize).saturating_sub(1)]) }
    }

    /// The folder a find is in, seen from the one that was searched.
    pub fn below(&self, i: usize) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.bytes(i)[..(self.items[i].leaf as usize).saturating_sub(1)])
    }

    pub fn path(&self, i: usize) -> PathBuf {
        // SAFETY: as in `os_name`.
        self.path.join(unsafe { OsStr::from_encoded_bytes_unchecked(self.bytes(i)) })
    }

    pub fn ext(&self, i: usize) -> &str {
        &self.exts[self.items[i].ext as usize]
    }

    pub fn find(&self, name: &OsStr) -> Option<usize> {
        let name = name.as_encoded_bytes();
        (0..self.items.len()).find(|i| self.leaf(*i) == name)
    }

    /// Whether the name begins with these letters, whatever their size and marks.
    pub fn begins(&self, i: usize, typed: &Wanted, small: &mut Vec<u8>) -> bool {
        bare(self.leaf(i), small);
        small.starts_with(&typed.text)
    }

    pub fn copy(&mut self, from: &Folder, i: usize, below: &OsStr) {
        let (it, n) = (from.items[i], self.items.len());
        self.push(below, from.os_name(i), it.flags, it.size, it.time);
        if let Some(l) = from.lines.get(i).filter(|_| self.items.len() > n) {
            self.lines.push(l.clone());
        }
    }

    /// Finds of the same kind that others made, behind these.
    pub fn join(&mut self, other: &Folder) {
        (0..other.items.len()).for_each(|i| self.copy(other, i, other.os_below(i)));
    }

    /// The same finds in another order.
    pub fn ordered(&self, order: impl IntoIterator<Item = usize>) -> Self {
        let mut out = Self::new(self.path.clone());
        order.into_iter().for_each(|i| out.copy(self, i, self.os_below(i)));
        out
    }
}

/// Whether Windows takes this path for another one: it leaves out dots and spaces at the end
/// of a name, although some programs make such names.
pub fn odd(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::Normal(n) if matches!(n.as_encoded_bytes().last(), Some(b'.' | b' '))))
}

/// The path in the form Windows takes literally, if that makes a difference.
pub fn real(p: &Path) -> PathBuf {
    if odd(p) { literal(p).into() } else { p.into() }
}

/// For comparing paths, in which the size of letters means nothing.
pub fn fold(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Why there is nothing to see.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Missing,
    Denied,
    /// The drive or the other computer is not there.
    Away,
    /// It is a file.
    File,
    Other(String),
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Self {
        match e.raw_os_error() {
            Some(2 | 3 | 123 | 161) => Self::Missing,
            Some(5 | 1326) => Self::Denied,
            Some(15 | 21 | 53 | 55 | 64 | 67 | 1005 | 1167 | 1231 | 1617) => Self::Away,
            Some(267) => Self::File,
            _ => Self::Other(e.to_string()),
        }
    }
}

/// Reads a folder. `so_far` sees it after each part and may end the reading.
pub fn read(path: &Path, so_far: impl FnMut(&Folder) -> bool) -> Result<Folder, Trouble> {
    // Searches read thousands of folders, one after the other.
    thread_local!(static KEPT: RefCell<Vec<u64>> = const { RefCell::new(vec![]) });
    let mut room = KEPT.take();
    room.resize(ROOM / 8, 0);
    let out = read_with(&mut room, path, so_far);
    KEPT.set(room);
    out
}

const ROOM: usize = 256 << 10;

fn read_with(room: &mut [u64], path: &Path, mut so_far: impl FnMut(&Folder) -> bool) -> Result<Folder, Trouble> {
    let mut all = Folder::new(path.into());
    // Lets everyone else go on using the folder.
    let dir = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0 | SYNCHRONIZE.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(real(path))?;
    // The first part is small, so that there is something to see at once.
    let mut take = 64 << 10;
    loop {
        let got = unsafe { GetFileInformationByHandleEx(HANDLE(dir.as_raw_handle()), FileFullDirectoryInfo, room.as_mut_ptr() as *mut c_void, take as u32) };
        if let Err(e) = got {
            let e = io::Error::from_raw_os_error(e.code().0 & 0xFFFF);
            return match e.raw_os_error() {
                // No more files, or nothing at all, not even the dots.
                Some(18 | 2) => Ok(all),
                // Some file systems only know the old way.
                Some(1 | 50 | 87) if all.items.is_empty() => slowly(path),
                Some(87) => Err(Trouble::File),
                _ => Err(e.into()),
            };
        }
        let mut at = 0;
        loop {
            // SAFETY: Windows filled the room with a chain of these, each at a multiple of 8.
            let (info, name) = unsafe {
                let info = (room.as_ptr() as *const u8).add(at) as *const FILE_FULL_DIR_INFO;
                let name = std::slice::from_raw_parts(&raw const (*info).FileName as *const u16, (*info).FileNameLength as usize / 2);
                (&*info, name)
            };
            if !matches!(name, [46] | [46, 46]) {
                let mut plain = [0u8; 260];
                let long;
                // Nearly all names are plain letters, which need no translation.
                let name = if name.len() <= plain.len() && name.iter().all(|c| *c < 128) {
                    plain.iter_mut().zip(name).for_each(|(p, c)| *p = *c as u8);
                    std::str::from_utf8(&plain[..name.len()]).map(OsStr::new).unwrap_or_default()
                } else {
                    long = OsString::from_wide(name);
                    &long
                };
                all.push(OsStr::new(""), name, flags(info.FileAttributes, info.EaSize), info.EndOfFile as u64, info.LastWriteTime as u64);
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            at += info.NextEntryOffset as usize;
        }
        take = ROOM;
        if !so_far(&all) {
            return Ok(all);
        }
    }
}

fn flags(attributes: u32, tag: u32) -> u8 {
    let has = |a: FILE_FLAGS_AND_ATTRIBUTES| attributes & a.0 != 0;
    // Symbolic links and places where another folder was hung in.
    let link = has(FILE_ATTRIBUTE_REPARSE_POINT) && matches!(tag, 0xA000_000C | 0xA000_0003);
    let cloud = has(FILE_ATTRIBUTE_OFFLINE) || has(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) || has(FILE_ATTRIBUTE_RECALL_ON_OPEN);
    let mut f = 0;
    for (on, flag) in [(has(FILE_ATTRIBUTE_DIRECTORY), DIR), (has(FILE_ATTRIBUTE_HIDDEN), HIDDEN), (link, LINK), (cloud, CLOUD)] {
        f |= if on { flag } else { 0 };
    }
    f
}

fn slowly(path: &Path) -> Result<Folder, Trouble> {
    let mut all = Folder::new(path.into());
    for f in std::fs::read_dir(real(path))?.flatten() {
        let Ok(m) = f.metadata() else { continue };
        let tag = if m.file_type().is_symlink() { 0xA000_000C } else { 0 };
        all.push(OsStr::new(""), &f.file_name(), flags(m.file_attributes(), tag), m.file_size(), m.last_write_time());
    }
    Ok(all)
}

/// Latin letters without their marks, from À on, so that "Łódź" stands beside "Lodz".
const BARE: &[u8; 192] = b"aaaaaaaceeeeiiiidnoooooxouuuuytsaaaaaaaceeeeiiiidnoooooxouuuuytyaaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiiiiijjkkkllllllllllnnnnnnnnnoooooooorrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// A name in small bare letters, for searching.
pub fn bare(name: &[u8], out: &mut Vec<u8>) {
    out.clear();
    if name.is_ascii() {
        return out.extend(name.iter().map(u8::to_ascii_lowercase));
    }
    for c in String::from_utf8_lossy(name).chars().flat_map(char::to_lowercase) {
        match c as usize {
            i @ 0xC0..0x180 => out.push(BARE[i - 0xC0]),
            _ => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
}

/// Writes a name so that comparing bytes gives the order people expect: signs, then numbers
/// by their value, then letters, whether large, small or marked.
fn natural(name: &[u8], small: &mut Vec<u8>, out: &mut Vec<u8>) {
    bare(name, small);
    let mut i = 0;
    while i < small.len() {
        let c = small[i];
        if c.is_ascii_digit() {
            let zeros = small[i..].iter().take_while(|c| **c == b'0').count();
            let digits = small[i + zeros..].iter().take_while(|c| c.is_ascii_digit()).count();
            // More digits make a larger number, whatever they are.
            out.extend([b'0', digits.min(255) as u8]);
            out.extend_from_slice(&small[i + zeros..i + zeros + digits]);
            i += zeros + digits;
            continue;
        }
        if c > b'9' && c < 128 && !c.is_ascii_lowercase() {
            out.push(b'/');
        }
        out.push(c);
        i += 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum By {
    /// Finds as they came, the best one first.
    Best,
    Name,
    Date,
    Kind,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sort {
    pub by: By,
    /// The last one first.
    pub down: bool,
}

/// The order in which to show what is in a folder. Folders come first.
pub fn order(f: &Folder, sort: Sort) -> Vec<u32> {
    if sort.by == By::Best {
        return (0..f.items.len() as u32).collect();
    }
    // The names, ready for comparing, for each part of the folder in one piece.
    const PART: usize = 4096;
    let keys: Vec<(Vec<u8>, Vec<u32>)> = f
        .items
        .par_chunks(PART)
        .enumerate()
        .map(|(p, part)| {
            let (mut small, mut all, mut ends) = (vec![], Vec::with_capacity(part.len() * 24), Vec::with_capacity(part.len()));
            for i in 0..part.len() {
                natural(f.leaf(p * PART + i), &mut small, &mut all);
                ends.push(all.len() as u32);
            }
            (all, ends)
        })
        .collect();
    let key = |i: u32| {
        let ((all, ends), n) = (&keys[i as usize / PART], i as usize % PART);
        &all[if n == 0 { 0 } else { ends[n - 1] as usize }..ends[n] as usize]
    };
    let kinds: Vec<u32> = if sort.by == By::Kind {
        let names: Vec<_> = f.exts.iter().map(|e| crate::app::files::kinds::name(e)).collect();
        let mut sorted: Vec<_> = names.iter().collect();
        sorted.sort_unstable();
        names.iter().map(|n| sorted.partition_point(|s| *s < n) as u32).collect()
    } else {
        vec![]
    };
    // What decides most often travels along with the number: folder or not, and the start of
    // the name, the date and so on.
    let mut all: Vec<(bool, u64, u32)> = (0..f.items.len() as u32)
        .into_par_iter()
        .map(|i| {
            let it = &f.items[i as usize];
            let first = match sort.by {
                By::Best => 0,
                By::Name => {
                    let (k, mut first) = (key(i), [0; 8]);
                    let n = k.len().min(8);
                    first[..n].copy_from_slice(&k[..n]);
                    u64::from_be_bytes(first)
                }
                By::Date => it.time,
                By::Kind => kinds[it.ext as usize] as u64,
                By::Size if it.is(DIR) => super::weigh::known(&f.path(i as usize)).map_or(0, |w| w.size),
                By::Size => it.size,
            };
            (!it.is(DIR), first, i)
        })
        .collect();
    let turn = |o: Ordering| if sort.down { o.reverse() } else { o };
    all.par_sort_unstable_by(|a, b| {
        let names = || key(a.2).cmp(key(b.2)).then_with(|| f.bytes(a.2 as usize).cmp(f.bytes(b.2 as usize)));
        a.0.cmp(&b.0).then_with(|| turn(a.1.cmp(&b.1))).then_with(|| if sort.by == By::Name { turn(names()) } else { names() }).then(a.2.cmp(&b.2))
    });
    all.into_iter().map(|a| a.2).collect()
}

/// What someone looks for: words that are all in a name, or a pattern with * and ?.
pub struct Wanted {
    pub text: Vec<u8>,
    pub words: Vec<Vec<u8>>,
    pub pattern: bool,
    pub filter: Filter,
    /// The endings of the filter as they stand in names.
    ends: Vec<Vec<u8>>,
}

impl Wanted {
    pub fn new(typed: &str) -> Self {
        let (words, filter) = Filter::split(typed, false);
        let ends = filter.exts.iter().map(|e| {
            let mut small = vec![];
            bare(format!(".{e}").as_bytes(), &mut small);
            small
        });
        Self { ends: ends.collect(), filter, ..Self::words(&words) }
    }

    /// Without filters.
    pub fn words(typed: &str) -> Self {
        let mut text = vec![];
        bare(typed.trim().as_bytes(), &mut text);
        let words = text.split(|b| *b == b' ').filter(|w| !w.is_empty()).map(<[u8]>::to_vec).collect();
        Self { pattern: text.contains(&b'*') || text.contains(&b'?'), words, text, filter: Filter::default(), ends: vec![] }
    }

    /// Whether everything fits.
    pub fn none(&self) -> bool {
        self.text.is_empty() && self.filter.none()
    }

    /// The same for each of the endings alone, which are looked for like words.
    pub fn each(&self) -> Vec<Self> {
        let one = |ends: Vec<Vec<u8>>| Self { text: self.text.clone(), words: self.words.clone(), pattern: self.pattern, filter: self.filter.clone(), ends };
        if self.ends.is_empty() { vec![one(vec![])] } else { self.ends.iter().map(|e| one(vec![e.clone()])).collect() }
    }

    /// The parts of which every name that fits has all.
    pub fn parts(&self) -> Vec<Vec<u8>> {
        let mut all: Vec<Vec<u8>> = if self.pattern { self.text.split(|b| matches!(b, b'*' | b'?')).filter(|w| !w.is_empty()).map(<[u8]>::to_vec).collect() } else { self.words.clone() };
        if let [one] = &self.ends[..] {
            all.push(one.clone());
        }
        all
    }

    pub fn fits(&self, name: &[u8], small: &mut Vec<u8>) -> bool {
        bare(name, small);
        self.fits_bare(small)
    }

    /// The same for a name in small bare letters.
    pub fn fits_bare(&self, name: &[u8]) -> bool {
        (self.ends.is_empty() || self.ends.iter().any(|e| name.len() > e.len() && name.ends_with(e))) && if self.pattern { glob(&self.text, name) } else { self.words.iter().all(|w| place(w, name, 0).is_some()) }
    }

    /// The same with size and date.
    pub fn takes(&self, f: &Folder, i: usize, small: &mut Vec<u8>) -> bool {
        let it = &f.items[i];
        self.filter.fits(it.is(DIR), it.size, it.time) && self.fits(f.leaf(i), small)
    }
}

/// Where a word is in a name, from some letter on.
pub fn place(word: &[u8], name: &[u8], from: usize) -> Option<usize> {
    let (first, last) = (*word.first()?, name.len().checked_sub(word.len())?);
    (from..=last).find(|i| name[*i] == first && name[*i..].starts_with(word))
}

fn glob(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n, mut back) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                back = Some((p, n));
                p += 1;
            }
            Some(c) if *c == name[n] || *c == b'?' => {
                p += 1;
                n += 1;
            }
            _ => {
                // The last star takes one more.
                let Some((star, from)) = back else { return false };
                back = Some((star, from + 1));
                (p, n) = (star + 1, from + 1);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

/// The part of `order` that is shown.
pub fn shown(f: &Folder, order: &[u32], hidden: bool, typed: &str) -> Vec<u32> {
    let wanted = Wanted::new(typed);
    if hidden && wanted.none() {
        return order.to_vec();
    }
    let parts: Vec<Vec<u32>> = order
        .par_chunks(8192)
        .map(|part| {
            let mut small = vec![];
            part.iter().copied().filter(|i| (hidden || !f.items[*i as usize].is(HIDDEN)) && wanted.takes(f, *i as usize, &mut small)).collect()
        })
        .collect();
    parts.concat()
}

/// How a folder is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct How {
    pub sort: Sort,
    pub hidden: bool,
    /// Only names with this in them.
    pub typed: String,
}

/// The whole order of a folder, and the part of it that is shown.
#[derive(Clone, Default)]
pub struct Rows {
    pub all: Arc<Vec<u32>>,
    pub shown: Arc<Vec<u32>>,
}

pub fn arrange(f: &Folder, how: &How) -> Rows {
    again(f, how, Arc::new(order(f, how.sort)))
}

/// As `arrange`, when the order is known already.
pub fn again(f: &Folder, how: &How, all: Arc<Vec<u32>>) -> Rows {
    let shown = shown(f, &all, how.hidden, &how.typed);
    let shown = if shown.len() == all.len() { all.clone() } else { Arc::new(shown) };
    Rows { all, shown }
}

/// What the reader of a folder says.
pub enum News {
    /// The folder so far, what of it is shown and how, and whether that is all.
    Read(Arc<Folder>, Rows, How, bool),
    Trouble(Trouble),
}

/// An event of Windows.
struct Bell(HANDLE);

// SAFETY: events may be used from every thread.
unsafe impl Send for Bell {}
unsafe impl Sync for Bell {}

impl Drop for Bell {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// Tells of changes in a folder.
struct Watch(HANDLE);

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { _ = FindCloseChangeNotification(self.0) };
    }
}

/// Reads a folder on a thread of its own and again whenever it changes, until it is dropped.
pub struct Reader {
    stop: Arc<Bell>,
    again: Arc<Bell>,
    pub how: Arc<Mutex<How>>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { _ = SetEvent(self.stop.0) };
    }
}

impl Reader {
    pub fn start(path: PathBuf, how: How, tell: impl Fn(News) -> bool + Send + 'static) -> Option<Self> {
        let bell = |stays| unsafe { CreateEventW(None, stays, false, None) }.ok().map(|h| Arc::new(Bell(h)));
        let me = Self { stop: bell(true)?, again: bell(false)?, how: Arc::new(Mutex::new(how)) };
        let (stop, again, how) = (me.stop.clone(), me.again.clone(), me.how.clone());
        thread("folder", move || follow(&path, &stop, &again, &how, tell));
        Some(me)
    }

    /// Looks at the folder once more, for drives that do not tell.
    pub fn look_again(&self) {
        unsafe { _ = SetEvent(self.again.0) };
    }
}

/// Holding a drive that can be pulled out would keep it from being ejected.
fn is_fixed(path: &Path) -> bool {
    let root: PathBuf = path.components().take(2).collect();
    unsafe { GetDriveTypeW(wide(&root.to_string_lossy()).ptr()) == DRIVE_FIXED }
}

/// Without a word from Windows, how often to look whether something came or went.
const LOOK: Duration = Duration::from_secs(2);

fn follow(path: &Path, stop: &Bell, again: &Bell, how: &Mutex<How>, tell: impl Fn(News) -> bool) {
    let stopped = |wait: Duration| unsafe { WaitForSingleObject(stop.0, wait.as_millis() as u32) == WAIT_OBJECT_0 };
    let told = |f: Arc<Folder>, end| {
        let how = how.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let rows = arrange(&f, &how);
        tell(News::Read(f, rows, how, end))
    };
    // Watching begins before reading, so that no change gets lost between them.
    let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let watch = || if is_fixed(path) { unsafe { FindFirstChangeNotificationW(wide(&long(path)).ptr(), false, what) }.ok().map(Watch) } else { None };
    let changed = || std::fs::metadata(real(path)).ok().map(|m| m.last_write_time());
    let mut watched = watch();
    let mut stamp = changed();
    let mut last: Option<Result<Arc<Folder>, Trouble>> = None;
    loop {
        let begun = Instant::now();
        let mut next = Duration::ZERO;
        let first = last.is_none();
        let read = read(path, |so_far| {
            // Later parts are shown now and then only, because each one is a copy.
            if first && so_far.items.len() > 400 && begun.elapsed() >= next {
                next = (begun.elapsed() * 3).max(Duration::from_millis(250));
                if !told(Arc::new(so_far.clone()), false) {
                    return false;
                }
            }
            !stopped(Duration::ZERO)
        })
        .map(Arc::new);
        if stopped(Duration::ZERO) {
            return;
        }
        if last.as_ref() != Some(&read) {
            let there = match &read {
                Ok(f) => told(f.clone(), true),
                Err(t) => tell(News::Trouble(t.clone())),
            };
            if !there {
                return;
            }
        }
        let gone = read.is_err();
        last = Some(read);
        // A folder that changes all the time may take a twentieth of a processor, no more.
        if stopped((begun.elapsed() * 20).max(Duration::from_millis(if first { 30 } else { 250 }))) {
            return;
        }
        loop {
            let bells = [stop.0, again.0, watched.as_ref().map_or(stop.0, |w| w.0)];
            let quiet = if watched.is_some() && !gone { u32::MAX } else { LOOK.as_millis() as u32 };
            let rang = unsafe { WaitForMultipleObjects(&bells[..if watched.is_some() && !gone { 3 } else { 2 }], false, quiet) }.0;
            match rang {
                0 => return,
                1 => break,
                2 => {
                    // Changes come in bunches.
                    if stopped(Duration::from_millis(50)) {
                        return;
                    }
                    if watched.as_ref().is_some_and(|w| unsafe { FindNextChangeNotification(w.0) }.is_err()) {
                        watched = None;
                    }
                    break;
                }
                _ => {
                    let now = changed();
                    let back = gone && now.is_some() && !matches!(last, Some(Err(Trouble::Denied | Trouble::File)));
                    if now != stamp || back {
                        stamp = now;
                        if back {
                            watched = watch();
                        }
                        break;
                    }
                }
            }
        }
    }
}

/// The way to write a path that may be longer than 260 letters.
fn long(path: &Path) -> String {
    if path.as_os_str().len() < 240 && !odd(path) { path.to_string_lossy().into() } else { literal(path) }
}

/// The path as Windows takes it without changing anything, however long it is.
pub fn literal(path: &Path) -> String {
    let p = path.to_string_lossy().replace('/', "\\");
    if p.starts_with(r"\\?\") {
        return p;
    }
    p.strip_prefix(r"\\").map_or_else(|| format!(r"\\?\{p}"), |share| format!(r"\\?\UNC\{share}"))
}

/// Goes through all folders below one, on several threads. `see` gets each folder with the
/// way to it. Ends when there are no more, or when `stop` is set.
pub fn walk(root: &Path, stop: &AtomicBool, see: impl Fn(&OsStr, &Folder) + Sync) {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    // What waits, and how many are at work and may add more.
    let list = Mutex::new((vec![PathBuf::new()], 0));
    let more = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut all = list.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if stop.load(Relaxed) || all.0.is_empty() && all.1 == 0 {
                        return more.notify_all();
                    }
                    let Some(below) = all.0.pop() else {
                        all = more.wait(all).unwrap_or_else(|e| e.into_inner());
                        continue;
                    };
                    all.1 += 1;
                    drop(all);
                    let found = read(&root.join(&below), |_| !stop.load(Relaxed)).unwrap_or_default();
                    see(below.as_os_str(), &found);
                    let deeper = (0..found.items.len()).filter(|i| found.items[*i].is(DIR) && !found.items[*i].is(LINK)).map(|i| below.join(found.os_name(i)));
                    all = list.lock().unwrap_or_else(|e| e.into_inner());
                    all.0.extend(deeper);
                    all.1 -= 1;
                    more.notify_all();
                }
            });
        }
    });
}

/// More finds than this help nobody.
pub const MOST: usize = 100_000;

/// Looks for names below a folder. `tell` gets everything found so far now and then, and
/// at the end once more, with true.
pub fn search(root: &Path, typed: &str, hidden: bool, stop: &AtomicBool, tell: impl Fn(Arc<Folder>, bool) + Sync) {
    let wanted = Wanted::new(typed);
    let begun = Instant::now();
    let found = Mutex::new((Folder::new(root.into()), Duration::ZERO, 0));
    walk(root, stop, |below, f| {
        let mut small = vec![];
        let hits: Vec<usize> = (0..f.items.len()).filter(|i| (hidden || !f.items[*i].is(HIDDEN)) && wanted.takes(f, *i, &mut small)).collect();
        let mut all = found.lock().unwrap_or_else(|e| e.into_inner());
        hits.into_iter().for_each(|i| all.0.copy(f, i, below));
        if all.0.items.len() >= MOST {
            stop.store(true, Relaxed);
        }
        let now = begun.elapsed();
        if now >= all.1 && all.0.items.len() > all.2 {
            all.1 = now + (now / 4).max(Duration::from_millis(100));
            all.2 = all.0.items.len();
            let copy = Arc::new(all.0.clone());
            drop(all);
            tell(copy, false);
        }
    });
    tell(Arc::new(found.into_inner().unwrap_or_else(|e| e.into_inner()).0), true);
}

/// Finds with their sizes and times, as far as they fit the filter. What is no longer there is
/// left out. `so_far` sees them now and then.
pub fn facts(f: &Folder, filter: &Filter, stop: &AtomicBool, mut so_far: impl FnMut(&Folder)) -> Folder {
    let mut out = Folder::new(f.path.clone());
    let all: Vec<usize> = (0..f.items.len()).collect();
    let mut told = Instant::now();
    for part in all.chunks(8192) {
        let known: Vec<Option<(u8, u64, u64)>> = part.par_iter().map(|i| if stop.load(Relaxed) { None } else { fact(&real(&f.path(*i))) }).collect();
        for (i, (flags, size, time)) in part.iter().zip(known).filter_map(|(i, k)| Some((*i, k?))) {
            if filter.fits(flags & DIR != 0, size, time) {
                out.push(f.os_below(i), f.os_name(i), flags, size, time);
            }
        }
        if stop.load(Relaxed) {
            break;
        }
        if told.elapsed() > Duration::from_millis(120) && part.last() != all.last() {
            so_far(&out);
            told = Instant::now();
        }
    }
    out
}

/// Flags, size and time of one file, without opening it if that can be avoided.
fn fact(p: &Path) -> Option<(u8, u64, u64)> {
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    let plain = wide(&long(p));
    let quick = p.to_str().is_some() && unsafe { GetFileAttributesExW(plain.ptr(), GetFileExInfoStandard, &raw mut d as *mut c_void) }.is_ok();
    if quick && d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
        let whole = |high: u32, low: u32| (high as u64) << 32 | low as u64;
        return Some((flags(d.dwFileAttributes, 0), whole(d.nFileSizeHigh, d.nFileSizeLow), whole(d.ftLastWriteTime.dwHighDateTime, d.ftLastWriteTime.dwLowDateTime)));
    }
    let m = std::fs::symlink_metadata(p).ok()?;
    Some((flags(m.file_attributes(), if m.file_type().is_symlink() { 0xA000_000C } else { 0 }), m.file_size(), m.last_write_time()))
}

/// Finds as they are after files were changed: `moved` says what went from where to where, and
/// what went for good has nowhere to be. Whatever else is new and fits comes in, too.
pub fn mend(f: &Folder, typed: &str, moved: &[(PathBuf, PathBuf)]) -> Folder {
    let (root, wanted) = (fold(&f.path), Wanted::new(typed));
    let by_name: HashMap<String, &Path> = moved.iter().map(|(from, to)| (fold(from), to.as_path())).collect();
    let mut out = Folder::new(f.path.clone());
    let there: RefCell<HashSet<String>> = RefCell::default();
    let add = |out: &mut Folder, p: &Path, line: Option<&Line>| {
        let (Some(name), Some(up)) = (p.file_name(), p.parent()) else { return };
        let up = up.to_string_lossy();
        // Letters of another size may take another number of bytes, so this counts them.
        let Some(below) = fold(Path::new(&*up)).starts_with(&root).then(|| up.chars().skip(f.path.to_string_lossy().trim_end_matches('\\').chars().count()).collect::<String>()) else { return };
        if !below.is_empty() && !below.starts_with('\\') && !f.path.as_os_str().is_empty() {
            return;
        }
        let Ok(m) = std::fs::symlink_metadata(real(p)) else { return };
        let new = there.borrow_mut().insert(fold(p));
        if new && wanted.filter.fits(m.is_dir(), m.file_size(), m.last_write_time()) || line.is_some() {
            let (tag, n) = (if m.file_type().is_symlink() { 0xA000_000C } else { 0 }, out.items.len());
            out.push(OsStr::new(below.trim_start_matches('\\')), name, flags(m.file_attributes(), tag), m.file_size(), m.last_write_time());
            if let Some(l) = line.filter(|_| out.items.len() > n) {
                out.lines.push(l.clone());
            }
        }
    };
    for i in 0..f.items.len() {
        let p = f.path(i);
        // It may have gone together with a folder above it.
        let gone = p.ancestors().take_while(|a| *a != f.path).find_map(|a| Some((a, *by_name.get(&fold(a))?)));
        match gone {
            None => {
                there.borrow_mut().insert(fold(&p));
                out.copy(f, i, f.os_below(i));
            }
            Some((_, to)) if to.as_os_str().is_empty() => {}
            Some((a, to)) => add(&mut out, &p.strip_prefix(a).map_or_else(|_| to.into(), |rest| if rest.as_os_str().is_empty() { to.into() } else { to.join(rest) }), f.lines.get(i)),
        }
    }
    let mut small = vec![];
    // Finds inside of files were found by what is in them, not by their names.
    for (_, to) in moved.iter().filter(|_| f.lines.is_empty()) {
        if to.file_name().is_some_and(|n| wanted.fits(n.as_encoded_bytes(), &mut small)) {
            add(&mut out, to, None);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(names: &[(&str, u8, u64, u64)]) -> Folder {
        let mut f = Folder::new(r"C:\x".into());
        names.iter().for_each(|n| f.push(OsStr::new(""), OsStr::new(n.0), n.1, n.2, n.3));
        f
    }

    fn sorted(f: &Folder, by: By, down: bool) -> Vec<String> {
        order(f, Sort { by, down }).into_iter().map(|i| f.name(i as usize).into()).collect()
    }

    #[test]
    fn names_stand_in_the_order_people_expect() {
        let f = folder(&["b.txt", "a10", "a9", "A2", "Łódź", "lody", "lodz", "_x", "2", "10", "a", "żaba", "zebra", "a 1", "漢字"].map(|n| (n, 0, 0, 0)));
        assert_eq!(sorted(&f, By::Name, false), ["_x", "2", "10", "a", "a 1", "A2", "a9", "a10", "b.txt", "lody", "lodz", "Łódź", "żaba", "zebra", "漢字"]);
        assert_eq!(BARE[0x141 - 0xC0], b'l');
        assert_eq!(BARE[0x17A - 0xC0], b'z');
    }

    #[test]
    fn folders_come_first_whatever_the_order() {
        let f = folder(&[("b", 0, 5, 3), ("a", 0, 9, 1), ("z", DIR, 0, 2), ("y", DIR, 0, 9)]);
        assert_eq!(sorted(&f, By::Name, true), ["z", "y", "b", "a"]);
        assert_eq!(sorted(&f, By::Size, true), ["y", "z", "a", "b"]);
        assert_eq!(sorted(&f, By::Date, false), ["z", "y", "a", "b"]);
    }

    #[test]
    fn looking_for_names() {
        let fits = |typed: &str, name: &str| Wanted::new(typed).fits(name.as_bytes(), &mut vec![]);
        assert!(fits("lodz", "Moja Łódź.TXT") && fits("ŁÓDŹ", "lodz") && fits("", "x"));
        assert!(fits("*.txt", "a.TXT") && fits("a?c*", "abcdef") && fits("*b*d", "abcbd"));
        assert!(!fits("*.txt", "a.txt.bak") && !fits("abc", "ab") && !fits("a?", "a"));
    }

    #[test]
    fn hidden_ones_stay_away() {
        let f = folder(&[("b", HIDDEN, 0, 0), ("ab", 0, 0, 0), ("c", 0, 0, 0)]);
        assert_eq!(shown(&f, &[0, 1, 2], false, ""), [1, 2]);
        assert_eq!(shown(&f, &[0, 1, 2], true, "b"), [0, 1]);
    }

    #[test]
    fn filters_go_with_the_words() {
        let f = folder(&[("report.pdf", 0, 5000, 0), ("report.txt", 0, 10, 0), ("reports", DIR, 0, 0), ("Łan.TXT", 0, 9000, 0)]);
        let of = |typed| shown(&f, &[0, 1, 2, 3], false, typed);
        assert_eq!([of("report ext:pdf,txt"), of("size:>4kb"), of("ext:txt size:<1kb"), of("lan ext:")], [vec![0, 1], vec![0, 3], vec![1], vec![3]]);
        assert_eq!(of("ext:foo"), Vec::<u32>::new());
    }

    #[test]
    fn lines_follow_their_files() {
        let root = std::env::temp_dir().join(format!("groundswell-lines-{}", std::process::id()));
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join(r"b\new.txt"), "x").unwrap();
        let mut f = Folder::new(root.clone());
        for (name, number) in [("gone.txt", 1), ("old.txt", 2), ("old.txt", 7), ("stays.txt", 3)] {
            f.push(OsStr::new("a"), OsStr::new(name), 0, 0, 0);
            f.lines.push(Line { number, text: "x".into() });
        }
        let moved = [(root.join(r"a\gone.txt"), PathBuf::new()), (root.join(r"a\old.txt"), root.join(r"b\new.txt")), (PathBuf::new(), root.join(r"b\new.txt"))];
        let m = mend(&f, "x", &moved);
        let all: Vec<_> = (0..m.items.len()).map(|i| (String::from_utf8_lossy(m.key(i)).to_string(), m.whose(i).1)).collect();
        assert_eq!(all, [(r"b\new.txt".into(), 2), (r"b\new.txt".into(), 7), (r"a\stays.txt".into(), 3)]);
        // Two lines of one file are two finds, and stay in their order.
        assert_eq!(order(&m, Sort { by: By::Name, down: false }), [0, 1, 2]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn endings_and_paths() {
        let mut f = folder(&[("a.TXT", 0, 0, 0), ("b.txt", 0, 0, 0), (".git", 0, 0, 0), ("c.d", DIR, 0, 0)]);
        f.push(OsStr::new(r"in\here"), OsStr::new("d.png"), 0, 0, 0);
        assert_eq!((0..5).map(|i| f.ext(i)).collect::<Vec<_>>(), ["txt", "txt", "", "", "png"]);
        assert_eq!((f.name(4).as_ref(), f.below(4).as_ref()), ("d.png", r"in\here"));
        assert_eq!(f.path(4), PathBuf::from(r"C:\x\in\here\d.png"));
    }

    /// Set GROUNDSWELL_TEST_TREE to a folder made for this.
    #[test]
    #[ignore = "needs a large folder"]
    fn reading_is_quick() {
        let path = PathBuf::from(std::env::var_os("GROUNDSWELL_TEST_TREE").expect("a folder to read"));
        for _ in 0..4 {
            let t = Instant::now();
            let mut first = None;
            let f = read(&path, |f| {
                first.get_or_insert((f.items.len(), t.elapsed()));
                true
            })
            .expect("readable");
            let read = t.elapsed();
            let o = order(&f, Sort { by: By::Name, down: false });
            let sorted = t.elapsed() - read;
            let t = Instant::now();
            let n = shown(&f, &o, false, "99").len();
            println!("{} items: first {first:?}, read {read:?}, sorted {sorted:?}, {n} found {:?}", f.items.len(), t.elapsed());
        }
        let t = Instant::now();
        search(&path, "99", false, &AtomicBool::new(false), |f, end| println!("search: {} {end} {:?}", f.items.len(), t.elapsed()));
    }

    #[test]
    fn some_names_are_not_what_windows_reads() {
        let yes = |p: &str| odd(Path::new(p));
        assert!(yes(r"C:\a\notes.") && yes(r"C:\a \b") && !yes(r"C:\a.b\..\.git") && !yes(r"C:\"));
        assert_eq!(real(Path::new(r"C:\a\x.")), PathBuf::from(r"\\?\C:\a\x."));
        assert_eq!(real(Path::new(r"\\pc\all\x ")), PathBuf::from(r"\\?\UNC\pc\all\x "));
        assert_eq!(real(Path::new(r"C:\a\x")), PathBuf::from(r"C:\a\x"));
        assert_eq!(fold(Path::new(r"C:/A\Ł\")), r"c:\a\ł");
    }

    #[test]
    fn finds_follow_their_files() {
        let root = std::env::temp_dir().join(format!("groundswell-mend-{}", std::process::id()));
        for d in ["a", "b"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [r"a\note 2", r"b\other", r"b\note 3", "note 4", "note x."] {
            std::fs::write(real(&root.join(f)), "").unwrap();
        }
        // As a search found them, before most of it was changed.
        let mut f = Folder::new(root.clone());
        for (below, name) in [("", "note 1"), ("old", "note 2"), ("", "note 4"), ("c", "note 5")] {
            f.push(OsStr::new(below), OsStr::new(name), 0, 0, 0);
        }
        let at = |p: &str| root.join(p);
        let moved = [(at("note 1"), PathBuf::new()), (at("old"), at("a")), (at("c"), PathBuf::new()), (at("no find"), at(r"b\other")), (PathBuf::new(), at(r"B\note 3")), (PathBuf::new(), at("note 4"))];
        let m = mend(&f, "note", &moved);
        let all: Vec<_> = (0..m.items.len()).map(|i| String::from_utf8_lossy(m.key(i)).to_string()).collect();
        assert_eq!(all, [r"a\note 2", "note 4", r"B\note 3"]);
        let dot = read(&root, |_| true).unwrap();
        assert!(dot.find(OsStr::new("note x.")).is_some());
        std::fs::remove_file(real(&at("note x."))).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }
}
