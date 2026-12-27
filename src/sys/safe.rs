//! What may be deleted and what never. Every deletion of the Cleaner goes through here.
//!
//! A path is only text, and what it leads to can change between looking and deleting. So the
//! thing itself is opened first, Windows is asked where it really is, that place is checked,
//! and then exactly this open thing is deleted.

use super::disk::{self, Held};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;
use windows::core::GUID;

/// Why something stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Why {
    InUse,
    Denied,
    Link,
    /// Not where it should be.
    Outside,
    /// Windows, programs, or one of the folders everything of a person is in.
    Protected,
    /// A path that other parts of Windows could read differently.
    Odd,
    Gone,
    /// Deleting is switched off in this run.
    Off,
    Other(u32),
}

impl Why {
    pub fn text(self) -> String {
        match self {
            Self::InUse => "in use".into(),
            Self::Denied => "need administrator rights".into(),
            Self::Link => "lead somewhere else".into(),
            Self::Outside => "lie outside of the folder".into(),
            Self::Protected => "are protected".into(),
            Self::Odd => "have an unusual name".into(),
            Self::Gone => "were gone already".into(),
            Self::Off => "left alone, this is a test run".into(),
            Self::Other(n) => format!("refused by Windows ({n})"),
        }
    }

    pub fn from(e: &windows::core::Error) -> Self {
        let n = e.code().0 as u32;
        let n = if n >> 16 == 0x8007 { n & 0xFFFF } else { n };
        match WIN32_ERROR(n) {
            ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_USER_MAPPED_FILE | ERROR_DELETE_PENDING => Self::InUse,
            ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD => Self::Denied,
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Self::Gone,
            ERROR_INVALID_NAME | ERROR_BAD_PATHNAME => Self::Odd,
            _ => Self::Other(n),
        }
    }
}

/// Whether a path names one place on a drive of this computer and nothing else. No way back
/// up, no other computer, no names that change when Windows tidies them.
pub fn plain(path: &Path) -> Result<(), Why> {
    let s = path.to_str().ok_or(Why::Odd)?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
        return Err(Why::Odd);
    }
    let odd = |part: &str| part.is_empty() || part.ends_with(['.', ' ']) || part.starts_with(' ') || part.contains(|c: char| c.is_control() || "/:*?\"<>|".contains(c));
    let rest = &s[3..];
    if !rest.is_empty() && rest.split('\\').any(odd) { Err(Why::Odd) } else { Ok(()) }
}

/// Where something open really is, with long names and as it is written on the disk.
fn place(held: &Held) -> Result<String, Why> {
    let mut buffer = vec![0u16; 1024];
    loop {
        let n = unsafe { GetFinalPathNameByHandleW(held.0, &mut buffer, FILE_NAME_NORMALIZED) } as usize;
        if n == 0 {
            return Err(Why::from(&windows::core::Error::from_thread()));
        }
        if n < buffer.len() {
            let s = String::from_utf16(&buffer[..n]).map_err(|_| Why::Odd)?;
            let s = s.strip_prefix(r"\\?\").ok_or(Why::Outside)?;
            // Other computers are never cleaned.
            return if s.as_bytes().get(1) == Some(&b':') { Ok(s.to_string()) } else { Err(Why::Outside) };
        }
        buffer.resize(n + 1, 0);
    }
}

/// Whether it is a link itself.
fn leads_away(held: &Held) -> Result<bool, Why> {
    let mut about = FILE_ATTRIBUTE_TAG_INFO::default();
    unsafe { GetFileInformationByHandleEx(held.0, FileAttributeTagInfo, &mut about as *mut _ as *mut c_void, size_of_val(&about) as u32) }.map_err(|e| Why::from(&e))?;
    Ok(about.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0)
}

const LOOK: u32 = FILE_READ_ATTRIBUTES.0;

/// Where a path really leads, if it is no link itself.
fn real(path: &Path) -> Result<String, Why> {
    let held = disk::open(&disk::verbatim(path), LOOK, disk::SHARED).map_err(|e| Why::from(&e))?;
    if leads_away(&held)? { Err(Why::Link) } else { place(&held) }
}

/// Whether `path` is `folder` or in it. Both as Windows writes them.
fn within(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('\\');
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// Folders that are never deleted, on every computer.
pub struct Rules {
    /// Nothing in these is touched.
    sealed: Vec<String>,
    /// These stay, and so does everything they are in. What is in them may go.
    kept: Vec<String>,
}

pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

impl Rules {
    pub fn new(sealed: &[PathBuf], kept: &[PathBuf]) -> Self {
        // Both as it is called and where it really is.
        let all = |of: &[PathBuf]| {
            let mut out: Vec<String> = of.iter().flat_map(|p| [Some(p.to_string_lossy().trim_end_matches('\\').to_lowercase()), real(p).ok().map(|r| r.to_lowercase())]).flatten().filter(|p| !p.is_empty()).collect();
            out.sort();
            out.dedup();
            out
        };
        Self { sealed: all(sealed), kept: all(kept) }
    }

    pub fn of_this_computer() -> Self {
        let sealed = [&FOLDERID_Windows, &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramFilesCommon, &FOLDERID_UserProgramFiles];
        let kept = [
            &FOLDERID_Profile, &FOLDERID_UserProfiles, &FOLDERID_Public, &FOLDERID_ProgramData, &FOLDERID_Desktop, &FOLDERID_PublicDesktop, &FOLDERID_Documents, &FOLDERID_PublicDocuments, &FOLDERID_Downloads,
            &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos, &FOLDERID_SavedGames, &FOLDERID_Contacts, &FOLDERID_Favorites, &FOLDERID_Links, &FOLDERID_OneDrive, &FOLDERID_LocalAppData, &FOLDERID_LocalAppDataLow,
            &FOLDERID_RoamingAppData, &FOLDERID_StartMenu, &FOLDERID_CommonStartMenu, &FOLDERID_Startup, &FOLDERID_CommonStartup, &FOLDERID_Fonts,
        ];
        let find = |ids: &[&GUID]| ids.iter().filter_map(|id| known(id)).collect::<Vec<_>>();
        let mut kept = find(&kept);
        for (base, names) in [(&FOLDERID_LocalAppData, &["Microsoft", "Packages", "Programs"][..]), (&FOLDERID_RoamingAppData, &["Microsoft"]), (&FOLDERID_ProgramData, &["Microsoft", "Package Cache"])] {
            kept.extend(known(base).into_iter().flat_map(|b| names.iter().map(move |n| b.join(n))));
        }
        Self::new(&find(&sealed), &kept)
    }

    /// `place` as Windows writes it, such as `C:\Users\Public`.
    fn check(&self, place: &str) -> Result<(), Why> {
        let low = place.trim_end_matches('\\').to_lowercase();
        // A whole drive, and what Windows keeps at the top of every drive.
        let Some((_, rest)) = low.split_once('\\') else { return Err(Why::Protected) };
        let top = rest.split('\\').next().unwrap_or_default();
        let system = ["windows", "windows.old", "program files", "program files (x86)", "system volume information", "$recycle.bin", "$winreagent", "$sysreset", "recovery", "boot", "efi", "bootmgr", "pagefile.sys", "hiberfil.sys", "swapfile.sys", "dumpstack.log.tmp", "config.msi"];
        if system.contains(&top) || self.sealed.iter().any(|s| within(&low, s) || within(s, &low)) || self.kept.iter().any(|k| within(k, &low)) {
            return Err(Why::Protected);
        }
        Ok(())
    }

    /// Whether this may go to the Recycle Bin, and where it really is.
    pub fn recyclable(&self, path: &Path, only: Option<&Path>) -> Result<PathBuf, Why> {
        plain(path)?;
        let place = real(path)?;
        plain(Path::new(&place))?;
        self.check(&place)?;
        if let Some(only) = only {
            let only = real(only)?;
            if place == only || !within(&place, &only) {
                return Err(Why::Outside);
            }
        }
        Ok(place.into())
    }
}

/// A folder whose contents may be deleted, and nothing else.
pub struct Fence {
    /// Where it really is.
    root: String,
}

impl Fence {
    /// `temp` is the folder for temporary files of Windows itself, the only place in a sealed
    /// folder that may be emptied. `only` is the folder all of this must stay in, for tests.
    pub fn new(rules: &Rules, root: &Path, temp: Option<&Path>, only: Option<&Path>) -> Result<Self, Why> {
        plain(root)?;
        let place = real(root)?;
        if temp.and_then(|t| real(t).ok()).as_ref() != Some(&place) {
            rules.check(&place)?;
        }
        if let Some(only) = only {
            let only = real(only)?;
            if place == only || !within(&place, &only) {
                return Err(Why::Outside);
            }
        }
        Ok(Self { root: place })
    }

    /// Whether something lies in the folder, and is not the folder.
    fn holds(&self, place: &str) -> bool {
        place != self.root && within(place, &self.root)
    }

    /// Opens something for nobody but us and checks where it is.
    pub fn take(&self, path: &[u16]) -> Result<Taken, Why> {
        plain(Path::new(&disk::plain(path)))?;
        // Without sharing this fails as soon as anyone else has it open.
        let held = patiently(|| disk::open(path, DELETE.0 | LOOK, FILE_SHARE_MODE(0)).map_err(|e| Why::from(&e)), |r| matches!(r, Err(Why::InUse)))?;
        if leads_away(&held)? {
            return Err(Why::Link);
        }
        if self.holds(&place(&held)?) { Ok(Taken(held)) } else { Err(Why::Outside) }
    }
}

/// Something open that was checked and may go.
pub struct Taken(Held);

impl Taken {
    /// Deletes it. A folder only goes when it is empty.
    pub fn delete(self) -> Result<(), Why> {
        // Tests that run on someone's computer without a folder of their own delete nothing.
        if !allowed() {
            return Err(Why::Off);
        }
        let how = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_INFO_EX_FLAGS(FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_FORCE_IMAGE_SECTION_CHECK.0 | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0) };
        let done = unsafe { SetFileInformationByHandle(self.0.0, FileDispositionInfoEx, &how as *const _ as *const c_void, size_of_val(&how) as u32) };
        done.or_else(|e| {
            // Drives that are not NTFS only know the old way.
            if !matches!(Why::from(&e), Why::Other(_)) {
                return Err(e);
            }
            let how = FILE_DISPOSITION_INFO { DeleteFile: true };
            unsafe { SetFileInformationByHandle(self.0.0, FileDispositionInfo, &how as *const _ as *const c_void, size_of_val(&how) as u32) }
        })
        .map_err(|e| Why::from(&e))
    }
}

/// The folder that stands for the whole computer in tests.
pub fn only() -> Option<PathBuf> {
    std::env::var_os("GROUNDSWELL_CLEAN_ROOT").map(PathBuf::from)
}

/// Whether anything may be deleted in this run at all.
pub fn allowed() -> bool {
    cfg!(test) || only().is_some() || !crate::app::away() && !crate::app::demo()
}

/// Asks again when something seems to be in use. The virus scanner of Windows looks into a file
/// at the moment it is opened, which was measured to take about 16 ms, and that is no use of it.
fn patiently<T>(ask: impl Fn() -> T, used: impl Fn(&T) -> bool) -> T {
    let mut r = ask();
    for wait in [15, 40] {
        if !used(&r) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(wait));
        r = ask();
    }
    r
}

/// Whether any other program has a file open. Asking this disturbs nobody.
pub fn in_use(path: &[u16]) -> bool {
    patiently(|| used_now(path), |used| *used)
}

fn used_now(path: &[u16]) -> bool {
    windows::core::link!("ntdll.dll" "system" fn NtQueryInformationFile(file: HANDLE, status: *mut [usize; 2], out: *mut c_void, size: u32, class: i32) -> NTSTATUS);
    const PROCESS_IDS_USING_FILE: i32 = 47;
    let Ok(held) = disk::open(path, LOOK, disk::SHARED) else { return true };
    let (mut status, mut ids) = ([0usize; 2], [0usize; 64]);
    let r = unsafe { NtQueryInformationFile(held.0, &mut status, ids.as_mut_ptr() as *mut c_void, size_of_val(&ids) as u32, PROCESS_IDS_USING_FILE) };
    let me = std::process::id() as usize;
    // More users than there is room for are users, too.
    r != STATUS_SUCCESS && r != STATUS_INVALID_PARAMETER && r != STATUS_NOT_SUPPORTED || r == STATUS_SUCCESS && ids[1..].iter().take(ids[0] & 0xFFFF_FFFF).any(|id| *id != me)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;

    /// An empty folder of our own, gone at the end.
    pub struct Yard(pub PathBuf);

    impl Yard {
        pub fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("groundswell-test-{}-{name}", std::process::id()));
            _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(fs::canonicalize(&p).unwrap().to_string_lossy().trim_start_matches(r"\\?\").into())
        }

        pub fn file(&self, at: &str) -> PathBuf {
            let p = self.0.join(at);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, vec![7u8; 10_000]).unwrap();
            p
        }
    }

    impl Drop for Yard {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn junction(at: &Path, to: &Path) {
        let done = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
        assert!(done.status.success());
    }

    fn none() -> Rules {
        Rules::new(&[], &[])
    }

    fn take(f: &Fence, p: &Path) -> Result<(), Why> {
        f.take(&disk::verbatim(p)).map(drop)
    }

    #[test]
    fn only_plain_paths_count() {
        for good in [r"C:\a", r"C:\a b\c.txt", r"\\?\C:\a", r"d:\Łódź\x", r"C:\"] {
            assert_eq!(plain(Path::new(good)), Ok(()), "{good}");
        }
        for bad in [r"C:\a\..\b", r"C:\a\.\b", r"C:\a\", r"C:\a\\b", r"C:a", r"a\b", r"\a", "", r"\\server\share\a", r"\\?\UNC\server\share", r"\\.\C:\a", r"C:\a.", r"C:\a ", r"C:\a.\b", r"C:\a \b", r"C:\ a", "C:/a", r"C:\a/../b", r"C:\a:stream", r"C:\a*", r"\\?\GLOBALROOT\Device"] {
            assert_eq!(plain(Path::new(bad)), Err(Why::Odd), "{bad}");
        }
    }

    #[test]
    fn a_name_that_only_begins_alike_is_elsewhere() {
        assert!(within(r"C:\a\b", r"C:\a") && within(r"C:\a", r"C:\a") && within(r"C:\a", r"C:\"));
        assert!(!within(r"C:\ab", r"C:\a") && !within(r"C:\", r"C:\a"));
    }

    #[test]
    fn what_matters_is_never_a_target() {
        let r = Rules::new(&[r"C:\Windows".into(), r"D:\Apps".into()], &[r"C:\Users\me\Documents".into(), r"C:\Users\me".into()]);
        for no in [r"C:\", r"D:\", "C:", r"C:\Windows", r"c:\WINDOWS\Temp", r"C:\windows\system32\x.dll", r"C:\Users", r"C:\USERS\Me", r"C:\Users\me\documents", r"D:\apps\x", r"E:\Windows\x", r"E:\Program Files\x", r"E:\$Recycle.Bin\x", r"C:\pagefile.sys"] {
            assert_eq!(r.check(no), Err(Why::Protected), "{no}");
        }
        for yes in [r"C:\Users\me\Documents\old", r"C:\Users\me\x", r"C:\Windows2", r"D:\Applications", r"C:\Users\me2"] {
            assert_eq!(r.check(yes), Ok(()), "{yes}");
        }
    }

    #[test]
    fn this_computer_is_protected() {
        let r = Rules::of_this_computer();
        for id in [&FOLDERID_Windows, &FOLDERID_System, &FOLDERID_ProgramFiles, &FOLDERID_ProgramData, &FOLDERID_Profile, &FOLDERID_UserProfiles, &FOLDERID_Documents, &FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_LocalAppData, &FOLDERID_RoamingAppData] {
            let p = known(id).unwrap();
            assert_eq!(r.check(&p.to_string_lossy()), Err(Why::Protected), "{p:?}");
            assert!(Fence::new(&r, &p, None, None).is_err(), "{p:?}");
            assert!(r.recyclable(&p, None).is_err(), "{p:?}");
        }
        // Someone may have set the folder for temporary files to anything.
        assert!(Fence::new(&r, Path::new(r"C:\"), None, None).is_err());
    }

    #[test]
    fn a_fence_holds_what_is_in_it() {
        let y = Yard::new("fence");
        let (inside, outside) = (y.file(r"in\deep\a.txt"), y.file(r"in2\b.txt"));
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        assert_eq!(take(&f, &inside), Ok(()));
        assert_eq!(take(&f, &y.0.join("in")), Err(Why::Outside));
        assert_eq!(take(&f, &outside), Err(Why::Outside));
        assert_eq!(take(&f, &y.0.join(r"in\..\in2\b.txt")), Err(Why::Odd));
        assert_eq!(take(&f, &y.0.join(r"in\deep\none.txt")), Err(Why::Gone));
        // Another way to write the same place is the same place.
        let loud = PathBuf::from(inside.to_string_lossy().to_uppercase());
        assert_eq!(take(&f, &loud), Ok(()));
        let loud = Fence::new(&none(), Path::new(&y.0.join("IN").to_string_lossy().to_uppercase()), None, None).unwrap();
        assert_eq!(take(&loud, &inside), Ok(()));
    }

    #[test]
    fn a_fence_stays_in_the_folder_for_tests() {
        let y = Yard::new("only");
        y.file(r"yes\a\x");
        y.file(r"no\x");
        let only = y.0.join("yes");
        assert!(Fence::new(&none(), &only.join("a"), None, Some(&only)).is_ok());
        assert_eq!(Fence::new(&none(), &y.0.join("no"), None, Some(&only)).err(), Some(Why::Outside));
        assert_eq!(Fence::new(&none(), &only, None, Some(&only)).err(), Some(Why::Outside));
        assert_eq!(none().recyclable(&y.0.join(r"no\x"), Some(&only)), Err(Why::Outside));
        assert!(none().recyclable(&only.join(r"a\x"), Some(&only)).is_ok());
    }

    #[test]
    fn links_lead_nowhere() {
        let y = Yard::new("links");
        let (secret, _) = (y.file(r"secret\s.txt"), y.file(r"in\a.txt"));
        junction(&y.0.join(r"in\way"), &y.0.join("secret"));
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        // The junction itself stays, and what is behind it is elsewhere.
        assert_eq!(take(&f, &y.0.join(r"in\way")), Err(Why::Link));
        assert_eq!(take(&f, &y.0.join(r"in\way\s.txt")), Err(Why::Outside));
        assert_eq!(Fence::new(&none(), &y.0.join(r"in\way"), None, None).err(), Some(Why::Link));
        assert_eq!(none().recyclable(&y.0.join(r"in\way"), None), Err(Why::Link));
        // A protected folder is protected through every way that leads to it.
        let r = Rules::new(&[y.0.join("secret")], &[]);
        assert_eq!(r.recyclable(&y.0.join(r"in\way\s.txt"), None), Err(Why::Protected));
        // Links to files need a right that not everyone has.
        if std::os::windows::fs::symlink_file(&secret, y.0.join(r"in\file")).is_ok() {
            assert_eq!(take(&f, &y.0.join(r"in\file")), Err(Why::Link));
        }
        assert!(secret.exists());
    }

    #[test]
    fn a_junction_put_there_later_is_noticed() {
        let y = Yard::new("swap");
        y.file(r"in\sub\a.txt");
        let other = y.file(r"other\a.txt");
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        fs::remove_dir_all(y.0.join(r"in\sub")).unwrap();
        junction(&y.0.join(r"in\sub"), &y.0.join("other"));
        assert_eq!(take(&f, &y.0.join(r"in\sub\a.txt")), Err(Why::Outside));
        assert!(other.exists());
    }

    #[test]
    fn short_names_are_seen_through() {
        let y = Yard::new("short");
        let a = y.file(r"a long folder name\a.txt");
        let short = |p: &Path| {
            let mut b = [0u16; 512];
            let n = unsafe { GetShortPathNameW(super::super::wide(&p.to_string_lossy()).ptr(), Some(&mut b)) };
            PathBuf::from(String::from_utf16_lossy(&b[..n as usize]))
        };
        let s = short(&a);
        // Some drives have no short names.
        if s == a {
            return;
        }
        let r = Rules::new(&[y.0.join("a long folder name")], &[]);
        assert_eq!(r.recyclable(&s, None), Err(Why::Protected));
        let f = Fence::new(&none(), s.parent().unwrap(), None, None).unwrap();
        assert_eq!(take(&f, &a), Ok(()));
    }

    #[test]
    fn dots_and_spaces_at_the_end_are_left_alone() {
        let y = Yard::new("dots");
        y.file(r"in\name");
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        for name in ["name.", "name ", "name. ."] {
            let odd = disk::below(&disk::verbatim(&y.0.join("in")), &name.encode_utf16().collect::<Vec<_>>());
            unsafe {
                let h = CreateFileW(windows::core::PCWSTR(odd.as_ptr()), FILE_GENERIC_WRITE.0, FILE_SHARE_MODE(0), None, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, None).unwrap();
                _ = CloseHandle(h);
            }
            assert_eq!(f.take(&odd).map(drop), Err(Why::Odd));
            unsafe { DeleteFileW(windows::core::PCWSTR(odd.as_ptr())).unwrap() };
        }
        assert!(y.0.join(r"in\name").exists());
    }

    #[test]
    fn open_files_are_never_forced() {
        let y = Yard::new("open");
        let a = y.file(r"in\a.txt");
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        let path = disk::verbatim(&a);
        // Even when whoever uses it would allow that.
        let theirs = disk::open(&path, FILE_GENERIC_READ.0, disk::SHARED).unwrap();
        assert_eq!(f.take(&path).map(drop), Err(Why::InUse));
        drop(theirs);
        assert!(!in_use(&path));
        f.take(&path).unwrap().delete().unwrap();
        assert!(!a.exists());
        // A folder with something in it stays.
        y.file(r"in\full\x");
        assert!(f.take(&disk::verbatim(&y.0.join(r"in\full"))).unwrap().delete().is_err());
        assert!(y.0.join(r"in\full\x").exists());
    }

    #[test]
    fn files_that_only_allow_reading_go_as_well() {
        let y = Yard::new("readonly");
        let a = y.file(r"in\a.txt");
        let mut p = fs::metadata(&a).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&a, p).unwrap();
        let f = Fence::new(&none(), &y.0.join("in"), None, None).unwrap();
        f.take(&disk::verbatim(&a)).unwrap().delete().unwrap();
        assert!(!a.exists());
    }
}
