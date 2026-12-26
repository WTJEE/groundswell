//! Files on the clipboard, in the form the Explorer and all other programs know.

use super::wide;
use crate::app::away;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_MOVE};

/// Files that were copied, or cut to be moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Files {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// Size of the head before the names: where they begin, a point, and two switches.
const HEAD: usize = 20;

/// A DROPFILES of Windows: the head, then each name with a zero, then one more zero.
fn pack(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = vec![0; HEAD];
    out[0] = HEAD as u8;
    // The names are in UTF-16.
    out[16] = 1;
    for p in paths {
        out.extend(p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).chain([0]).flat_map(u16::to_le_bytes));
    }
    out.extend([0, 0]);
    out
}

fn unpack(bytes: &[u8]) -> Vec<PathBuf> {
    let number = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (Some(at), Some(wide)) = (number(0), number(16)) else { return vec![] };
    let names = bytes.get(at..).unwrap_or_default();
    let units: Vec<u16> = if wide != 0 { names.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect() } else { names.iter().map(|b| *b as u16).collect() };
    units.split(|c| *c == 0).take_while(|n| !n.is_empty()).map(|n| OsString::from_wide(n).into()).collect()
}

/// The clipboard, open until this is dropped. Another program may hold it for a moment.
struct Open;

impl Open {
    fn now() -> Option<Self> {
        (0..10).find_map(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            unsafe { OpenClipboard(None) }.ok().map(|_| Self)
        })
    }

    fn put(&self, format: u32, bytes: &[u8]) -> windows::core::Result<()> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let to = GlobalLock(h) as *mut u8;
            if to.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            _ = GlobalUnlock(h);
            // From here on it belongs to Windows.
            SetClipboardData(format, Some(HANDLE(h.0))).map(drop)
        }
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let from = GlobalLock(h) as *const u8;
            if from.is_null() {
                return None;
            }
            let out = std::slice::from_raw_parts(from, GlobalSize(h)).to_vec();
            _ = GlobalUnlock(h);
            Some(out)
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { _ = CloseClipboard() };
    }
}

/// Says whether they are to be copied or moved.
fn effect() -> u32 {
    unsafe { RegisterClipboardFormatW(wide("Preferred DropEffect").ptr()) }
}

/// Tests leave the clipboard of the person alone and use this one.
static PRIVATE: Mutex<Option<Files>> = Mutex::new(None);

fn private() -> Option<MutexGuard<'static, Option<Files>>> {
    away().then(|| PRIVATE.lock().unwrap_or_else(|e| e.into_inner()))
}

pub fn set(f: &Files) -> bool {
    if let Some(mut p) = private() {
        *p = Some(f.clone());
        return true;
    }
    let Some(open) = Open::now() else { return false };
    let how = if f.cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
    unsafe { EmptyClipboard() }.and_then(|_| open.put(CF_HDROP.0 as u32, &pack(&f.paths))).and_then(|_| open.put(effect(), &how.0.to_le_bytes())).is_ok()
}

pub fn set_text(text: &str) -> bool {
    if away() {
        return true;
    }
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    Open::now().is_some_and(|open| unsafe { EmptyClipboard() }.and_then(|_| open.put(CF_UNICODETEXT.0 as u32, &bytes)).is_ok())
}

pub fn get() -> Option<Files> {
    if let Some(p) = private() {
        return p.clone();
    }
    let open = Open::now()?;
    let paths = unpack(&open.get(CF_HDROP.0 as u32)?);
    let cut = open.get(effect()).is_some_and(|b| b.first().is_some_and(|b| *b as u32 & DROPEFFECT_MOVE.0 != 0));
    (!paths.is_empty()).then_some(Files { paths, cut })
}

/// Whether there are files to paste. Only looks at a table of Windows and never waits.
pub fn any() -> bool {
    private().is_some_and(|p| p.is_some()) || !away() && unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32) }.is_ok()
}

/// A number that changes with each change of the clipboard.
pub fn number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// After files were moved they cannot be pasted once more.
pub fn clear() {
    if let Some(mut p) = private() {
        *p = None;
        return;
    }
    if let Some(_open) = Open::now() {
        unsafe { _ = EmptyClipboard() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_survive_the_clipboard() {
        let paths = vec![PathBuf::from(r"C:\a b\ł.txt"), PathBuf::from(r"\\server\share\漢.png")];
        let bytes = pack(&paths);
        assert_eq!(&bytes[..HEAD], [20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&bytes[HEAD..HEAD + 6], [b'C', 0, b':', 0, b'\\', 0]);
        assert_eq!(&bytes[bytes.len() - 4..], [0; 4]);
        assert_eq!(unpack(&bytes), paths);
    }

    #[test]
    fn broken_or_old_bytes_do_no_harm() {
        assert!(unpack(&[]).is_empty() && unpack(&[255; 24]).is_empty() && unpack(&pack(&[])).is_empty());
        let mut old = vec![0; HEAD];
        old[0] = HEAD as u8;
        old.extend(b"C:\\a\0C:\\b\0\0rubbish");
        assert_eq!(unpack(&old), [PathBuf::from(r"C:\a"), PathBuf::from(r"C:\b")]);
    }
}
