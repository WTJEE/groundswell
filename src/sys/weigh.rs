//! How much is in a folder. Many threads add up what Windows tells about each folder, and
//! nothing is kept but the sums of the upper folders, so that they are there at once next time.

use super::{disk, thread};
use rayon::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::AddAssign;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, RwLock, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weight {
    /// What the files hold, and what they take on the disk.
    pub size: u64,
    pub disk: u64,
    pub files: u32,
    pub folders: u32,
    /// Windows did not let us look everywhere.
    pub part: bool,
    /// It is all counted. Otherwise there is more to come.
    pub sure: bool,
    /// When it was counted, in seconds, and how many of them it took.
    pub when: u32,
    pub took: u32,
}

impl AddAssign for Weight {
    fn add_assign(&mut self, b: Self) {
        self.size += b.size;
        self.disk += b.disk;
        self.files = self.files.saturating_add(b.files);
        self.folders = self.folders.saturating_add(b.folders);
        self.part |= b.part;
    }
}

/// Sums by the path they are for, of which only a number is kept.
static KNOWN: LazyLock<RwLock<HashMap<u64, Weight>>> = LazyLock::new(RwLock::default);
/// More than so many are not remembered.
const MOST: usize = 40_000;
/// How far below the folder that somebody looks at the sums are remembered.
const DEEP: usize = 2;

fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

fn number(path: impl Iterator<Item = u16>) -> u64 {
    let mut n = 0xcbf2_9ce4_8422_2325u64;
    let mut late = 0;
    for c in char::decode_utf16(path) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        // A slash counts only if something comes after it.
        if c == '\\' {
            late += 1;
            continue;
        }
        for c in std::iter::repeat_n('\\', std::mem::take(&mut late)).chain(c.to_lowercase()) {
            n = (n ^ c as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    n
}

fn key(path: &Path) -> u64 {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    key_of(&wide)
}

fn key_of(path: &[u16]) -> u64 {
    const LONG: [u16; 4] = [92, 92, 63, 92];
    let path = path.strip_suffix(&[0]).unwrap_or(path);
    number(path.strip_prefix(&LONG).unwrap_or(path).iter().copied())
}

/// What is known about a folder, if anything.
pub fn known(path: &Path) -> Option<Weight> {
    KNOWN.read().unwrap_or_else(|e| e.into_inner()).get(&key(path)).copied()
}

fn learn(key: u64, w: Weight) {
    KNOWN.write().unwrap_or_else(|e| e.into_inner()).insert(key, w);
}

/// For made-up folders.
pub fn teach(path: &Path, size: u64, files: u32, folders: u32) {
    learn(key(path), Weight { size, disk: size, files, folders, sure: true, when: now(), ..Default::default() });
}

/// Something changed in here, so this folder and all it is in are counted anew when somebody
/// looks. Until then the old sums are better than none.
pub fn stale(path: &Path) {
    let mut all = KNOWN.write().unwrap_or_else(|e| e.into_inner());
    for p in path.ancestors() {
        if let Some(w) = all.get_mut(&key(p)) {
            w.when = 0;
        }
    }
}

/// Whether it was counted a short while ago. What takes long is not counted as often.
fn fresh(w: &Weight) -> bool {
    w.sure && now().saturating_sub(w.when) < (w.took * 60).clamp(20, 1800)
}

struct Job<'a> {
    stop: &'a AtomicBool,
    /// Everything is counted, however well it is known.
    anew: bool,
}

thread_local! {
    static ROOM: RefCell<disk::Room> = RefCell::new(disk::room());
}

/// Adds up a folder. `so_far` hears of every file for the sum that is shown meanwhile.
fn sum(path: &[u16], deep: usize, job: &Job, so_far: Option<&AtomicU64>) -> Weight {
    let key = (deep <= DEEP).then(|| key_of(path));
    if let Some(w) = key.filter(|_| deep > 0 && !job.anew).and_then(|k| KNOWN.read().unwrap_or_else(|e| e.into_inner()).get(&k).copied()).filter(fresh) {
        if let Some(s) = so_far {
            s.fetch_add(w.size, Relaxed);
        }
        return w;
    }
    let begun = Instant::now();
    let mut w = Weight::default();
    let mut below = vec![];
    let read = ROOM.with_borrow_mut(|room| {
        disk::list(path, room, |e| match (e.link, e.folder) {
            (true, _) => {}
            (_, true) => {
                w.folders += 1;
                if !e.cloud {
                    below.push(disk::below(path, e.name));
                }
            }
            _ => {
                w.files += 1;
                w.size += e.long;
                w.disk += e.size;
            }
        })
    });
    w.part = read.is_err();
    if let Some(s) = so_far {
        s.fetch_add(w.size, Relaxed);
    }
    let one = |p: &Vec<u16>| if job.stop.load(Relaxed) { Weight::default() } else { sum(p, deep + 1, job, so_far) };
    let all = |mut a: Weight, b: Weight| {
        a += b;
        a
    };
    // One or two are not worth waking anybody.
    w += if below.len() < 3 { below.iter().map(one).fold(Weight::default(), all) } else { below.par_iter().map(one).reduce(Weight::default, all) };
    w.sure = !job.stop.load(Relaxed);
    if let Some(k) = key.filter(|_| w.sure) {
        (w.when, w.took) = (now(), begun.elapsed().as_secs() as u32 + 1);
        learn(k, w);
    }
    w
}

/// Counts everything below a folder, and tells now and then that there is more to see.
fn count(pool: &rayon::ThreadPool, path: &Path, job: &Job, tell: &impl Fn()) -> Weight {
    let root = disk::verbatim(path);
    let mut below = vec![];
    _ = disk::list(&root, &mut disk::room(), |e| {
        if e.folder && !e.link && !e.cloud {
            below.push(disk::below(&root, e.name));
        }
    });
    let known = |k: &u64| KNOWN.read().unwrap_or_else(|e| e.into_inner()).get(k).copied();
    // What was known before is shown until there is something better.
    let new: Vec<(u64, &Vec<u16>, AtomicU64)> = below.iter().map(|p| (key_of(p), p, AtomicU64::new(0))).filter(|(k, ..)| job.anew || !known(k).is_some_and(|w| fresh(&w))).collect();
    let unknown: Vec<&(u64, &Vec<u16>, AtomicU64)> = new.iter().filter(|(k, ..)| !known(k).is_some_and(|w| w.sure)).collect();
    let (done, end) = mpsc::channel::<()>();
    std::thread::scope(|s| {
        s.spawn(|| {
            // Dropped at the end, which says that this is all.
            let _done = done;
            pool.install(|| new.par_iter().filter(|_| !job.stop.load(Relaxed)).for_each(|(_, p, so_far)| _ = sum(p, 1, job, Some(so_far))));
        });
        while end.recv_timeout(Duration::from_millis(140)) == Err(mpsc::RecvTimeoutError::Timeout) {
            let mut all = KNOWN.write().unwrap_or_else(|e| e.into_inner());
            for (k, _, so_far) in &unknown {
                let w = all.entry(*k).or_default();
                if !w.sure {
                    w.size = so_far.load(Relaxed);
                }
            }
            // The folder itself is as large as all in it so far.
            let so_far = below.iter().filter_map(|p| all.get(&key_of(p))).map(|w| w.size).sum();
            let whole = all.entry(key_of(&root)).or_default();
            if !whole.sure {
                whole.size = so_far;
            }
            drop(all);
            tell();
        }
    });
    // All of it lies ready by now, so this only adds it up.
    let w = sum(&root, 0, &Job { stop: job.stop, anew: false }, None);
    if job.stop.load(Relaxed) {
        // What was only begun says nothing.
        KNOWN.write().unwrap_or_else(|e| e.into_inner()).retain(|_, w| w.sure);
    }
    w
}

/// Counts folders one after the other, always the ones that were asked for last.
pub struct Weigher {
    ask: mpsc::Sender<(Vec<PathBuf>, bool, Arc<AtomicBool>)>,
    now: Option<(Vec<PathBuf>, Arc<AtomicBool>)>,
}

impl Weigher {
    /// `tell` hears whenever there is something new to show, and whether that is all of it.
    pub fn start(tell: impl Fn(bool) + Send + Sync + 'static) -> Self {
        let (ask, asked) = mpsc::channel::<(Vec<PathBuf>, bool, Arc<AtomicBool>)>();
        thread("weigher", move || {
            if let Some(old) = load() {
                KNOWN.write().unwrap_or_else(|e| e.into_inner()).extend(old);
                tell(true);
            }
            while let Ok((folders, anew, stop)) = asked.recv() {
                let new: Vec<PathBuf> = folders.into_iter().filter(|f| near(f) && (anew || !known(f).is_some_and(|w| fresh(&w)))).collect();
                if new.is_empty() {
                    tell(true);
                    continue;
                }
                let Ok(pool) = workers() else { continue };
                for f in new.iter().filter(|_| !stop.load(Relaxed)) {
                    count(&pool, f, &Job { stop: &stop, anew }, &|| tell(false));
                }
                tell(true);
                if !stop.load(Relaxed) {
                    save();
                }
            }
        });
        Self { ask, now: None }
    }

    /// Counts these folders. What was asked for before is given up, unless it is the same.
    pub fn want(&mut self, folders: Vec<PathBuf>, anew: bool) {
        if let Some((before, stop)) = &self.now {
            if *before == folders && !anew && Arc::strong_count(stop) > 1 {
                return;
            }
            stop.store(true, Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.now = Some((folders.clone(), stop.clone()));
        _ = self.ask.send((folders, anew, stop));
    }
}

impl Drop for Weigher {
    fn drop(&mut self) {
        if let Some((_, stop)) = &self.now {
            stop.store(true, Relaxed);
        }
    }
}

/// They are there while something is counted, and let everybody else go first.
fn workers() -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    rayon::ThreadPoolBuilder::new().num_threads((cores * 3 / 4).max(2)).thread_name(|i| format!("weigh {i}")).start_handler(|_| super::space::step_back()).build()
}

/// Drives in this computer. To ask others for every file would take ages.
pub fn near(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(p)) = path.components().next() else { return false };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = p.kind() else { return false };
    matches!(unsafe { GetDriveTypeW(super::wide(&format!("{}:\\", letter as char)).ptr()) }, 2 | 3 | 6)
}

fn file() -> Option<PathBuf> {
    Some(crate::keep::local()?.join("sizes.bin"))
}

const MAGIC: &[u8; 8] = b"GSWEIGH1";
const LINE: usize = 41;

fn load() -> Option<HashMap<u64, Weight>> {
    if crate::app::demo() {
        return None;
    }
    read(&std::fs::read(file()?).ok()?)
}

fn read(bytes: &[u8]) -> Option<HashMap<u64, Weight>> {
    let lines = bytes.strip_prefix(MAGIC)?.as_chunks::<LINE>().0;
    let long = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap_or_default());
    let short = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap_or_default());
    Some(lines.iter().map(|l| (long(&l[..8]), Weight { size: long(&l[8..16]), disk: long(&l[16..24]), files: short(&l[24..28]), folders: short(&l[28..32]), when: short(&l[32..36]), took: short(&l[36..40]), part: l[40] != 0, sure: true })).collect())
}

fn write(all: &HashMap<u64, Weight>) -> Vec<u8> {
    let mut lines: Vec<_> = all.iter().filter(|a| a.1.sure).collect();
    // The latest ones, if there are too many.
    lines.sort_unstable_by_key(|a| std::cmp::Reverse(a.1.when));
    let mut out = MAGIC.to_vec();
    for (k, w) in lines.into_iter().take(MOST) {
        out.extend(k.to_le_bytes());
        out.extend(w.size.to_le_bytes());
        out.extend(w.disk.to_le_bytes());
        [w.files, w.folders, w.when, w.took].iter().for_each(|n| out.extend(n.to_le_bytes()));
        out.push(w.part as u8);
    }
    out
}

fn save() {
    let Some(f) = file().filter(|_| !crate::app::demo()) else { return };
    // Other windows may have counted something else.
    let mut all = load().unwrap_or_default();
    all.extend(KNOWN.read().unwrap_or_else(|e| e.into_inner()).iter().filter(|a| a.1.sure).map(|a| (*a.0, *a.1)));
    let bytes = write(&all);
    // Whole or not at all.
    let new = f.with_extension(format!("{}.new", std::process::id()));
    _ = f.parent().map(std::fs::create_dir_all);
    if std::fs::write(&new, bytes).and_then(|_| std::fs::rename(&new, &f)).is_err() {
        _ = std::fs::remove_file(&new);
    }
}

#[cfg(test)]
mod tests {
    use super::super::safe::tests::{Yard, junction};
    use super::*;

    fn weigh(p: &Path, anew: bool) -> Weight {
        count(&workers().unwrap(), p, &Job { stop: &AtomicBool::new(false), anew }, &|| ())
    }

    #[test]
    fn a_folder_weighs_what_is_in_it() {
        let y = Yard::new("weigh");
        for (at, n) in [(r"a\1", 5), (r"a\deep\er\2", 7000), (r"b\3", 1)] {
            y.file(at);
            std::fs::write(y.0.join(at), vec![1u8; n]).unwrap();
        }
        // A way round in a circle is not walked.
        junction(&y.0.join(r"b\round"), &y.0);
        let w = weigh(&y.0, true);
        assert_eq!((w.size, w.files, w.folders, w.part, w.sure), (7006, 3, 4, false, true));
        assert_eq!(known(&y.0.join("A")).map(|w| (w.size, w.files, w.folders)), Some((7005, 2, 2)));
        assert_eq!(known(&y.0.join(r"a\deep\")).map(|w| w.size), Some(7000));
        // It is not counted again right away, only when something changed.
        std::fs::write(y.0.join(r"a\1"), vec![1u8; 10]).unwrap();
        assert_eq!(weigh(&y.0, false).size, 7006);
        stale(&y.0.join("a"));
        assert_eq!((weigh(&y.0, false).size, known(&y.0.join("a")).map(|w| w.size)), (7011, Some(7010)));
    }

    #[test]
    fn sums_outlive_the_program() {
        let w = Weight { size: 5 << 40, disk: 7, files: 3, folders: 2, part: true, sure: true, when: 9, took: 1 };
        let all = HashMap::from([(1, w), (2, Weight { sure: false, ..w })]);
        assert_eq!(read(&write(&all)), Some(HashMap::from([(1, w)])));
        assert_eq!(read(b"something else"), None);
    }

    #[test]
    fn a_path_may_be_written_in_many_ways() {
        let k = |s: &str| key(Path::new(s));
        assert_eq!((k(r"C:\A b"), k(r"C:\")), (k(r"\\?\c:\a B\"), k("c:")));
        assert_ne!(k(r"C:\ab"), k(r"C:\a\b"));
    }

    #[test]
    #[ignore = "reads the names of all files on a drive"]
    fn how_fast() {
        let root = std::env::var("GROUNDSWELL_SCAN").unwrap_or("C:\\".into());
        for anew in [true, true, false] {
            let t = Instant::now();
            let w = weigh(Path::new(&root), anew);
            println!("{} files, {} folders, {}, {:?}, {} sums kept", w.files, w.folders, disk::bytes(w.size), t.elapsed(), KNOWN.read().unwrap().len());
        }
    }
}
