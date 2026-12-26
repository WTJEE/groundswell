//! Copies, moves, renames and deletes files the way the Explorer does it: Windows shows how
//! far it is, asks what to do with files of the same name, and remembers how to undo it.

use super::{Wide, com_shell, thread, wide};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{BOOL, HRESULT, PCWSTR, Ref, Result, implement, s};

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Copies into a folder.
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    /// Each one to a full path of its own.
    MoveEach(Vec<(PathBuf, PathBuf)>),
    /// To the Recycle Bin.
    Recycle(Vec<PathBuf>),
    /// Out of the Recycle Bin again. These are the names the files have in there.
    Restore(Vec<PathBuf>),
    /// For good.
    Erase(Vec<PathBuf>),
    Rename(PathBuf, String),
    NewFolder(PathBuf),
}

/// What happened to one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub from: PathBuf,
    pub to: PathBuf,
    /// It is in the Recycle Bin.
    pub bin: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Done {
    pub changes: Vec<Change>,
    /// What to tell the person, if something went wrong.
    pub trouble: Option<String>,
}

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
struct Sink(Rc<RefCell<Vec<Change>>>);

impl Sink_Impl {
    fn note(&self, from: PathBuf, new: Ref<IShellItem>, done: HRESULT, bin: bool) -> Result<()> {
        // Files that were skipped are no failure, but nothing came of them either.
        if let (true, Some(new)) = (done.is_ok(), new.as_ref()) {
            self.0.borrow_mut().push(Change { from, to: path(new), bin });
        }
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
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, item: Ref<IShellItem>, _: &PCWSTR, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, false)
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(from(item), new, done, false)
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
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
    wide(&p.to_string_lossy().replace('/', "\\"))
}

fn item(p: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(slashed(p).ptr(), None) }
}

/// Many files as one thing for the shell.
pub fn items(paths: &[PathBuf]) -> Result<IShellItemArray> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = paths.iter().map(|p| ILCreateFromPathW(slashed(p).ptr()) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        if ids.is_empty() {
            return Err(HRESULT(0x8007_0002_u32 as i32).into());
        }
        let all = SHCreateShellItemArrayFromIDLists(&ids);
        ids.iter().for_each(|i| ILFree(Some(*i)));
        all
    }
}

/// Asks the Recycle Bin to put files back. It knows where each came from, but only for the
/// items it lists itself, so they have to be found in there.
fn restore(names: &[PathBuf]) -> Result<()> {
    unsafe {
        let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let list: IEnumShellItems = bin.BindToHandler(None, &BHID_EnumItems)?;
        let mut left: HashSet<String> = names.iter().map(|n| n.to_string_lossy().to_lowercase()).collect();
        while !left.is_empty() {
            let mut next = [None];
            _ = list.Next(&mut next, None);
            let Some(item) = next[0].take() else { return Err(HRESULT(0x8007_0002_u32 as i32).into()) };
            if left.remove(&path(&item).to_string_lossy().to_lowercase()) {
                let menu: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
                let call = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, fMask: SEE_MASK_FLAG_NO_UI, lpVerb: s!("undelete"), nShow: SW_SHOWNORMAL.0, ..Default::default() };
                menu.InvokeCommand(&call)?;
            }
        }
        Ok(())
    }
}

/// Does it and waits for the end. `quiet` never shows anything, for tests.
pub fn work(job: &Job, window: isize, quiet: bool) -> Done {
    let changes = Rc::new(RefCell::new(vec![]));
    let run = || -> Result<()> {
        if let Job::Restore(names) = job {
            return restore(names);
        }
        unsafe {
            let all: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            let mut how = FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD;
            if quiet {
                how |= FOF_NO_UI;
            } else {
                how |= FOFX_SHOWELEVATIONPROMPT;
                all.SetOwnerWindow(HWND(window as *mut _))?;
            }
            match job {
                Job::Copy(paths, to) => {
                    // A copy beside the original gets another name.
                    if paths.iter().any(|p| p.parent() == Some(to)) {
                        how |= FOF_RENAMEONCOLLISION;
                    }
                    all.CopyItems(&items(paths)?, &item(to)?)?;
                }
                Job::Move(paths, to) => all.MoveItems(&items(paths)?, &item(to)?)?,
                Job::MoveEach(pairs) => {
                    for (from, to) in pairs {
                        let (Some(folder), Some(name)) = (to.parent(), to.file_name()) else { continue };
                        all.MoveItem(&item(from)?, &item(folder)?, wide(&name.to_string_lossy()).ptr(), None)?;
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
                    all.NewItem(&item(to)?, FILE_ATTRIBUTE_DIRECTORY.0, wide("New folder").ptr(), None, None)?;
                }
                Job::Restore(_) => {}
            }
            all.SetOperationFlags(how)?;
            let sink: IFileOperationProgressSink = Sink(changes.clone()).into();
            let known = all.Advise(&sink)?;
            let done = all.PerformOperations();
            _ = all.Unadvise(known);
            done?;
            // Somebody pressed Cancel, which is no trouble.
            _ = all.GetAnyOperationsAborted().map(BOOL::as_bool);
            Ok(())
        }
    };
    let trouble = run().err().and_then(|e| words(e.code()));
    Done { changes: changes.take(), trouble }
}

/// Does it on a thread of its own, because Windows may ask something and wait.
pub fn start(job: Job, window: isize, quiet: bool, then: impl FnOnce(Done) + Send + 'static) {
    thread("file work", move || {
        com_shell();
        then(work(&job, window, quiet));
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
    use super::*;

    #[test]
    fn names_windows_refuses() {
        for bad in ["", "  ", "a/b", "what?", "end.", "end ", "nul", "Con.txt", "com1"] {
            assert!(bad_name(bad).is_some(), "{bad}");
        }
        for good in ["a", ".git", "console.txt", "com", "com0", "Łódź 2.txt"] {
            assert_eq!(bad_name(good), None, "{good}");
        }
    }

    /// Works in a new folder of its own below GROUNDSWELL_TEST_ROOT and removes it at the end.
    #[test]
    #[ignore = "changes files and puts one into the Recycle Bin for a moment"]
    fn files_go_where_they_should() {
        com_shell();
        let root = PathBuf::from(std::env::var("GROUNDSWELL_TEST_ROOT").expect("a folder for tests").replace('/', "\\")).join(format!("act-{}", std::process::id()));
        let there = root.join("there");
        std::fs::create_dir_all(&there).unwrap();
        let (a, b) = (root.join("a.txt"), root.join("ł b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let ok = |job: Job| {
            let done = work(&job, 0, true);
            assert_eq!(done.trouble, None, "{job:?}");
            done.changes
        };
        let to = |c: &[Change]| c.iter().map(|c| c.to.clone()).collect::<Vec<_>>();

        assert_eq!(to(&ok(Job::Copy(vec![a.clone(), b.clone()], there.clone()))), [there.join("a.txt"), there.join("ł b.txt")]);
        let twin = to(&ok(Job::Copy(vec![a.clone()], root.clone())));
        assert!(twin[0] != a && twin[0].exists() && a.exists());
        let renamed = ok(Job::Rename(b.clone(), "c.txt".into()));
        assert_eq!(renamed, [Change { from: b.clone(), to: root.join("c.txt"), bin: false }]);
        ok(Job::MoveEach(vec![(root.join("c.txt"), b.clone())]));
        assert!(b.exists());
        let folder = to(&ok(Job::NewFolder(root.clone())));
        assert_eq!(folder, [root.join("New folder")]);
        assert_ne!(to(&ok(Job::NewFolder(root.clone()))), folder);
        ok(Job::Move(vec![b.clone()], folder[0].clone()));
        assert!(!b.exists() && folder[0].join("ł b.txt").exists());

        let gone = ok(Job::Recycle(vec![a.clone()]));
        assert!(!a.exists());
        ok(Job::Restore(vec![gone[0].to.clone()]));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
        ok(Job::Erase(vec![a.clone(), there.clone()]));
        assert!(!a.exists() && !there.exists());
        assert!(work(&Job::Erase(vec![a]), 0, true).trouble.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}
