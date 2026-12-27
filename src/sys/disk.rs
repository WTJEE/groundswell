//! Reads folders as fast as Windows gives them away, without ever following a link.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

/// An open file or folder. Closes itself.
pub struct Held(pub HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// The path exactly as written: Windows changes nothing about it and it may be of any length.
pub fn verbatim(path: &Path) -> Vec<u16> {
    let plain: Vec<u16> = path.as_os_str().encode_wide().collect();
    let start: Vec<u16> = r"\\?\".encode_utf16().collect();
    if plain.starts_with(&start) { plain.into_iter().chain([0]).collect() } else { start.into_iter().chain(plain).chain([0]).collect() }
}

/// Opens a file, a folder or the link itself, never what a link points to.
pub fn open(path: &[u16], access: u32, share: FILE_SHARE_MODE) -> windows::core::Result<Held> {
    debug_assert_eq!(path.last(), Some(&0));
    unsafe { CreateFileW(PCWSTR(path.as_ptr()), access, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, None) }.map(Held)
}

pub const SHARED: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0);

/// One line of a folder.
pub struct Entry<'a> {
    pub name: &'a [u16],
    /// What it takes on the disk, not what it would hold.
    pub size: u64,
    /// What it holds.
    pub long: u64,
    pub folder: bool,
    /// A link, a junction or a mounted drive: something that leads elsewhere.
    pub link: bool,
    pub hidden: bool,
    /// Only looking inside would fetch it from the cloud.
    pub cloud: bool,
    /// The same for all names of one file.
    pub id: u64,
    /// When it was made, changed, moved or renamed, whichever is the latest, in Windows' time.
    pub newest: i64,
}

/// Room for the answers of Windows, to be used again and again.
pub type Room = Vec<u64>;

pub fn room() -> Room {
    vec![0; 8 * 1024]
}

/// Tells `f` everything that is in a folder. The number of the error if it cannot be read.
pub fn list(path: &[u16], room: &mut Room, mut f: impl FnMut(Entry)) -> Result<(), u32> {
    let code = |e: windows::core::Error| (e.code().0 & 0xFFFF) as u32;
    let held = open(path, FILE_LIST_DIRECTORY.0, SHARED).map_err(code)?;
    loop {
        let read = unsafe { GetFileInformationByHandleEx(held.0, FileIdBothDirectoryInfo, room.as_mut_ptr() as *mut c_void, (room.len() * 8) as u32) };
        match read.map_err(code) {
            // No more files.
            Err(18) => return Ok(()),
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        let mut at = room.as_ptr() as *const u8;
        loop {
            // Windows keeps every entry aligned and inside of the buffer.
            let (e, name) = unsafe {
                let e = &*(at as *const FILE_ID_BOTH_DIR_INFO);
                let name = at.add(std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName)) as *const u16;
                (e, std::slice::from_raw_parts(name, e.FileNameLength as usize / 2))
            };
            if name != [46] && name != [46, 46] {
                let has = |a: FILE_FLAGS_AND_ATTRIBUTES| e.FileAttributes & a.0 != 0;
                f(Entry {
                    name,
                    size: e.AllocationSize.max(0) as u64,
                    long: e.EndOfFile.max(0) as u64,
                    folder: has(FILE_ATTRIBUTE_DIRECTORY),
                    // For links the size of the extended attributes is the kind of link. One bit says that it stands for something else.
                    link: has(FILE_ATTRIBUTE_REPARSE_POINT) && e.EaSize & 0x2000_0000 != 0,
                    hidden: has(FILE_ATTRIBUTE_HIDDEN),
                    cloud: has(FILE_ATTRIBUTE_RECALL_ON_OPEN) || has(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) || has(FILE_ATTRIBUTE_OFFLINE),
                    id: e.FileId as u64,
                    newest: e.CreationTime.max(e.LastWriteTime).max(e.ChangeTime),
                });
            }
            if e.NextEntryOffset == 0 {
                break;
            }
            at = unsafe { at.add(e.NextEntryOffset as usize) };
        }
    }
}

/// Now, in Windows' time: tenths of a microsecond since 1601.
pub fn now() -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

/// The path below a folder, still ending with nothing.
pub fn below(folder: &[u16], name: &[u16]) -> Vec<u16> {
    let folder = folder.strip_suffix(&[0]).unwrap_or(folder);
    let mut out = Vec::with_capacity(folder.len() + name.len() + 2);
    out.extend_from_slice(folder);
    if folder.last() != Some(&92) {
        out.push(92);
    }
    out.extend_from_slice(name);
    out.push(0);
    out
}

/// A path for people and for other parts of Windows.
pub fn plain(path: &[u16]) -> String {
    let s = String::from_utf16_lossy(path.strip_suffix(&[0]).unwrap_or(path));
    s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
}

/// Sizes as people read them.
pub fn bytes(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, "B");
    for u in ["KB", "MB", "GB", "TB"] {
        if v < 999.5 {
            break;
        }
        v /= 1024.;
        unit = u;
    }
    match unit {
        "B" if n == 0 => "0".into(),
        "B" | "KB" => format!("{v:.0} {unit}"),
        "MB" if v >= 10. => format!("{v:.0} MB"),
        _ if v >= 99.95 => format!("{v:.0} {unit}"),
        _ => format!("{v:.1} {unit}"),
    }
}

/// 12345 as 12,345.
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_well() {
        let of = [0, 900, 1024, 5 << 20, 700 << 20, 1023 << 20, 3 << 30, 535 << 30].map(bytes);
        assert_eq!(of, ["0", "900 B", "1 KB", "5.0 MB", "700 MB", "1.0 GB", "3.0 GB", "535 GB"]);
        assert_eq!([7, 1234, 1234567].map(count), ["7", "1,234", "1,234,567"]);
    }
}
