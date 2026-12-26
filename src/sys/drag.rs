//! Drags files out of a window into any other program, the way the Explorer does.

use super::wide;
use std::cell::RefCell;
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_RBUTTON, VK_SHIFT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, KillTimer, SM_SWAPBUTTON, SetTimer};

/// What Windows itself passes on for these files: their paths, and a picture for the pointer.
pub fn data(files: &[PathBuf]) -> windows::core::Result<IDataObject> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(wide(&f.to_string_lossy().replace('/', "\\")).ptr()) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        let made = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject));
        ids.iter().for_each(|i| ILFree(Some(*i)));
        made
    }
}

/// The first time Windows takes ten times as long, because it loads much of the shell. That is
/// better done before anyone drags, and on a thread that has time.
pub fn warm(file: &std::path::Path) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| _ = data(&[file.into()]));
}

/// Drags until the button is released. Says whether another program took the files. With
/// `keep` they can only be copied, never moved away.
///
/// Windows runs its own message loop in here. So this must not be called while GPUI is busy
/// with an event: use `begin`, or at least `cx.spawn(async move |_, _| drag::out(…))`.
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

type Job = Box<dyn FnOnce()>;

thread_local! {
    static NEXT: RefCell<Option<Job>> = const { RefCell::new(None) };
}

unsafe extern "system" fn go(_: HWND, _: u32, id: usize, _: u32) {
    unsafe { _ = KillTimer(None, id) };
    let job = NEXT.take();
    if let Some(job) = job {
        job();
    }
}

/// Like `out`, but straight from the message loop of the thread. Inside one of GPUI's tasks
/// all its others would wait until the button is released, and the bar would stand still.
pub fn begin(from: isize, files: Vec<PathBuf>, keep: bool) -> async_channel::Receiver<bool> {
    let (tell, told) = async_channel::bounded(1);
    NEXT.set(Some(Box::new(move || {
        // Whoever let go already would drop the files on whatever happens to be there.
        let done = held() && out(from, &files, keep);
        _ = tell.try_send(done);
    })));
    if unsafe { SetTimer(None, 0, 0, Some(go)) } == 0 {
        NEXT.set(None);
    }
    told
}

/// Where the pointer is now, in pixels of a window.
pub fn pointer(on: isize) -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        _ = GetCursorPos(&mut p);
        _ = ScreenToClient(HWND(on as *mut _), &mut p);
    }
    (p.x, p.y)
}

/// Whether the main button of the mouse is down at this moment.
pub fn held() -> bool {
    unsafe {
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(button.0 as i32) < 0
    }
}

/// Whether Ctrl and Shift are down at this moment, whoever has the keyboard.
pub fn keys() -> (bool, bool) {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) < 0 };
    (down(VK_CONTROL), down(VK_SHIFT))
}

/// Something that was pressed and may be dragged away. A hand that shakes while it clicks
/// must not drag anything.
#[derive(Clone, Debug)]
pub struct Pull<T>(Option<((f32, f32), T)>);

impl<T> Default for Pull<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Pull<T> {
    const FAR: f32 = 5.0;

    pub fn down(&mut self, at: (f32, f32), what: T) {
        self.0 = Some((at, what));
    }

    pub fn up(&mut self) {
        self.0 = None;
    }

    /// The pointer moved. Hands out what is dragged, once, when it is far enough.
    pub fn moved(&mut self, to: (f32, f32), pressed: bool) -> Option<T> {
        if !pressed {
            // The button came up where nobody saw it.
            self.0 = None;
        }
        self.0.take_if(|(from, _)| (to.0 - from.0).hypot(to.1 - from.1) >= Self::FAR).map(|p| p.1)
    }
}

#[cfg(test)]
mod tests {
    use super::{Pull, begin, data};
    use std::path::PathBuf;
    use std::time::Instant;
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    /// The paths another program gets out of what is dragged.
    fn paths(files: &[PathBuf]) -> Vec<PathBuf> {
        let what = data(files).unwrap();
        let ask = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        unsafe {
            let mut got = what.GetData(&ask).unwrap();
            let drop = HDROP(got.u.hGlobal.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            let out = (0..n).map(|i| {
                let mut name = [0u16; 1024];
                let n = DragQueryFileW(drop, i, Some(&mut name));
                PathBuf::from(String::from_utf16_lossy(&name[..n as usize]))
            });
            let out = out.collect();
            ReleaseStgMedium(&mut got);
            out
        }
    }

    #[test]
    fn other_programs_get_the_right_files() {
        crate::sys::com_shell();
        let dir = std::env::temp_dir().join(format!("groundswell-drag-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        // The long name of the folder, as Windows gives it back.
        let dir = PathBuf::from(dir.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
        let files = ["Screenshot 2026-05-14 16-29-07.png", "Żółw & co.png"].map(|n| dir.join(n));
        files.iter().for_each(|f| std::fs::write(f, b"x").unwrap());
        for _ in 0..3 {
            let t = Instant::now();
            data(&files[..1]).unwrap();
            println!("made in {:?}", t.elapsed());
        }
        assert_eq!(paths(&files[..1]), files[..1]);
        assert_eq!(paths(&files), files);
        files.iter().for_each(|f| std::fs::remove_file(f).unwrap());
        // Nothing to drag is an error, not a drag with nothing in it.
        assert!(data(&files[..1]).is_err());
        std::fs::remove_dir(&dir).unwrap();
    }

    /// Nobody holds this file, and even if someone holds the mouse right now there is no such file.
    #[test]
    fn a_drag_that_came_too_late_ends_at_once() {
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};
        crate::sys::com_shell();
        let told = begin(0, vec![PathBuf::from(r"C:\nothing\here.png")], true);
        assert!(told.try_recv().is_err());
        let mut m = MSG::default();
        unsafe {
            _ = GetMessageW(&mut m, None, 0, 0);
            DispatchMessageW(&m);
        }
        assert_eq!(told.try_recv(), Ok(false));
    }

    #[test]
    fn a_shaking_hand_drags_nothing() {
        let mut p = Pull::default();
        assert_eq!(p.moved((90., 90.), true), None);
        p.down((10., 10.), "shot");
        assert_eq!(p.moved((13., 13.), true), None);
        assert_eq!(p.moved((13., 14.), true), Some("shot"));
        // Only once.
        assert_eq!(p.moved((90., 90.), true), None);
        p.down((10., 10.), "shot");
        assert_eq!(p.moved((90., 90.), false), None);
        assert_eq!(p.moved((95., 95.), true), None);
        p.down((10., 10.), "shot");
        p.up();
        assert_eq!(p.moved((95., 95.), true), None);
    }
}
