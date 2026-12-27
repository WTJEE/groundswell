//! What can be cleaned: where it is, how much it is, and how it goes.

use super::disk::{self, Entry};
use super::safe::{self, Fence, Rules, Why, known};
use super::{bin, procs};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::Win32::UI::Shell::*;

/// How the things in a folder belong together. What belongs together goes together or not
/// at all, because half of a program's files are worse than none.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct How {
    /// How far below the folder the things are that belong together.
    depth: u8,
    /// One file in use keeps everything it belongs to.
    whole: bool,
    /// Only what nobody has touched for a day.
    old: bool,
    /// Only files whose names begin with one of these.
    names: &'static [&'static str],
}

const EACH: How = How { depth: 1, whole: false, old: false, names: &[] };

/// The files of one program, for example.
#[derive(Clone)]
pub struct Part {
    pub name: String,
    pub roots: Vec<PathBuf>,
    how: How,
    /// Its files stay as long as this program runs.
    user: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Files,
    Bin,
    /// Only Windows itself can clean this.
    Shown,
}

#[derive(Clone)]
pub struct Group {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// What happens when it is gone.
    pub after: &'static str,
    pub symbol: &'static str,
    /// Chosen from the start, because nobody will miss it.
    pub ticked: bool,
    pub kind: Kind,
    /// Where it is, if that is not where everybody would expect it.
    pub place: Option<String>,
    pub parts: Vec<Part>,
}

/// Folders of a browser that only hold copies of what is on the internet. Nothing with
/// cookies, passwords, history or data of pages may ever be added here.
const BROWSER: [&str; 9] = ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "ShaderCache", "GrShaderCache", "GraphiteDawnCache"];
const FIREFOX: [&str; 2] = ["cache2", "startupCache"];

/// The cache folders at the top of `base` and in each of the folders in it.
fn caches(base: &Path, names: &[&str]) -> Vec<PathBuf> {
    let profiles = std::fs::read_dir(base).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| !names.iter().any(|n| p.ends_with(n)));
    [base.to_path_buf()].into_iter().chain(profiles).flat_map(|p| names.iter().map(move |n| p.join(n))).filter(|p| p.is_dir()).collect()
}

fn part(name: &str, roots: Vec<PathBuf>, how: How, user: Option<&'static str>) -> Part {
    Part { name: name.into(), roots, how, user }
}

/// The folder for temporary files, without the line at its end that it often has.
fn temp() -> PathBuf {
    let t = std::env::temp_dir();
    PathBuf::from(t.to_string_lossy().trim_end_matches('\\'))
}

/// Set when the program ends. Nothing new is begun then.
static OVER: AtomicBool = AtomicBool::new(false);
static CLEANING: Mutex<()> = Mutex::new(());

fn halted(stop: &AtomicBool) -> bool {
    stop.load(Relaxed) || OVER.load(Relaxed)
}

/// To be held while something is deleted.
pub fn at_work() -> Option<std::sync::MutexGuard<'static, ()>> {
    CLEANING.lock().ok()
}

/// Waits until what belongs together is gone together. For the end of the program.
pub fn finish() {
    OVER.store(true, Relaxed);
    drop(CLEANING.lock());
}

/// Everything there is to look at, on this computer or in the folder that stands for it.
pub fn groups() -> Vec<Group> {
    let get = |id| known(id).unwrap_or_default();
    let (local, low, home, data, windows) = (get(&FOLDERID_LocalAppData), get(&FOLDERID_LocalAppDataLow), get(&FOLDERID_Profile), get(&FOLDERID_ProgramData), get(&FOLDERID_Windows));
    let at = |base: &Path, below: &str| vec![base.join(below)];
    let moved = |name: &str, usual: PathBuf| std::env::var_os(name).map_or(usual, |p| PathBuf::from(p.to_string_lossy().trim_end_matches('\\')));
    let browsers = [
        ("Google Chrome", r"Google\Chrome\User Data", "chrome.exe"),
        ("Microsoft Edge", r"Microsoft\Edge\User Data", "msedge.exe"),
        ("Brave", r"BraveSoftware\Brave-Browser\User Data", "brave.exe"),
        ("Vivaldi", r"Vivaldi\User Data", "vivaldi.exe"),
        ("Opera", r"Opera Software\Opera Stable", "opera.exe"),
        ("Opera GX", r"Opera Software\Opera GX Stable", "opera.exe"),
    ];
    let browsers = browsers.map(|(name, at, exe)| part(name, caches(&local.join(at), &BROWSER), EACH, Some(exe))).into_iter();
    let browsers = browsers.chain([part("Firefox", caches(&local.join(r"Mozilla\Firefox\Profiles"), &FIREFOX), EACH, Some("firefox.exe"))]).collect();
    let reports = |base: &Path| ["ReportArchive", "ReportQueue"].map(|n| base.join(r"Microsoft\Windows\WER").join(n)).to_vec();
    let whole = How { whole: true, ..EACH };
    let g = |id, name, symbol, ticked, about, after, parts| Group { id, name, about, after, symbol, ticked, kind: Kind::Files, place: None, parts };
    let mut all = vec![
        g("temp", "Temporary files", "clock", true, "Left behind by programs and installers. Only what nobody has touched for a day.", "Programs make new ones when they need them.", vec![part("Temporary files", vec![temp()], How { old: true, ..whole }, None)]),
        g("windows-temp", "Temporary files of Windows", "windows", true, "The same, from Windows and its services.", "Programs make new ones when they need them.", vec![part("Temporary files of Windows", at(&windows, "Temp"), How { old: true, ..whole }, None)]),
        g("reports", "Crash reports", "file", true, "Written when a program crashed, for whoever made it.", "Only needed if you are still looking into a crash.", vec![part("Memory of crashed programs", at(&local, "CrashDumps"), EACH, None), part("Your error reports", reports(&local), EACH, None), part("Error reports of this computer", reports(&data), EACH, None)]),
        g("thumbs", "Previews and icons", "photo", true, "Small pictures of your files, kept by File Explorer.", "They are drawn again when you open a folder.", vec![part("Previews and icons", at(&local, r"Microsoft\Windows\Explorer"), How { names: &["thumbcache_", "iconcache_"], ..EACH }, None)]),
        g("browsers", "Browser caches", "globe", true, "Copies of pages and pictures. Never cookies, history or passwords.", "Pages load a little slower the first time.", browsers),
        g(
            "shaders",
            "Shader caches",
            "chip",
            false,
            "Prepared by games and the graphics driver, so that they run smoothly.",
            "Games may stutter at first, until they have prepared it again.",
            vec![part("Windows", at(&local, "D3DSCache"), whole, None), part("NVIDIA", vec![local.join(r"NVIDIA\DXCache"), local.join(r"NVIDIA\GLCache"), low.join(r"NVIDIA\PerDriverVersion\DXCache")], EACH, None), part("AMD", ["DxCache", "DxcCache", "GLCache", "VkCache"].map(|n| local.join("AMD").join(n)).to_vec(), EACH, None), part("Intel", at(&low, r"Intel\ShaderCache"), EACH, None)],
        ),
        g(
            "tools",
            "Caches of developer tools",
            "text",
            false,
            "Packages that were downloaded once and kept.",
            "They are downloaded again when a project needs them.",
            vec![
                part("npm", at(&local, r"npm-cache\_cacache"), EACH, Some("npm.exe")),
                part("pip", at(&local, r"pip\cache"), EACH, Some("pip.exe")),
                part("cargo", at(&moved("CARGO_HOME", home.join(".cargo")), r"registry\cache"), EACH, Some("cargo.exe")),
                part("NuGet downloads", at(&local, r"NuGet\v3-cache"), EACH, Some("dotnet.exe")),
                part("NuGet packages", vec![moved("NUGET_PACKAGES", home.join(r".nuget\packages"))], How { depth: 2, ..whole }, Some("dotnet.exe")),
                part("Gradle", at(&moved("GRADLE_USER_HOME", home.join(".gradle")), "caches"), How { depth: 0, ..whole }, Some("java.exe")),
            ],
        ),
        Group { kind: Kind::Bin, ..g("bin", "Recycle Bin", "trash", false, "What you deleted and could still get back.", "It cannot be brought back.", vec![part("Recycle Bin", vec![], EACH, None)]) },
        Group { kind: Kind::Shown, ..g("updates", "Left by Windows Update", "download", false, "Installers of updates, and the Windows before the last big one.", "Windows cleans this itself, in its Storage settings.", vec![part("Installers", at(&windows, r"SoftwareDistribution\Download"), EACH, None), part("The Windows before", vec![windows.with_file_name("Windows.old")], EACH, None)]) },
    ];
    // Someone who has temporary files elsewhere may keep other things there, too.
    let really = |p: &Path| std::fs::canonicalize(p).ok();
    if really(&temp()) != really(&local.join("Temp")) {
        (all[0].ticked, all[0].place) = (false, Some(temp().to_string_lossy().to_string()));
    }
    if let Some(only) = safe::only() {
        for g in &mut all {
            for (i, p) in g.parts.iter_mut().enumerate() {
                p.roots = vec![only.join(g.id).join(i.to_string())];
            }
        }
    }
    all
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum State {
    Waiting,
    Looking,
    Ready,
    /// Its program is running.
    Busy,
    Denied,
    /// Someone stopped before all of it was seen.
    Cut,
}

/// What was found of a part, growing while it is looked at.
#[derive(Default)]
pub struct Count {
    size: AtomicU64,
    files: AtomicU64,
    /// In use right now, and so not counted above.
    used: AtomicU64,
    state: AtomicU8,
}

impl Count {
    pub fn of(size: u64, files: u64, state: State) -> Self {
        Self { size: size.into(), files: files.into(), used: 0.into(), state: (state as u8).into() }
    }

    pub fn size(&self) -> u64 {
        self.size.load(Relaxed)
    }

    pub fn files(&self) -> u64 {
        self.files.load(Relaxed)
    }

    pub fn used(&self) -> u64 {
        self.used.load(Relaxed)
    }

    pub fn state(&self) -> State {
        [State::Waiting, State::Looking, State::Ready, State::Busy, State::Denied, State::Cut][self.state.load(Relaxed) as usize]
    }

    fn set(&self, s: State) {
        self.state.store(s as u8, Relaxed);
    }
}

/// One for every part of every group.
pub type Counts = Arc<Vec<Vec<Count>>>;

pub fn counts(of: &[Group]) -> Counts {
    Arc::new(of.iter().map(|g| g.parts.iter().map(|_| Count::default()).collect()).collect())
}

/// A day, in Windows' time.
const DAY: i64 = 24 * 3600 * 10_000_000;

/// Tells `f` everything below a folder, and in which folder it is. Never goes into links. Says
/// whether Windows let us look into every folder.
fn walk(folder: Vec<u16>, stop: &AtomicBool, f: &mut impl FnMut(&[u16], &Entry)) -> Result<bool, u32> {
    let (mut todo, mut room, mut first, mut whole) = (vec![folder], disk::room(), true, true);
    while let Some(at) = todo.pop() {
        if halted(stop) {
            break;
        }
        let read = disk::list(&at, &mut room, |e| {
            f(&at, &e);
            if e.folder && !e.link {
                todo.push(disk::below(&at, e.name));
            }
        });
        whole &= read.is_ok();
        if std::mem::take(&mut first) {
            read?;
        }
    }
    Ok(whole)
}

/// Something that goes as one.
struct Unit {
    path: Vec<u16>,
    folder: bool,
    size: u64,
    newest: i64,
}

fn units(root: &Path, how: How) -> Result<Vec<Unit>, u32> {
    let root = disk::verbatim(root);
    if how.depth == 0 {
        return Ok(vec![Unit { path: root, folder: true, size: 0, newest: 0 }]);
    }
    let (mut out, mut room) = (vec![], disk::room());
    let mut folders = vec![root];
    for level in 1..=how.depth {
        for at in std::mem::take(&mut folders) {
            let read = disk::list(&at, &mut room, |e| {
                let named = how.names.is_empty() || !e.folder && how.names.iter().any(|n| String::from_utf16_lossy(e.name).to_lowercase().starts_with(n));
                if e.link || !named {
                } else if level == how.depth {
                    out.push(Unit { path: disk::below(&at, e.name), folder: e.folder, size: e.size, newest: e.newest });
                } else if e.folder {
                    folders.push(disk::below(&at, e.name));
                }
            });
            if level == 1 {
                read?;
            }
        }
    }
    Ok(out)
}

/// Looks at everything at once and counts.
pub fn look(groups: &[Group], counts: &Counts, stop: &AtomicBool) {
    let (running, rules, only, windows) = (procs::names(), Rules::of_this_computer(), safe::only(), known(&FOLDERID_Windows).map(|w| w.join("Temp")));
    let all: Vec<(&Group, &Part, &Count)> = groups.iter().zip(counts.iter()).flat_map(|(g, c)| g.parts.iter().zip(c).map(move |(p, c)| (g, p, c))).collect();
    all.par_iter().for_each(|(g, p, c)| {
        c.set(State::Looking);
        if g.kind == Kind::Bin && safe::only().is_none() {
            let (size, files) = bin::holds();
            c.size.store(size, Relaxed);
            c.files.store(files, Relaxed);
            return c.set(State::Ready);
        }
        // What will not be cleaned is not promised either.
        let may = |root: &Path| g.kind == Kind::Shown || Fence::new(&rules, root, windows.as_deref(), only.as_deref()).is_ok_and(|_| true);
        let shut = |root: &Path| Fence::new(&rules, root, windows.as_deref(), only.as_deref()).is_err_and(|w| w == Why::Denied);
        let denied = p.roots.iter().any(|root| shut(root) || may(root) && measure(root, p.how, c, stop).is_err_and(|e| e == 5));
        let busy = p.user.is_some_and(|u| running.contains(u));
        c.set(if halted(stop) { State::Cut } else if busy { State::Busy } else if denied && c.files() == 0 { State::Denied } else { State::Ready });
    });
}

fn measure(root: &Path, how: How, c: &Count, stop: &AtomicBool) -> Result<(), u32> {
    let limit = disk::now() - DAY;
    units(root, how)?.par_iter().for_each(|u| {
        if stop.load(Relaxed) {
            return;
        }
        let (mut size, mut files, mut newest) = (if u.folder { 0 } else { u.size }, !u.folder as u64, u.newest);
        // Whatever could be read can go at once. Something with a time has to be complete first.
        let live = u.folder && !how.old;
        if u.folder {
            let whole = walk(u.path.clone(), stop, &mut |_, e| {
                newest = newest.max(e.newest);
                if !e.folder && !e.link {
                    size += e.size;
                    files += 1;
                    if live {
                        c.size.fetch_add(e.size, Relaxed);
                        c.files.fetch_add(1, Relaxed);
                    }
                }
            });
            // It stays when it is cleaned, too: nobody knows what is in the part that is closed.
            if (how.whole || how.old) && whole != Ok(true) {
                if live {
                    c.size.fetch_sub(size, Relaxed);
                    c.files.fetch_sub(files, Relaxed);
                }
                return;
            }
        }
        if live || how.old && newest > limit || halted(stop) {
        } else if !how.names.is_empty() && safe::in_use(&u.path) {
            c.used.fetch_add(size, Relaxed);
        } else {
            c.size.fetch_add(size, Relaxed);
            c.files.fetch_add(files, Relaxed);
        }
    });
    Ok(())
}

/// What became of it, growing while it is cleaned.
#[derive(Default)]
pub struct Done {
    pub freed: AtomicU64,
    pub files: AtomicU64,
    /// How many files stayed, by reason.
    pub stayed: Mutex<BTreeMap<Why, u64>>,
    /// Programs whose files stayed because they were running.
    pub busy: Mutex<Vec<String>>,
}

impl Done {
    fn stay(&self, why: Why, n: u64) {
        // What is not there any more does not have to go.
        if why != Why::Gone && n > 0
            && let Ok(mut s) = self.stayed.lock()
        {
            *s.entry(why).or_default() += n;
        }
    }
}

/// Deletes what is in these parts, each by the place of its group and its own. Checks
/// everything again.
pub fn clean(groups: &[Group], chosen: &[(usize, usize)], done: &Done, stop: &AtomicBool) {
    let _held = at_work();
    let (rules, only, running) = (Rules::of_this_computer(), safe::only(), procs::names());
    let parts = chosen.iter().filter_map(|(g, p)| groups.get(*g).filter(|g| g.kind == Kind::Files || g.kind == Kind::Bin && only.is_some())?.parts.get(*p));
    for p in parts {
        if p.user.is_some_and(|u| running.contains(u)) {
            if p.roots.iter().any(|r| r.is_dir())
                && let Ok(mut b) = done.busy.lock()
            {
                b.push(p.name.clone());
            }
            continue;
        }
        for root in &p.roots {
            sweep(&rules, only.as_deref(), root, p.how, done, stop);
        }
    }
}

fn sweep(rules: &Rules, only: Option<&Path>, root: &Path, how: How, done: &Done, stop: &AtomicBool) {
    let temp = known(&FOLDERID_Windows).map(|w| w.join("Temp"));
    let fence = match Fence::new(rules, root, temp.as_deref(), only) {
        Ok(f) => f,
        Err(why) => return done.stay(why, 1),
    };
    let limit = disk::now() - DAY;
    let Ok(units) = units(root, how) else { return done.stay(Why::Denied, 1) };
    units.par_iter().for_each(|u| {
        if halted(stop) {
            return;
        }
        let (mut files, mut folders, mut newest) = (vec![], vec![], u.newest);
        if u.folder {
            // The folder a group is named after stays.
            if how.depth > 0 {
                folders.push(u.path.clone());
            }
            let read = walk(u.path.clone(), stop, &mut |at, e| {
                newest = newest.max(e.newest);
                match (e.folder, e.link) {
                    (_, true) => {}
                    (true, _) => folders.push(disk::below(at, e.name)),
                    (false, _) => files.push((disk::below(at, e.name), e.size)),
                }
            });
            if read.is_err() || (how.whole || how.old) && read != Ok(true) {
                return done.stay(Why::Denied, files.len().max(1) as u64);
            }
        } else {
            files.push((u.path.clone(), u.size));
        }
        if halted(stop) || how.old && newest > limit {
            return;
        }
        // A running program does not hold its own files open, but Windows knows it uses them.
        let stays = |f: &[u16]| fence.take(f).map(drop).err().or_else(|| safe::in_use(f).then_some(Why::InUse)).filter(|w| *w != Why::Gone);
        if how.whole && let Some(why) = files.iter().find_map(|(f, _)| stays(f)) {
            return done.stay(why, files.len() as u64);
        }
        for (f, size) in &files {
            // What belongs together is not left in pieces by stopping.
            if !how.whole && halted(stop) {
                return;
            }
            match fence.take(f).and_then(|t| t.delete()) {
                Ok(()) => {
                    done.freed.fetch_add(*size, Relaxed);
                    done.files.fetch_add(1, Relaxed);
                }
                Err(why) => done.stay(why, 1),
            }
        }
        // From the inside out. Those with something left in them stay.
        for f in folders.iter().rev() {
            _ = fence.take(f).and_then(|t| t.delete());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::safe::tests::{Yard, junction};
    use super::*;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, SystemTime};
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Storage::FileSystem::*;

    /// Makes something look three days old, folders as well.
    fn age(p: &Path) {
        let t = (disk::now() - 3 * DAY) as u64;
        let t = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let h = disk::open(&disk::verbatim(p), FILE_WRITE_ATTRIBUTES.0, disk::SHARED).unwrap();
        // Windows remembers a fourth time, of the last change of any kind.
        let t = ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64;
        let all = FILE_BASIC_INFO { CreationTime: t, LastAccessTime: t, LastWriteTime: t, ChangeTime: t, FileAttributes: 0 };
        unsafe { SetFileInformationByHandle(h.0, FileBasicInfo, &all as *const _ as *const _, size_of_val(&all) as u32).unwrap() };
    }

    fn run(y: &Yard, root: &Path, how: How) -> (u64, u64, BTreeMap<Why, u64>) {
        let d = Done::default();
        sweep(&Rules::new(&[], &[]), Some(&y.0), root, how, &d, &AtomicBool::new(false));
        (d.freed.load(Relaxed), d.files.load(Relaxed), d.stayed.lock().unwrap().clone())
    }

    fn found(root: &Path, how: How) -> (u64, u64) {
        let c = Count::default();
        measure(root, how, &c, &AtomicBool::new(false)).unwrap();
        (c.size(), c.files())
    }

    #[test]
    fn everything_in_the_folder_goes_but_not_the_folder() {
        let y = Yard::new("each");
        let (a, b, away) = (y.file(r"c\a"), y.file(r"c\d\e\b"), y.file(r"other\x"));
        junction(&y.0.join(r"c\d\way"), &y.0.join("other"));
        let c = y.0.join("c");
        assert_eq!(found(&c, EACH), (2 * 12288, 2));
        assert_eq!(run(&y, &c, EACH), (2 * 12288, 2, BTreeMap::new()));
        assert!(!a.exists() && !b.exists() && c.exists() && away.exists());
        // The way to elsewhere is left where it is, and so is the folder it is in.
        assert!(c.join(r"d\way").exists() && !c.join(r"d\e").exists());
    }

    #[test]
    fn only_what_is_old_all_through_goes() {
        let y = Yard::new("old");
        let how = How { old: true, whole: true, ..EACH };
        for f in [r"t\old.txt", r"t\old\a", r"t\old\b\c", r"t\mixed\a", r"t\mixed\b"] {
            age(&y.file(f));
        }
        let new = y.file(r"t\new.txt");
        let late = y.file(r"t\mixed\late");
        for d in [r"t\old\b", r"t\old", r"t\mixed"] {
            age(&y.0.join(d));
        }
        let t = y.0.join("t");
        assert_eq!(found(&t, how), (3 * 12288, 3));
        assert_eq!(run(&y, &t, how).1, 3);
        assert!(new.exists() && late.exists() && t.join(r"mixed\a").exists());
        assert!(!t.join("old").exists() && !t.join("old.txt").exists());
    }

    #[test]
    fn what_was_just_moved_here_is_not_old() {
        let y = Yard::new("moved");
        let from = y.file(r"else\book.txt");
        age(&from);
        fs::create_dir_all(y.0.join("t")).unwrap();
        let to = y.0.join(r"t\book.txt");
        fs::rename(&from, &to).unwrap();
        // Its own times still say that it is old.
        assert!(fs::metadata(&to).unwrap().modified().unwrap().elapsed().unwrap() > Duration::from_secs(2 * 86400));
        let how = How { old: true, whole: true, ..EACH };
        assert_eq!(found(&y.0.join("t"), how), (0, 0));
        run(&y, &y.0.join("t"), how);
        assert!(to.exists());
    }

    #[test]
    fn one_file_in_use_keeps_what_belongs_to_it() {
        let y = Yard::new("whole");
        let used = y.file(r"p\one\1.0\used");
        y.file(r"p\one\1.0\rest");
        y.file(r"p\one\2.0\a");
        let held = fs::File::open(&used).unwrap();
        let how = How { depth: 2, whole: true, ..EACH };
        let (_, files, stayed) = run(&y, &y.0.join("p"), how);
        assert_eq!((files, stayed), (1, BTreeMap::from([(Why::InUse, 2)])));
        assert!(y.0.join(r"p\one\1.0\rest").exists() && !y.0.join(r"p\one\2.0").exists());
        // Without belonging together, only the one in use stays.
        let (_, files, stayed) = run(&y, &y.0.join("p"), EACH);
        assert_eq!((files, stayed), (1, BTreeMap::from([(Why::InUse, 1)])));
        drop(held);
        assert_eq!(run(&y, &y.0.join("p"), How { depth: 0, ..how }).1, 1);
        assert!(y.0.join("p").exists());
    }

    #[test]
    fn a_running_program_keeps_what_it_unpacked() {
        let y = Yard::new("running");
        let data = y.file(r"t\app\data");
        let exe = y.0.join(r"t\app\wait.exe");
        fs::copy(known(&FOLDERID_System).unwrap().join("ping.exe"), &exe).unwrap();
        let mut child = std::process::Command::new(&exe).creation_flags(0x0800_0000).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (_, files, stayed) = run(&y, &y.0.join("t"), How { whole: true, ..EACH });
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!((files, stayed), (0, BTreeMap::from([(Why::InUse, 2)])));
        assert!(data.exists() && exe.exists());
    }

    #[test]
    fn only_files_with_the_right_names_go() {
        let y = Yard::new("names");
        let how = How { names: &["thumbcache_", "iconcache_"], ..EACH };
        y.file(r"e\thumbcache_96.db");
        y.file(r"e\IconCache_16.db");
        let (other, inside) = (y.file(r"e\settings.db"), y.file(r"e\thumbcache_x\a"));
        assert_eq!(found(&y.0.join("e"), how).1, 2);
        let (_, files, stayed) = run(&y, &y.0.join("e"), how);
        assert_eq!((files, stayed), (2, BTreeMap::new()));
        assert!(other.exists() && inside.exists());
    }

    #[test]
    fn nothing_outside_of_the_folder_for_tests_goes() {
        let y = Yard::new("outside");
        let f = y.file(r"else\a");
        fs::create_dir_all(y.0.join("root")).unwrap();
        let d = Done::default();
        sweep(&Rules::new(&[], &[]), Some(&y.0.join("root")), &y.0.join("else"), EACH, &d, &AtomicBool::new(false));
        assert!(f.exists() && d.files.load(Relaxed) == 0);
        assert_eq!(*d.stayed.lock().unwrap(), BTreeMap::from([(Why::Outside, 1)]));
    }

    #[test]
    fn stopping_stops() {
        let y = Yard::new("stop");
        let f = y.file(r"c\a");
        sweep(&Rules::new(&[], &[]), None, &y.0.join("c"), EACH, &Done::default(), &AtomicBool::new(true));
        assert!(f.exists());
    }

    #[test]
    fn browsers_only_lose_caches() {
        for n in BROWSER.iter().chain(&FIREFOX) {
            assert!(n.to_lowercase().contains("cache"), "{n}");
        }
        let y = Yard::new("browser");
        for f in [r"u\Default\Cache\a", r"u\Default\Cookies", r"u\Default\History", r"u\Default\Login Data", r"u\Default\Local Storage\x", r"u\ShaderCache\a", r"u\Profile 1\Code Cache\a", r"u\Default\Service Worker\CacheStorage\a"] {
            y.file(f);
        }
        let mut found: Vec<_> = caches(&y.0.join("u"), &BROWSER).into_iter().map(|p| p.strip_prefix(&y.0).unwrap().to_string_lossy().to_string()).collect();
        found.sort();
        assert_eq!(found, [r"u\Default\Cache", r"u\Profile 1\Code Cache", r"u\ShaderCache"]);
    }

    #[test]
    fn every_folder_that_is_cleaned_may_be() {
        // Folders that are not here cannot be checked, and are not cleaned either.
        let (rules, temp) = (Rules::of_this_computer(), known(&FOLDERID_Windows).unwrap().join("Temp"));
        for g in groups().iter().filter(|g| g.kind == Kind::Files) {
            for root in g.parts.iter().flat_map(|p| &p.roots).filter(|r| r.is_dir()) {
                let f = Fence::new(&rules, root, Some(&temp), None).err();
                assert!(f.is_none() || f == Some(Why::Link) || f == Some(Why::Denied), "{} {root:?} {f:?}", g.id);
            }
        }
        assert!(groups().iter().filter(|g| g.ticked).all(|g| !["bin", "tools", "shaders", "updates"].contains(&g.id)));
    }

    #[test]
    #[ignore = "looks at the real folders, but only looks"]
    fn how_much() {
        let t = SystemTime::now();
        let g = groups();
        let c = counts(&g);
        look(&g, &c, &AtomicBool::new(false));
        println!("{:?}", t.elapsed().unwrap_or(Duration::ZERO));
        for (g, c) in g.iter().zip(c.iter()) {
            for (p, c) in g.parts.iter().zip(c) {
                println!("{:28} {:10} {:8} files, {:9} in use, {:?}", p.name, disk::bytes(c.size()), c.files(), disk::bytes(c.used()), c.state());
            }
        }
    }
}
