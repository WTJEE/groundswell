//! Looks for words inside of files, in all folders below one.
//!
//! Folders and files are read by as many threads as there are processors. Each has one room
//! to read into, and looks at 32 places of it at once for the two rarest letters of what is
//! wanted, large or small. Nothing is written, and nothing is fetched from the cloud.

use super::disk;
use super::filter::Filter;
use super::find::is_junk;
use super::folder::{self, CLOUD, DIR, Folder, HIDDEN, LINK, Line};
use crate::app::files::kinds::{self, Group};
use std::ffi::OsStr;
use std::ops::Range;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

/// More lines than this help nobody.
pub const MOST: usize = 20_000;
/// So many lines of one file.
const EACH: usize = 200;
/// Larger files are left out, unless somebody asks for a size.
pub const LARGE: u64 = 64 << 20;
/// How much of a file is read at once.
const ROOM: usize = 1 << 20;

// ---------------------------------------------------------------- the word

/// What is looked for. Large and small letters are the same.
pub struct Needle {
    /// The same letters small and large, each pair equally long.
    low: Vec<u8>,
    high: Vec<u8>,
    /// Where letters of several bytes are.
    long: Vec<Range<usize>>,
    /// The two places in it that are looked at first.
    at: (usize, usize),
}

/// The most frequent bytes in texts and in code, the most frequent one first.
const OFTEN: &[u8] = b" etaoinsrlcdupmhfg.b_y,-()v/\"=w;:x*'k0><1j{}2z[]q3456789$#+@&|!?\\~`^%";

impl Needle {
    pub fn new(text: &str) -> Option<Self> {
        let mut n = Self { low: vec![], high: vec![], long: vec![], at: (0, 0) };
        let one = |c: char, mut all: Box<dyn Iterator<Item = char>>| all.next().filter(|o| all.next().is_none() && o.len_utf8() == c.len_utf8()).unwrap_or(c);
        for c in text.chars() {
            // A letter whose other form takes more room is only found as it is.
            let (low, high) = (one(c, Box::new(c.to_lowercase())), one(c, Box::new(c.to_uppercase())));
            let from = n.low.len();
            n.low.extend_from_slice(low.encode_utf8(&mut [0; 4]).as_bytes());
            n.high.extend_from_slice(high.encode_utf8(&mut [0; 4]).as_bytes());
            if n.low.len() - from > 1 {
                n.long.push(from..n.low.len());
            }
        }
        let seldom = |i: &usize| OFTEN.iter().position(|o| *o == n.low[*i]).unwrap_or(OFTEN.len());
        let first = (0..n.low.len()).max_by_key(seldom)?;
        let second = (0..n.low.len()).filter(|i| *i != first).max_by_key(seldom).unwrap_or(first);
        n.at = (first, second);
        Some(n)
    }

    pub fn len(&self) -> usize {
        self.low.len()
    }

    /// Whether it stands at the beginning of this.
    fn here(&self, hay: &[u8]) -> bool {
        let Some(hay) = hay.get(..self.len()) else { return false };
        (0..hay.len()).all(|i| hay[i] == self.low[i] || hay[i] == self.high[i]) && self.long.iter().all(|r| hay[r.clone()] == self.low[r.clone()] || hay[r.clone()] == self.high[r.clone()])
    }

    /// Where it stands next.
    pub fn find(&self, hay: &[u8], from: usize) -> Option<usize> {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor can do it, as just asked.
            return unsafe { self.find_wide(hay, from) };
        }
        self.find_plain(hay, from)
    }

    fn find_plain(&self, hay: &[u8], from: usize) -> Option<usize> {
        let a = self.at.0;
        let rest = hay.get(from + a..)?;
        let mut hits = memchr::memchr2_iter(self.low[a], self.high[a], rest).map(|i| from + i);
        hits.find(|i| self.here(&hay[*i..]))
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn find_wide(&self, hay: &[u8], from: usize) -> Option<usize> {
        use std::arch::x86_64::*;
        let (a, b) = self.at;
        let far = a.max(b);
        let all = |v: u8| _mm256_set1_epi8(v as i8);
        let (la, ha, lb, hb) = (all(self.low[a]), all(self.high[a]), all(self.low[b]), all(self.high[b]));
        let mut i = from;
        while i + far + 32 <= hay.len() {
            // SAFETY: both ends were just checked.
            let (x, y) = unsafe { (_mm256_loadu_si256(hay.as_ptr().add(i + a).cast()), _mm256_loadu_si256(hay.as_ptr().add(i + b).cast())) };
            let x = _mm256_or_si256(_mm256_cmpeq_epi8(x, la), _mm256_cmpeq_epi8(x, ha));
            let y = _mm256_or_si256(_mm256_cmpeq_epi8(y, lb), _mm256_cmpeq_epi8(y, hb));
            let mut hits = _mm256_movemask_epi8(_mm256_and_si256(x, y)) as u32;
            while hits != 0 {
                let at = i + hits.trailing_zeros() as usize;
                if self.here(&hay[at..]) {
                    return Some(at);
                }
                hits &= hits - 1;
            }
            i += 32;
        }
        self.find_plain(hay, i)
    }

    /// All places in a short text, for showing them.
    pub fn all(&self, text: &str) -> Vec<Range<usize>> {
        let (mut out, mut from) = (vec![], 0);
        while let Some(at) = self.find(text.as_bytes(), from) {
            from = at + self.len();
            out.push(at..from);
        }
        out
    }
}

/// The words and the filter in what was typed.
pub fn wanted(typed: &str) -> (Option<Needle>, Filter) {
    let (text, filter) = Filter::split(typed, true);
    (Needle::new(&text), filter)
}

// ---------------------------------------------------------------- one file

/// How a line is shown: without the room before it, and around the place if it is long.
fn excerpt(line: &[u8], at: usize) -> Arc<str> {
    const BEFORE: usize = 60;
    const LONG: usize = 320;
    let blank = line[..at].iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
    let mut from = blank;
    if at - blank > BEFORE + 30 {
        from = at - BEFORE;
        // Not in the middle of a letter.
        while from < at && line[from] & 0xC0 == 0x80 {
            from += 1;
        }
    }
    let mut to = (from + LONG).min(line.len());
    while to < line.len() && to > from && line[to] & 0xC0 == 0x80 {
        to -= 1;
    }
    let text = String::from_utf8_lossy(&line[from..to]);
    let mut out = String::with_capacity(text.len() + 6);
    if from > blank {
        out.push('…');
    }
    out.extend(text.trim_end().chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()));
    if to < line.len() {
        out.push('…');
    }
    out.into()
}

/// Finds the lines in one piece of a file. Says how many lines the piece ends after.
fn lines(needle: &Needle, text: &[u8], first: u32, whole: bool, out: &mut Vec<Line>) -> u32 {
    let (mut from, mut counted, mut number) = (0, 0, first);
    while out.len() < EACH {
        let Some(at) = needle.find(text, from) else { break };
        let begin = memchr::memrchr(b'\n', &text[from..at]).map_or(from, |i| from + i + 1);
        let end = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |i| at + i);
        number += memchr::memchr_iter(b'\n', &text[counted..at]).count() as u32;
        counted = at;
        out.push(Line { number, text: excerpt(&text[begin..end], at - begin) });
        from = end + 1;
        if from >= text.len() {
            break;
        }
    }
    if whole || out.len() >= EACH { number } else { number + memchr::memchr_iter(b'\n', &text[counted..]).count() as u32 }
}

/// Why nobody looked into a file.
enum Not {
    Text,
    Open,
    Large,
}

/// Endings of files that hold no text anybody could find in them.
fn sealed(ext: &str) -> bool {
    match kinds::group(ext) {
        Group::Picture | Group::Video | Group::Sound => true,
        Group::Paper => ext != "rtf",
        Group::Program => ext != "url",
        Group::Text => false,
        Group::Other => matches!(
            ext,
            "dll" | "sys" | "zip" | "rar" | "7z" | "gz" | "xz" | "bz2" | "zst" | "tgz" | "jar" | "iso" | "vhd" | "vhdx" | "ttf" | "otf" | "woff" | "woff2" | "sqlite" | "sqlite3" | "blend" | "glb" | "fbx" | "class" | "pyc" | "pyd" | "o" | "a" | "lib" | "pdb" | "rlib" | "rmeta" | "wasm" | "bin" | "dat" | "pak" | "cab" | "msix" | "apk" | "nupkg" | "vsix" | "onnx" | "safetensors" | "gguf" | "node"
        ),
    }
}

/// Reads one file and finds the lines in it.
fn look(path: &[u16], size: u64, needle: &Needle, room: &mut Vec<u8>, stop: &AtomicBool, bytes: &mut u64, out: &mut Vec<Line>) -> Result<(), Not> {
    room.resize(ROOM, 0);
    // No recall: a file that is only in the cloud stays there, whatever its flags said.
    let how = FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_NO_RECALL;
    let file = unsafe { CreateFileW(PCWSTR(path.as_ptr()), FILE_READ_DATA.0, disk::SHARED, None, OPEN_EXISTING, how, None) }.map(disk::Held).map_err(|_| Not::Open)?;
    let (mut kept, mut number, mut begun) = (0, 1, false);
    loop {
        let mut got = 0;
        unsafe { ReadFile(file.0, Some(&mut room[kept..]), Some(&mut got), None) }.map_err(|_| Not::Open)?;
        *bytes += got as u64;
        let end = kept + got as usize;
        // Less than there is room for means that nothing follows.
        let whole = end < room.len();
        if !std::mem::replace(&mut begun, true) {
            let wide = matches!(room[..end], [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
            if wide {
                if size > 16 << 20 {
                    return Err(Not::Large);
                }
                let mut all = room[..end].to_vec();
                while got > 0 {
                    unsafe { ReadFile(file.0, Some(&mut room[..]), Some(&mut got), None) }.map_err(|_| Not::Open)?;
                    all.extend_from_slice(&room[..got as usize]);
                    *bytes += got as u64;
                }
                let turned = all[0] == 0xFE;
                let units: Vec<u16> = all[2..].chunks_exact(2).map(|c| if turned { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
                lines(needle, String::from_utf16_lossy(&units).as_bytes(), 1, true, out);
                return Ok(());
            }
            if memchr::memchr(0, &room[..end.min(8192)]).is_some() {
                return Err(Not::Text);
            }
        }
        // The last line goes on in the next piece.
        let cut = if whole { end } else { memchr::memrchr(b'\n', &room[..end]).map_or(end, |i| i + 1) };
        number = lines(needle, &room[..cut], number, whole, out);
        if whole || out.len() >= EACH || stop.load(Relaxed) {
            return Ok(());
        }
        room.copy_within(cut..end, 0);
        kept = end - cut;
    }
}

// ---------------------------------------------------------------- all files

/// What was looked at so far, and what was not.
#[derive(Default)]
pub struct Seen {
    pub files: AtomicUsize,
    pub bytes: AtomicU64,
    /// Folders in which programs keep their own things.
    pub junk: AtomicUsize,
    pub large: AtomicUsize,
    pub cloud: AtomicUsize,
    /// Pictures, programs and the like.
    pub sealed: AtomicUsize,
    /// Others have them, or nobody may read them.
    pub shut: AtomicUsize,
    /// There were more lines than anybody wants to see.
    pub full: AtomicBool,
}

impl Seen {
    /// What was left out, in words, or nothing.
    pub fn left_out(&self) -> String {
        let one = |n: &AtomicUsize, one: &str, many: &str| match n.load(Relaxed) {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{} {many}", kinds::count(n))),
        };
        let all = [
            one(&self.junk, "folder of programs", "folders of programs"),
            one(&self.large, "very large file", "very large files"),
            one(&self.cloud, "file in the cloud", "files in the cloud"),
            one(&self.shut, "locked file", "locked files"),
            one(&self.sealed, "file without text", "files without text"),
        ];
        all.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// Some files of a folder that somebody has to look into.
struct Batch {
    folder: Arc<Folder>,
    below: Arc<Path>,
    files: Range<usize>,
}

#[derive(Default)]
struct Todo {
    folders: Vec<PathBuf>,
    files: Vec<Batch>,
    /// How many are at work and may add more.
    busy: usize,
}

/// How many files one thread takes at a time.
const BATCH: usize = 24;

struct Search<'a> {
    root: &'a Path,
    needle: &'a Needle,
    filter: &'a Filter,
    hidden: bool,
    stop: &'a AtomicBool,
    seen: &'a Seen,
    todo: Mutex<Todo>,
    more: Condvar,
    found: Mutex<Folder>,
    /// Rings when something was found, and when all is done.
    news: Condvar,
}

/// Looks through all files below a folder. `tell` gets what was found so far now and then, or
/// nothing if only the counts went on, and at the end all of it once more, with true.
pub fn search(root: &Path, typed: &str, hidden: bool, stop: &AtomicBool, seen: &Seen, tell: impl Fn(Option<Arc<Folder>>, bool)) {
    let (needle, filter) = wanted(typed);
    let Some(needle) = needle else { return tell(Some(Arc::new(Folder::new(root.into()))), true) };
    let todo = Todo { folders: vec![PathBuf::new()], ..Default::default() };
    let s = Search { root, needle: &needle, filter: &filter, hidden, stop, seen, todo: Mutex::new(todo), more: Condvar::new(), found: Mutex::new(Folder::new(root.into())), news: Condvar::new() };
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 16);
    let left = AtomicUsize::new(workers);
    let (mut told, mut seen_some) = (false, false);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                s.work();
                let _held = lock(&s.found);
                left.fetch_sub(1, Relaxed);
                s.news.notify_all();
            });
        }
        let (mut last, mut due) = (0, Instant::now() + Duration::from_millis(50));
        let going = || left.load(Relaxed) > 0 && !stop.load(Relaxed);
        let mut found = lock(&s.found);
        while going() {
            // A little time for the first ones to gather, and for the window to show them.
            found = s.news.wait_timeout_while(found, due.saturating_duration_since(Instant::now()), |_| going()).unwrap_or_else(|e| e.into_inner()).0;
            if !going() {
                break;
            }
            let copy = (!told || found.items.len() > last).then(|| Arc::new(found.clone()));
            last = found.items.len();
            (told, seen_some) = (true, seen_some || last > 0);
            drop(found);
            tell(copy, false);
            due = Instant::now() + Duration::from_millis(80 + last as u64 / 40);
            found = lock(&s.found);
            if found.items.len() == last {
                found = s.news.wait_timeout_while(found, Duration::from_millis(150), |f| going() && f.items.len() == last).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    });
    let mut found = s.found.into_inner().unwrap_or_else(|e| e.into_inner());
    // Nobody has seen anything yet, so it can still be put in order.
    if !seen_some {
        let mut order: Vec<usize> = (0..found.items.len()).collect();
        order.sort_by_cached_key(|i| (found.below(*i).to_lowercase(), found.name(*i).to_lowercase(), found.whose(*i).1));
        found = found.ordered(order);
    }
    tell(Some(Arc::new(found)), true);
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Search<'_> {
    fn over(&self) -> bool {
        self.stop.load(Relaxed) || self.seen.full.load(Relaxed)
    }

    fn work(&self) {
        let mut room = vec![];
        let mut todo = lock(&self.todo);
        loop {
            if self.over() || todo.folders.is_empty() && todo.files.is_empty() && todo.busy == 0 {
                return self.more.notify_all();
            }
            // Files first, so that not all folders have to be kept.
            if let Some(b) = todo.files.pop() {
                todo.busy += 1;
                drop(todo);
                self.batch(&b, &mut room);
            } else if let Some(below) = todo.folders.pop() {
                todo.busy += 1;
                drop(todo);
                if let Some(b) = self.open(&below) {
                    self.batch(&b, &mut room);
                }
            } else {
                todo = self.more.wait(todo).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            todo = lock(&self.todo);
            todo.busy -= 1;
            if todo.busy == 0 {
                self.more.notify_all();
            }
        }
    }

    /// Reads a folder, leaves most of what is in it to all, and gives back the first files.
    fn open(&self, below: &Path) -> Option<Batch> {
        let Ok(all) = folder::read(&self.root.join(below), |_| !self.over()) else {
            self.seen.shut.fetch_add(1, Relaxed);
            return None;
        };
        let most = if self.filter.size.is_some() { u64::MAX } else { LARGE };
        // Asking once for each ending is enough.
        let sealed: Vec<(bool, bool)> = all.exts.iter().map(|e| (sealed(e), self.filter.has(e))).collect();
        let (mut folders, mut files) = (vec![], Folder::new(PathBuf::new()));
        let mut count = [0usize; 4];
        for (i, it) in all.items.iter().enumerate() {
            if it.is(HIDDEN) && !self.hidden || it.is(LINK) {
                continue;
            }
            if it.is(DIR) {
                if is_junk(all.key(i), 0) {
                    count[0] += 1;
                } else {
                    folders.push(below.join(all.os_name(i)));
                }
                continue;
            }
            let (no_text, ending) = sealed[it.ext as usize];
            if !ending || it.size == 0 || !self.filter.fits(false, it.size, it.time) {
                continue;
            }
            match () {
                _ if it.is(CLOUD) => count[1] += 1,
                _ if no_text => count[2] += 1,
                _ if it.size > most => count[3] += 1,
                _ => files.copy(&all, i, OsStr::new("")),
            }
        }
        for (n, to) in count.into_iter().zip([&self.seen.junk, &self.seen.cloud, &self.seen.sealed, &self.seen.large]) {
            if n > 0 {
                to.fetch_add(n, Relaxed);
            }
        }
        let n = files.items.len();
        let (folder, below): (_, Arc<Path>) = (Arc::new(files), below.into());
        let mut batches: Vec<Batch> = (0..n).step_by(BATCH).map(|i| Batch { folder: folder.clone(), below: below.clone(), files: i..(i + BATCH).min(n) }).collect();
        // The list is taken from its end.
        folders.reverse();
        batches.reverse();
        let first = batches.pop();
        let new = folders.len() + batches.len();
        if new > 0 {
            let mut todo = lock(&self.todo);
            todo.folders.append(&mut folders);
            todo.files.append(&mut batches);
            drop(todo);
            if new == 1 { self.more.notify_one() } else { self.more.notify_all() }
        }
        first
    }

    fn batch(&self, b: &Batch, room: &mut Vec<u8>) {
        let mut path: Vec<u16> = folder::literal(&self.root.join(&b.below)).encode_utf16().collect();
        if path.last() != Some(&92) {
            path.push(92);
        }
        let long = path.len();
        let (mut found, mut lines, mut bytes, mut files) = (Folder::new(self.root.into()), vec![], 0, 0);
        for i in b.files.clone() {
            if self.over() {
                break;
            }
            path.truncate(long);
            path.extend(b.folder.os_name(i).encode_wide().chain([0]));
            lines.clear();
            let to = match look(&path, b.folder.items[i].size, self.needle, room, self.stop, &mut bytes, &mut lines) {
                Ok(()) => &self.seen.files,
                Err(Not::Text) => &self.seen.sealed,
                Err(Not::Open) => &self.seen.shut,
                Err(Not::Large) => &self.seen.large,
            };
            if std::ptr::eq(to, &self.seen.files) { files += 1 } else { _ = to.fetch_add(1, Relaxed) }
            for l in lines.drain(..) {
                let n = found.items.len();
                found.copy(&b.folder, i, b.below.as_os_str());
                if found.items.len() > n {
                    found.lines.push(l);
                }
            }
        }
        self.seen.files.fetch_add(files, Relaxed);
        self.seen.bytes.fetch_add(bytes, Relaxed);
        if !found.items.is_empty() {
            let mut all = lock(&self.found);
            all.join(&found);
            if all.items.len() >= MOST {
                self.seen.full.store(true, Relaxed);
                self.more.notify_all();
            }
            drop(all);
            self.news.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn words_are_found_whatever_their_size() {
        let find = |n: &str, hay: &str| Needle::new(n).unwrap().find(hay.as_bytes(), 0);
        let far = format!("{}Straße ŁÓDŹ {}", "x".repeat(100), "y".repeat(50));
        assert_eq!(find("łódź", &far), Some(108));
        assert_eq!([find("straSSe", &far), find("STRAße", &far), find("xs", &far), find("yy", &far)], [None, Some(100), Some(99), Some(116)]);
        assert_eq!([find("a", "A"), find("ab", "a"), find("ab", ""), find("ż", "Ż")], [Some(0), None, None, Some(0)]);
        assert!(Needle::new("").is_none());
        // Each place in and around the 32 that are looked at together, both ways.
        let n = Needle::new("nEedle").unwrap();
        for at in 0..100 {
            let hay = format!("{}NeedlE{}", ".".repeat(at), "e".repeat(at % 40));
            assert_eq!((n.find(hay.as_bytes(), 0), n.find_plain(hay.as_bytes(), 0)), (Some(at), Some(at)));
            assert_eq!((n.find(hay.as_bytes(), at + 1), n.find(hay.as_bytes(), 500)), (None, None));
        }
        assert_eq!(n.all("needle, Needles"), [0..6, 8..14]);
    }

    fn found(text: &str, needle: &str) -> Vec<(u32, String)> {
        let mut out = vec![];
        lines(&Needle::new(needle).unwrap(), text.as_bytes(), 1, true, &mut out);
        out.into_iter().map(|l| (l.number, l.text.to_string())).collect()
    }

    #[test]
    fn lines_are_counted_and_cut() {
        assert_eq!(found("one\n\ttwo  one \r\n\nOne", "one"), [(1, "one".into()), (2, "two  one".into()), (4, "One".into())]);
        assert_eq!(found("a a a\na", "a").len(), 2);
        let long = format!("{}łap{}", "ż".repeat(300), "ź".repeat(900));
        let (n, text) = found(&long, "łap").remove(0);
        assert!(n == 1 && text.starts_with("…ż") && text.ends_with("ź…") && text.contains("łap") && !text.contains('\u{FFFD}') && text.chars().count() < 200);
        assert_eq!(found(&"x\n".repeat(1000), "x").len(), EACH);
    }

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("groundswell-inside-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        fn has(&self, name: &str, what: impl AsRef<[u8]>) {
            let p = self.0.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, what).unwrap();
        }

        fn find(&self, typed: &str, hidden: bool) -> (Vec<String>, Seen) {
            let (seen, last) = (Seen::default(), Mutex::new(vec![]));
            search(&self.0, typed, hidden, &AtomicBool::new(false), &seen, |f, end| {
                let Some(f) = f else { return };
                assert_eq!(f.items.len(), f.lines.len());
                if end {
                    *lock(&last) = (0..f.items.len()).map(|i| format!("{}:{} {}", String::from_utf8_lossy(f.key(i)), f.lines[i].number, f.lines[i].text)).collect();
                }
            });
            let mut all = last.into_inner().unwrap();
            all.sort();
            (all, seen)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn files_are_looked_through() {
        let p = Place::new("all");
        p.has("a.txt", "first\nthe Lamp is lit\n");
        p.has("deep/er/b.rs", "let lamp = 1;\nlamp + 1");
        p.has("deep/wide.txt", [0xFF, 0xFE].into_iter().chain("x\nŁódź lamp".encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<u8>>());
        p.has("photo.png", "lamp");
        p.has("raw.foo", b"lamp\0lamp");
        p.has("node_modules/x.js", "lamp");
        p.has(".git/config", "lamp");
        p.has("empty.txt", "");
        for i in 0..100 {
            p.has(&format!("many/{i}.md"), if i % 10 == 0 { "nothing, then\r\na LAMP" } else { "nothing" });
        }
        let (all, seen) = p.find("lamp", false);
        assert_eq!(all.len(), 14, "{all:?}");
        assert!(all.contains(&"a.txt:2 the Lamp is lit".into()) && all.contains(&r"deep\er\b.rs:2 lamp + 1".into()) && all.contains(&r"deep\wide.txt:2 Łódź lamp".into()) && all.contains(&r"many\30.md:2 a LAMP".into()));
        let n = |a: &AtomicUsize| a.load(Relaxed);
        assert_eq!((n(&seen.files), n(&seen.sealed), n(&seen.junk), n(&seen.shut)), (103, 2, 2, 0));
        assert_eq!(seen.left_out(), "2 folders of programs, 2 files without text");
        assert_eq!(p.find("lamp ext:rs", false).0.len(), 2);
        assert_eq!(p.find("the lamp", false).0, ["a.txt:2 the Lamp is lit"]);
        assert_eq!(p.find("lamp size:>1gb", false).0.len(), 0);
        assert_eq!(p.find("no such thing", false).0.len(), 0);
        assert_eq!(p.find("", false).0.len(), 0);
    }

    #[test]
    fn long_files_are_read_in_pieces() {
        let p = Place::new("long");
        // The word stands on both sides of where the first piece ends, and at the very end.
        let line = |i: usize| if i % 5000 == 4999 { format!("line {i} has the mark\n") } else { format!("line {i} has nothing at all in it\n") };
        let text: String = (0..100_000).map(line).collect();
        assert!(text.len() > 3 * ROOM);
        p.has("log.txt", text + "mark");
        let (all, _) = p.find("MARK", false);
        assert_eq!(all.len(), 21);
        assert!(all.contains(&"log.txt:5000 line 4999 has the mark".into()) && all.contains(&"log.txt:100000 line 99999 has the mark".into()) && all.contains(&"log.txt:100001 mark".into()));
        // One endless line.
        p.has("one.txt", "z".repeat(ROOM * 2) + "mark");
        assert_eq!(p.find("mark ext:txt", false).0.len(), 22);
    }

    #[test]
    fn it_stops_at_once_and_when_there_is_enough() {
        let p = Place::new("stop");
        for i in 0..150 {
            p.has(&format!("{}/{i}.txt", i % 7), "word\n".repeat(300));
        }
        let (all, seen) = p.find("word", false);
        assert!(seen.full.load(Relaxed) && all.len() >= MOST && all.len() < MOST + 17 * BATCH * EACH);
        let (seen, stop) = (Seen::default(), AtomicBool::new(true));
        search(&p.0, "word", false, &stop, &seen, |f, end| assert!(end && f.unwrap().items.is_empty()));
        assert_eq!(seen.files.load(Relaxed), 0);
    }

    /// GROUNDSWELL_TEST_TREE is a folder made for this, GROUNDSWELL_WORD what to look for.
    #[test]
    #[ignore = "needs many files"]
    fn how_fast_files_are_looked_through() {
        let root = PathBuf::from(std::env::var_os("GROUNDSWELL_TEST_TREE").expect("a folder to look through"));
        let word = std::env::var("GROUNDSWELL_WORD").unwrap_or("needle".into());
        for _ in 0..std::env::var("GROUNDSWELL_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(4) {
            let (seen, t, first) = (Seen::default(), Instant::now(), Mutex::new(None));
            search(&root, &word, false, &AtomicBool::new(false), &seen, |f, end| {
                let Some(f) = f else { return };
                if !f.items.is_empty() {
                    lock(&first).get_or_insert(t.elapsed());
                }
                if end {
                    println!("{} lines in {:?}, the first after {:?}; {} files, {}", f.items.len(), t.elapsed(), lock(&first), seen.files.load(Relaxed), disk::bytes(seen.bytes.load(Relaxed)));
                }
            });
            println!("left out: {}", seen.left_out());
        }
        // How long it goes on after somebody has had enough.
        let (seen, stop, told) = (Seen::default(), AtomicBool::new(false), Mutex::new(Instant::now()));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                *lock(&told) = Instant::now();
                stop.store(true, Relaxed);
            });
            search(&root, &word, false, &stop, &seen, |_, _| {});
        });
        println!("stopped after {:?}", lock(&told).elapsed());
    }
}
