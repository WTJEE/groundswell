//! The Recycle Bin.

use super::safe::{self, Rules, Why};
use super::{com_shell, disk, wide};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Foundation::{E_ABORT, HWND};
use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::*;
use windows::core::{HRESULT, PCWSTR, Ref, Result, implement};

/// How much is in it, and how many things.
pub fn holds() -> (u64, u64) {
    let mut about = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    match unsafe { SHQueryRecycleBinW(None, &mut about) } {
        Ok(()) => (about.i64Size.max(0) as u64, about.i64NumItems.max(0) as u64),
        Err(_) => (0, 0),
    }
}

/// Empties it for good.
pub fn empty() -> std::result::Result<(), Why> {
    // In tests the bin is a folder, and that one is swept like any other.
    if safe::only().is_some() || !safe::allowed() || cfg!(test) {
        return Err(Why::Off);
    }
    com_shell();
    unsafe { SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.map_err(|e| Why::from(&e))
}

/// The most the bin of a drive holds, or nothing if Windows has not said. Zero if that drive
/// has none.
fn most(of: &Path) -> Option<u64> {
    let drive: String = of.to_string_lossy().chars().take(3).collect();
    let mut name = [0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(wide(&drive).ptr(), &mut name) }.ok()?;
    let name = String::from_utf16_lossy(&name);
    let id = &name[name.find('{')?..=name.find('}')?];
    let key = wide(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}"));
    let read = |value: &str| {
        let (mut v, mut n) = (0u32, 4u32);
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key.ptr(), wide(value).ptr(), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)) }.ok().ok().map(|_| v as u64)
    };
    if read("NukeOnDelete") == Some(1) { Some(0) } else { read("MaxCapacity").map(|mb| mb << 20) }
}

/// Watches over Windows while it deletes: what would not end up in the bin stays.
#[implement(IFileOperationProgressSink)]
struct Watch {
    /// Where the bin keeps it.
    kept: Rc<RefCell<Option<PathBuf>>>,
}

impl IFileOperationProgressSink_Impl for Watch_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 { Ok(()) } else { Err(E_ABORT.into()) }
    }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if done.is_ok()
            && let Ok(new) = new.ok()
        {
            unsafe {
                if let Ok(p) = new.GetDisplayName(SIGDN_FILESYSPATH) {
                    *self.kept.borrow_mut() = p.to_string().ok().map(PathBuf::from);
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                }
            }
        }
        Ok(())
    }
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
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

/// Puts a file or a folder of `size` into the bin. Says in words why not.
pub fn put(path: &Path, size: u64, owner: isize) -> std::result::Result<(), String> {
    let only = safe::only();
    let say = |why: Why| match why {
        Why::Protected => "This belongs to Windows, to a program, or is one of your main folders. It stays.".to_string(),
        Why::Link => "This only leads to another place. It stays.".into(),
        Why::Odd => "Its name is unusual, and Windows could take it for another file. Delete it in Explorer.".into(),
        Why::Gone => "It is not there any more.".into(),
        Why::InUse => "Another program is using it.".into(),
        Why::Denied => "This needs administrator rights.".into(),
        why => format!("It could not be deleted: {}.", why.text()),
    };
    let real = Rules::of_this_computer().recyclable(path, only.as_deref()).map_err(say)?;
    if !safe::allowed() {
        return Err(say(Why::Off));
    }
    if let Some(only) = only {
        // Tests have a bin of their own.
        let bin = only.join("recycled");
        let to = bin.join(format!("{}-{}", disk::now(), real.file_name().unwrap_or_default().to_string_lossy()));
        return std::fs::create_dir_all(&bin).and_then(|_| std::fs::rename(&real, to)).map_err(|e| format!("It could not be moved: {e}."));
    }
    match most(&real) {
        Some(0) => return Err("The Recycle Bin is switched off for this drive, so this could not be brought back. Delete it in Explorer if you are sure.".into()),
        Some(n) if size > n => return Err(format!("The Recycle Bin of this drive only holds {}, so this could not be brought back. Delete it in Explorer if you are sure.", disk::bytes(n))),
        _ => {}
    }
    match recycle(&real, owner) {
        Ok(Some(_)) => Ok(()),
        _ if !real.exists() => Ok(()),
        Ok(None) => Err("Windows left it where it is.".into()),
        Err(e) => Err(say(Why::from(&e))),
    }
}

/// Where the bin keeps it now.
fn recycle(path: &Path, owner: isize) -> Result<Option<PathBuf>> {
    com_shell();
    let kept = Rc::new(RefCell::new(None));
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(wide(&path.to_string_lossy()).ptr(), None)?;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        if owner != 0 {
            _ = op.SetOwnerWindow(HWND(owner as *mut _));
        }
        // Should Windows still want to delete it for good, it asks first.
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
        let watch: IFileOperationProgressSink = Watch { kept: kept.clone() }.into();
        op.DeleteItem(&item, &watch)?;
        op.PerformOperations()?;
    }
    Ok(kept.take())
}

#[cfg(test)]
mod tests {
    use super::super::safe::tests::Yard;
    use super::*;

    #[test]
    #[ignore = "puts one small file of its own into the real bin, and takes it out again"]
    fn into_the_bin_and_out_again() {
        let y = Yard::new("bin");
        let f = y.file("groundswell bin test.txt");
        println!("the bin holds {:?}, at most {:?}", holds(), most(&f));
        let kept = recycle(&f, 0).unwrap().expect("not in the bin");
        assert!(!f.exists() && kept.exists() && kept.to_string_lossy().to_lowercase().contains(r"\$recycle.bin\"));
        // Exactly this file and the note about it.
        let name = kept.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("$R") && std::fs::read(&kept).unwrap() == vec![7u8; 10_000]);
        std::fs::rename(&kept, &f).unwrap();
        std::fs::remove_file(kept.with_file_name(name.replacen("$R", "$I", 1))).unwrap();
        assert!(f.exists());
    }

    #[test]
    fn what_matters_is_refused() {
        let windows = safe::known(&FOLDERID_Windows).unwrap();
        assert!(put(&windows, 1, 0).unwrap_err().contains("belongs to Windows"));
        assert!(put(Path::new(r"C:\"), 1, 0).is_err());
        assert_eq!(empty(), Err(Why::Off));
    }
}
