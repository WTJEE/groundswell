//! Copies, moves, renames and deletes files the way the Explorer does it: Windows shows how
//! far it is, asks what to do with files of the same name, and remembers how to undo it.
//!
//! Nothing here depends on our window, so that closing it stops no copy half way.

use super::folder::{fold, odd, real};
use super::{Wide, com_shell, thread, wide};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, MOVE_FILE_FLAGS, MoveFileExW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::core::{Error, HRESULT, PCWSTR, Ref, Result, implement};

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Copies into a folder.
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    /// Each one back to the full path it had, also out of the Recycle Bin. What is there by
    /// now is never replaced.
    PutBack(Vec<(PathBuf, PathBuf)>),
    /// To the Recycle Bin.
    Recycle(Vec<PathBuf>),
    /// For good.
    Erase(Vec<PathBuf>),
    Rename(PathBuf, String),
    NewFolder(PathBuf),
}

/// What already had the name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Before {
    #[default]
    Nothing,
    /// A file, which was replaced.
    File,
    /// A folder, which now has more in it.
    Folder,
}

/// What happened to one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub from: PathBuf,
    /// Empty if it is gone for good.
    pub to: PathBuf,
    /// It is in the Recycle Bin.
    pub bin: bool,
    pub before: Before,
}

#[derive(Clone, Debug, Default)]
pub struct Done {
    pub changes: Vec<Change>,
    /// What to tell the person, if something went wrong.
    pub trouble: Option<String>,
}

impl Done {
    /// How many things it was for the person: a folder counts once, whatever is in it.
    pub fn count(&self, which: impl Fn(&Change) -> bool) -> usize {
        let all: HashSet<&Path> = self.changes.iter().map(|c| c.from.as_path()).collect();
        self.changes.iter().filter(|c| which(c) && !c.from.ancestors().skip(1).any(|a| all.contains(a))).count()
    }

    /// Only what was not there before, and nothing twice: a new folder stands for all in it.
    pub fn brought(&self) -> Vec<&Change> {
        let new: Vec<&Change> = self.changes.iter().filter(|c| c.before == Before::Nothing && !c.to.as_os_str().is_empty()).collect();
        let all: HashSet<&Path> = new.iter().map(|c| c.to.as_path()).collect();
        new.into_iter().filter(|c| !c.to.ancestors().skip(1).any(|a| all.contains(a))).collect()
    }
}

/// Why something did not work.
pub enum Stop {
    Windows(Error),
    Said(String),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        Self::Windows(e)
    }
}

impl Stop {
    /// In words. Nothing when the person stopped it.
    pub fn say(self) -> Option<String> {
        match self {
            Self::Windows(e) => words(e.code()),
            Self::Said(s) => Some(s),
        }
    }
}

type Tried<T> = std::result::Result<T, Stop>;

fn path(item: &IShellItem) -> PathBuf {
    unsafe {
        let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) else { return PathBuf::new() };
        let out = p.to_hstring().to_os_string().into();
        CoTaskMemFree(Some(p.0 as *const _));
        out
    }
}

/// Hears from Windows about each file.
#[implement(IFileOperationProgressSink)]
struct Sink {
    changes: Rc<RefCell<Vec<Change>>>,
    failed: Rc<Cell<Option<HRESULT>>>,
    /// What had the name of something new, just before that came. Windows says the same about
    /// a new folder and about one that was there and only got more files.
    before: RefCell<HashMap<String, Before>>,
    /// Whether deleting is what was asked for, and not a part of moving to another drive.
    deletes: bool,
}

impl Sink_Impl {
    fn comes(&self, item: Ref<IShellItem>, folder: Option<PathBuf>, name: &PCWSTR) -> Result<()> {
        let from = from(item);
        // Without a new name it keeps the one it has.
        let new = if name.is_null() { None } else { Some(PathBuf::from(unsafe { name.to_hstring() }.to_os_string())) };
        let name = new.filter(|n| !n.as_os_str().is_empty()).or_else(|| from.file_name().map(PathBuf::from));
        let (Some(folder), Some(name)) = (folder.or_else(|| from.parent().map(PathBuf::from)), name) else { return Ok(()) };
        let to = folder.join(name);
        // Another way to write the same name is no other file.
        if let Some(there) = std::fs::symlink_metadata(real(&to)).ok().filter(|_| fold(&to) != fold(&from)) {
            self.before.borrow_mut().insert(fold(&to), if there.is_dir() { Before::Folder } else { Before::File });
        }
        Ok(())
    }

    fn note(&self, from: PathBuf, new: Ref<IShellItem>, done: HRESULT, bin: bool) -> Result<()> {
        if done.is_err() {
            self.failed.set(self.failed.get().or(Some(done)));
        } else if let Some(new) = new.as_ref() {
            let to = path(new);
            let before = self.before.borrow().get(&fold(&to)).copied().unwrap_or_default();
            self.changes.borrow_mut().push(Change { from, to, bin, before });
        } else if bin && self.deletes {
            self.changes.borrow_mut().push(Change { from, ..Default::default() });
        }
        // Files that were skipped are no failure, but nothing came of them either.
        Ok(())
    }
}

fn from(item: Ref<IShellItem>) -> PathBuf {
    item.as_ref().map(path).unwrap_or_default()
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, item: Ref<IShellItem>, name: &PCWSTR) -> Result<()> {
        self.comes(item, None, name)
    }
    fn PostRenameItem(&self, _: u32, item: Ref<IShellItem>, _: &PCWSTR, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, false)
    }
    fn PreMoveItem(&self, _: u32, item: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR) -> Result<()> {
        self.comes(item, to.as_ref().map(path), name)
    }
    fn PostMoveItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, false)
    }
    fn PreCopyItem(&self, _: u32, item: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR) -> Result<()> {
        self.comes(item, to.as_ref().map(path), name)
    }
    fn PostCopyItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, false)
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, item: Ref<IShellItem>, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, true)
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(PathBuf::new(), new, done, false)
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

/// The shell only knows paths with backslashes.
fn slashed(p: &Path) -> Wide {
    Wide(p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).chain([0]).collect())
}

fn short(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into()
}

/// Why nothing can be done with one of these. For Windows "notes." is another way to write
/// "notes", which may well be another file.
pub fn refused<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Option<String> {
    let p = paths.into_iter().find(|p| odd(p))?;
    Some(format!("Windows would take “{}” for another file, because of the dot or space at the end. Nothing was done.", short(p)))
}

fn gone(p: &Path) -> Stop {
    Stop::Said(format!("“{}” is no longer there. Nothing was done.", short(p)))
}

/// Whether the shell means the file that was asked for.
fn is_it(asked: &Path, got: &Path) -> bool {
    asked.file_name().is_none_or(|n| got.file_name().is_some_and(|g| fold(Path::new(g)) == fold(Path::new(n))))
}

/// A folder to put something into.
fn place(p: &Path) -> Tried<IShellItem> {
    if let Some(why) = refused([&p.to_path_buf()]) {
        return Err(Stop::Said(why));
    }
    Ok(unsafe { SHCreateItemFromParsingName(slashed(p).ptr(), None) }?)
}

/// Something to be changed: exactly this one, or nothing.
fn item(p: &Path) -> Tried<IShellItem> {
    let i = place(p)?;
    if is_it(p, &path(&i)) { Ok(i) } else { Err(gone(p)) }
}

struct Ids(Vec<*const ITEMIDLIST>);

impl Drop for Ids {
    fn drop(&mut self) {
        self.0.iter().for_each(|i| unsafe { ILFree(Some(*i)) });
    }
}

/// Many files as one thing for the shell. All of them, or an error.
pub fn items(paths: &[PathBuf]) -> Tried<IShellItemArray> {
    if let Some(why) = refused(paths) {
        return Err(Stop::Said(why));
    }
    let mut ids = Ids(Vec::with_capacity(paths.len()));
    let mut name = vec![0u16; 1 << 15];
    for p in paths {
        let id = unsafe { ILCreateFromPathW(slashed(p).ptr()) } as *const ITEMIDLIST;
        if id.is_null() {
            return Err(gone(p));
        }
        ids.0.push(id);
        let known = unsafe { SHGetPathFromIDListEx(id, &mut name, GPFIDL_DEFAULT) }.as_bool();
        let end = name.iter().position(|c| *c == 0).unwrap_or(0);
        if !known || !is_it(p, Path::new(&String::from_utf16_lossy(&name[..end]))) {
            return Err(gone(p));
        }
    }
    Ok(unsafe { SHCreateShellItemArrayFromIDLists(&ids.0) }?)
}

/// The record the Recycle Bin keeps beside a file in it.
fn record(p: &Path) -> Option<PathBuf> {
    let name = p.file_name()?.to_str()?.strip_prefix("$R")?;
    p.ancestors().any(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("$Recycle.Bin"))).then(|| p.with_file_name(format!("$I{name}")))
}

/// Out of the Recycle Bin again. The bin is on the same drive, so that this is no more than a
/// new name. Unlike the bin itself, this neither asks nor replaces anything.
fn restore(from: &Path, to: &Path) -> Result<()> {
    unsafe { MoveFileExW(slashed(&real(from)).ptr(), slashed(&real(to)).ptr(), MOVE_FILE_FLAGS(0)) }?;
    if let Some(r) = record(from) {
        _ = std::fs::remove_file(r);
    }
    Ok(())
}

/// Does it and waits for the end. `quiet` never shows anything, for tests.
pub fn work(job: &Job, quiet: bool) -> Done {
    let changes = Rc::new(RefCell::new(vec![]));
    let failed = Rc::new(Cell::new(None));
    // What could not go back, because its name is taken.
    let mut taken: Vec<PathBuf> = vec![];
    let mut run = || -> Tried<()> {
        unsafe {
            let all: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            let mut how = FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD;
            how |= if quiet { FOF_NO_UI } else { FOFX_SHOWELEVATIONPROMPT };
            match job {
                Job::Copy(paths, to) => {
                    // A copy beside the original gets another name.
                    if paths.iter().any(|p| p.parent().is_some_and(|p| fold(p) == fold(to))) {
                        how |= FOF_RENAMEONCOLLISION;
                    }
                    all.CopyItems(&items(paths)?, &place(to)?)?;
                }
                Job::Move(paths, to) => all.MoveItems(&items(paths)?, &place(to)?)?,
                Job::PutBack(pairs) => {
                    let mut waits = false;
                    // Somebody may take a name between the look and the move.
                    how |= FOF_RENAMEONCOLLISION;
                    for (from, to) in pairs {
                        let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else { continue };
                        let same = fold(from) == fold(to);
                        if !same && std::fs::symlink_metadata(real(to)).is_ok() {
                            taken.push(to.clone());
                            continue;
                        }
                        // It may have gone together with the last thing in it.
                        std::fs::create_dir_all(real(folder)).map_err(|e| Stop::Windows(e.into()))?;
                        if record(from).is_some() {
                            restore(from, to)?;
                            changes.borrow_mut().push(Change { from: from.clone(), to: to.clone(), ..Default::default() });
                            continue;
                        }
                        if same {
                            // It would be in its own way.
                            how &= !FOF_RENAMEONCOLLISION;
                        }
                        all.MoveItem(&item(from)?, &place(folder)?, wide(&name.to_string_lossy()).ptr(), None)?;
                        waits = true;
                    }
                    if !waits {
                        return Ok(());
                    }
                }
                Job::Recycle(paths) => {
                    // Windows still asks before it destroys what does not fit into the bin.
                    how |= FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING;
                    all.DeleteItems(&items(paths)?)?;
                }
                Job::Erase(paths) => {
                    how |= FOF_NOCONFIRMATION;
                    all.DeleteItems(&items(paths)?)?;
                }
                Job::Rename(path, name) => all.RenameItem(&item(path)?, wide(name).ptr(), None)?,
                Job::NewFolder(to) => {
                    how |= FOF_RENAMEONCOLLISION;
                    all.NewItem(&place(to)?, FILE_ATTRIBUTE_DIRECTORY.0, wide("New folder").ptr(), None, None)?;
                }
            }
            all.SetOperationFlags(how)?;
            let deletes = matches!(job, Job::Recycle(_) | Job::Erase(_));
            let sink: IFileOperationProgressSink = Sink { changes: changes.clone(), failed: failed.clone(), before: RefCell::default(), deletes }.into();
            let known = all.Advise(&sink)?;
            let done = all.PerformOperations();
            _ = all.Unadvise(known);
            Ok(done?)
        }
    };
    let trouble = run().err().map_or_else(|| failed.get().and_then(words), Stop::say);
    let taken = taken.first().map(|p| {
        let more = if taken.len() > 1 { format!(" and {} more", taken.len() - 1) } else { String::new() };
        format!("“{}”{more} could not go back, because there is something with this name by now.", short(p))
    });
    Done { changes: changes.take(), trouble: trouble.or(taken) }
}

/// How many jobs are running, and who waits for the last one to end.
static JOBS: Mutex<(usize, Vec<async_channel::Sender<()>>)> = Mutex::new((0, vec![]));

fn jobs() -> MutexGuard<'static, (usize, Vec<async_channel::Sender<()>>)> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counts as a running job until it is dropped.
struct Busy;

impl Busy {
    fn new() -> Self {
        jobs().0 += 1;
        Self
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut j = jobs();
        j.0 -= 1;
        if j.0 == 0 {
            j.1.drain(..).for_each(|w| _ = w.try_send(()));
        }
    }
}

/// Hears once when no job is running, perhaps at once.
pub fn rested() -> async_channel::Receiver<()> {
    let (tell, told) = async_channel::bounded(1);
    let mut j = jobs();
    if j.0 == 0 {
        _ = tell.try_send(());
    } else {
        j.1.push(tell);
    }
    told
}

/// Does it on a thread of its own, because Windows may ask something and wait.
pub fn start(job: Job, quiet: bool, then: impl FnOnce(Done) + Send + 'static) {
    let busy = Busy::new();
    thread("file work", move || {
        com_shell();
        then(work(&job, quiet));
        drop(busy);
    });
}

/// What went wrong, in words. Nothing when the person stopped it.
fn words(code: HRESULT) -> Option<String> {
    let code = code.0 as u32;
    Some(match code {
        0x8027_0000 | 0x8007_04C7 | 0x8000_4004 => return None,
        0x8007_0002 | 0x8007_0003 => "It is no longer there.".into(),
        0x8007_0005 | 0x8027_0002 | 0x8027_0021..=0x8027_0024 => "Windows does not allow it.".into(),
        0x8007_0020 | 0x8027_0026 | 0x8027_0027 => "Another program is using it.".into(),
        0x8007_0070 | 0x8027_0010 => "There is not enough room on the drive.".into(),
        0x8007_0050 | 0x8007_00B7 => "There is already something with this name.".into(),
        0x8007_007B => "Windows does not allow this name.".into(),
        _ => format!("It did not work. Windows says 0x{code:08X}."),
    })
}

/// Why a name cannot be given to a file.
pub fn bad_name(name: &str) -> Option<&'static str> {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let device = matches!(&stem[..], "CON" | "PRN" | "AUX" | "NUL") || ["COM", "LPT"].iter().any(|d| stem.strip_prefix(d).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0"));
    match name {
        _ if name.trim().is_empty() => Some("A name is needed."),
        _ if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || name.chars().any(char::is_control) => Some("A name cannot contain < > : \" / \\ | ? *"),
        _ if name.ends_with(['.', ' ']) => Some("A name cannot end with a dot or a space."),
        _ if device => Some("Windows keeps this name for itself."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Before, Busy, Change, Job, Path, PathBuf, bad_name, com_shell, items, real, record, refused, rested, work};

    #[test]
    fn names_windows_refuses() {
        for bad in ["", "  ", "a/b", "what?", "end.", "end ", "nul", "Con.txt", "com1"] {
            assert!(bad_name(bad).is_some(), "{bad}");
        }
        for good in ["a", ".git", "console.txt", "com", "com0", "Łódź 2.txt"] {
            assert_eq!(bad_name(good), None, "{good}");
        }
    }

    #[test]
    fn names_that_mean_another_file_are_refused() {
        let p = |s: &str| [PathBuf::from(s)];
        assert!(refused(&p(r"C:\a\notes.")).is_some() && refused(&p(r"C:\a \notes")).is_some());
        assert!(refused(&p(r"C:\a.b\.git")).is_none() && refused(&p(r"C:\")).is_none());
        assert_eq!(record(Path::new(r"C:\$RECYCLE.BIN\S-1\$RAB.txt")), Some(r"C:\$RECYCLE.BIN\S-1\$IAB.txt".into()));
        assert_eq!(record(Path::new(r"C:\a\$RAB.txt")), None);
    }

    #[test]
    fn the_end_waits_for_the_last_job() {
        let (a, b) = (Busy::new(), Busy::new());
        let told = rested();
        drop(a);
        assert!(told.try_recv().is_err());
        drop(b);
        assert!(told.try_recv().is_ok() && rested().try_recv().is_ok());
    }

    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            com_shell();
            let root = PathBuf::from(std::env::var("GROUNDSWELL_TEST_ROOT").expect("a folder for tests").replace('/', "\\")).join(format!("{name}-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(real(&p), text).unwrap();
            p
        }

        /// All files in here with what is in them, and all empty folders.
        fn all(&self) -> Vec<String> {
            fn walk(root: &Path, p: &Path, out: &mut Vec<String>) {
                let inside: Vec<_> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect();
                if inside.is_empty() {
                    out.push(p.strip_prefix(root).unwrap().display().to_string());
                }
                for f in inside {
                    if f.is_dir() { walk(root, &f, out) } else { out.push(format!("{}={}", f.strip_prefix(root).unwrap().display(), std::fs::read_to_string(&f).unwrap())) }
                }
            }
            let mut out = vec![];
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(real(&self.0));
        }
    }

    fn ok(job: Job) -> Vec<Change> {
        let done = work(&job, true);
        assert_eq!(done.trouble, None, "{job:?}");
        done.changes
    }

    /// These work in a new folder of their own below GROUNDSWELL_TEST_ROOT and remove it at the end.
    #[test]
    #[ignore = "changes files"]
    fn files_go_where_they_should() {
        let r = Root::new("act");
        let (root, there) = (r.0.clone(), r.0.join("there"));
        let (a, b) = (r.write("a.txt", "a"), r.write("ł b.txt", "b"));
        std::fs::create_dir(&there).unwrap();
        let to = |c: &[Change]| c.iter().map(|c| c.to.clone()).collect::<Vec<_>>();

        assert_eq!(to(&ok(Job::Copy(vec![a.clone(), b.clone()], there.clone()))), [there.join("a.txt"), there.join("ł b.txt")]);
        let twin = to(&ok(Job::Copy(vec![a.clone()], root.clone())));
        assert!(twin[0] != a && twin[0].exists() && a.exists());
        let renamed = ok(Job::Rename(b.clone(), "c.txt".into()));
        assert_eq!(renamed, [Change { from: b.clone(), to: root.join("c.txt"), ..Default::default() }]);
        ok(Job::PutBack(vec![(root.join("c.txt"), b.clone())]));
        assert!(b.exists());
        // Only another way to write it.
        let big = ok(Job::Rename(a.clone(), "A.txt".into()));
        assert_eq!((&big[0].to, big[0].before), (&root.join("A.txt"), Before::Nothing));
        ok(Job::PutBack(vec![(root.join("A.txt"), a.clone())]));
        assert!(std::fs::read_dir(&root).unwrap().any(|f| f.unwrap().file_name() == "a.txt"));
        let folder = to(&ok(Job::NewFolder(root.clone())));
        assert_eq!(folder, [root.join("New folder")]);
        assert_ne!(to(&ok(Job::NewFolder(root.clone()))), folder);
        ok(Job::Move(vec![b.clone()], folder[0].clone()));
        assert!(!b.exists() && folder[0].join("ł b.txt").exists());
        let erased = work(&Job::Erase(vec![a.clone(), there.clone()]), true);
        assert_eq!((erased.trouble.is_none(), erased.count(|c| c.to.as_os_str().is_empty())), (true, 2));
        assert!(!a.exists() && !there.exists());
        assert!(work(&Job::Erase(vec![a]), true).trouble.is_some());
    }

    #[test]
    #[ignore = "changes files"]
    fn what_was_there_before_is_not_ours() {
        for copy in [true, false] {
            let r = Root::new(if copy { "merge-copy" } else { "merge-move" });
            for (f, t) in [("src/f/new", "n"), ("src/f/same", "2"), ("src/f/sub/x", "x"), ("src/f/only/o", "o"), ("dst/f/old", "old"), ("dst/f/same", "1"), ("dst/f/sub/older", "os")] {
                r.write(f, t);
            }
            let (paths, to) = (vec![r.0.join("src").join("f")], r.0.join("dst"));
            let done = work(&if copy { Job::Copy(paths, to) } else { Job::Move(paths, to) }, true);
            assert_eq!((&done.trouble, done.count(|_| true)), (&None, 1));
            let f = r.0.join("dst").join("f");
            let mut brought: Vec<_> = done.brought().iter().map(|c| c.to.strip_prefix(&f).unwrap().display().to_string()).collect();
            brought.sort();
            assert_eq!(brought, ["new", "only", r"sub\x"]);
            assert_eq!(done.changes.iter().filter(|c| c.before == Before::File).count(), 1);
            if !copy {
                ok(Job::PutBack(done.brought().iter().map(|c| (c.to.clone(), c.from.clone())).collect()));
                assert_eq!(r.all(), [r"dst\f\old=old", r"dst\f\same=2", r"dst\f\sub\older=os", r"src\f\new=n", r"src\f\only\o=o", r"src\f\sub\x=x"]);
            }
        }
    }

    #[test]
    #[ignore = "changes files"]
    fn a_dot_at_the_end_is_another_file() {
        let r = Root::new("dots");
        let (plain, dot) = (r.write("notes", "plain"), r.write("notes.", "dot"));
        for job in [Job::Erase(vec![dot.clone()]), Job::Recycle(vec![plain.clone(), dot.clone()]), Job::Rename(dot.clone(), "b".into()), Job::Move(vec![dot.clone()], r.0.clone()), Job::Copy(vec![dot], r.0.clone())] {
            let done = work(&job, true);
            assert!(done.trouble.is_some_and(|t| t.contains("notes.")) && done.changes.is_empty(), "{job:?}");
        }
        // One that is not there stops all.
        let gone = work(&Job::Erase(vec![plain, r.0.join("nowhere")]), true);
        assert!(gone.trouble.is_some_and(|t| t.contains("nowhere")));
        assert!(items(&[r.0.join("nowhere")]).is_err());
        assert_eq!(std::fs::read_dir(&r.0).unwrap().count(), 2);
    }

    #[test]
    #[ignore = "puts files into the Recycle Bin for a moment"]
    fn what_comes_back_replaces_nothing() {
        let r = Root::new("bin");
        let (a, d) = (r.write("a.txt", "old"), r.write("d/e.txt", "e"));
        let d = d.parent().unwrap().to_path_buf();
        let done = work(&Job::Recycle(vec![a.clone(), d.clone()]), true);
        assert_eq!((done.count(|c| c.bin), done.changes.len()), (2, 2));
        let back = |done: &super::Done| Job::PutBack(done.changes.iter().map(|c| (c.to.clone(), c.from.clone())).collect());
        r.write("a.txt", "newer");
        let half = work(&back(&done), true);
        assert!(half.trouble.is_some_and(|t| t.contains("a.txt")));
        assert_eq!((half.changes.len(), r.all()), (1, vec!["a.txt=newer".to_string(), r"d\e.txt=e".into()]));
        let bin = done.changes.iter().find(|c| c.from == a).unwrap().to.clone();
        assert!(bin.exists() && record(&bin).unwrap().exists());
        std::fs::remove_file(&a).unwrap();
        ok(Job::PutBack(vec![(bin.clone(), a.clone())]));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "old");
        assert!(!bin.exists() && !record(&bin).unwrap().exists());
    }
}
