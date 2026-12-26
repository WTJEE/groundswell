//! Notices what is copied. It stays in memory only, and what a program marks as secret,
//! such as a password, is left alone.

use super::{Event, Tx, thread, wide};
use std::cell::RefCell;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

thread_local! {
    static TELL: RefCell<Option<Tx>> = const { RefCell::new(None) };
}

unsafe fn data<T: Copy>(format: u32, limit: usize) -> Option<Vec<T>> {
    unsafe {
        let h = HGLOBAL(GetClipboardData(format).ok()?.0);
        let p = GlobalLock(h) as *const T;
        if p.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(p, (GlobalSize(h) / size_of::<T>()).min(limit)).to_vec();
        _ = GlobalUnlock(h);
        Some(out)
    }
}

fn read(hwnd: HWND) -> Option<String> {
    unsafe {
        let format = |name: &str| RegisterClipboardFormatW(wide(name).ptr());
        let has = |f| IsClipboardFormatAvailable(f).is_ok();
        if has(format("ExcludeClipboardContentFromMonitorProcessing")) || has(format("Clipboard Viewer Ignore")) || !has(CF_UNICODETEXT.0 as u32) {
            return None;
        }
        OpenClipboard(Some(hwnd)).ok()?;
        let history = format("CanIncludeInClipboardHistory");
        let secret = has(history) && data::<u32>(history, 1).is_some_and(|v| v.first() == Some(&0));
        let text = if secret { None } else { data::<u16>(CF_UNICODETEXT.0 as u32, 100_000) };
        _ = CloseClipboard();
        let text = text?;
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        Some(String::from_utf16_lossy(&text[..end])).filter(|t| !t.trim().is_empty())
    }
}

unsafe extern "system" fn proc(hwnd: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_CLIPBOARDUPDATE {
        if let Some(text) = read(hwnd) {
            TELL.with_borrow(|t| t.as_ref().map(|t| t.send_blocking(Event::Copied(text))));
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, m, w, l) }
}

pub fn start(tx: Tx) {
    thread("clipboard", move || unsafe {
        TELL.set(Some(tx));
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("GroundswellClipboard"), ..Default::default() };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), class.lpszClassName, None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None) else { return };
        _ = AddClipboardFormatListener(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}
