//! Drags files out of a window into any other program, the way the Explorer does.

use super::wide;
use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;

/// What Windows itself passes on for these files: their paths, and a picture for the pointer.
pub fn data(files: &[PathBuf]) -> windows::core::Result<IDataObject> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(wide(&f.to_string_lossy().replace('/', "\\")).ptr()) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        let made = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject));
        ids.iter().for_each(|i| ILFree(Some(*i)));
        made
    }
}

/// Drags until the button is released. Says whether another program took the files. With
/// `keep` they can only be copied, never moved away.
///
/// Windows runs its own message loop in here. So this must not be called while GPUI is busy
/// with an event: use `cx.spawn(async move |_, _| drag::out(…))`.
pub fn out(from: isize, files: &[PathBuf], keep: bool) -> bool {
    let effects = if keep { DROPEFFECT_COPY } else { DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0) };
    match data(files).and_then(|d| unsafe { SHDoDragDrop(Some(HWND(from as *mut _)), &d, None, effects) }) {
        Ok(done) => done.0 != 0,
        Err(e) => {
            eprintln!("Dragging failed: {e}");
            false
        }
    }
}
