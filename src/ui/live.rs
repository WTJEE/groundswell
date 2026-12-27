//! Live pictures of other windows, and windows of ours that are ready before they are seen.

use super::*;
use crate::sys::apps::Win;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow};
use windows::core::BOOL;

/// A live picture of another window. Windows draws it on top of ours, so it knows nothing of
/// what we draw around it and has to be told how strong it is.
pub struct Thumb {
    id: isize,
    /// How large the window was when it was looked at last.
    full: Cell<(i32, i32)>,
    /// Where it is drawn now, in pixels, and how strong.
    at: Cell<([i32; 4], u8)>,
}

impl Thumb {
    /// Nothing if Windows has no picture, as of a window that has been minimized all along.
    fn new(on: HWND, of: isize) -> Option<Rc<Self>> {
        let id = unsafe { DwmRegisterThumbnail(on, HWND(of as *mut c_void)) }.ok()?;
        let t = Self { id, full: Cell::default(), at: Cell::default() };
        t.changed();
        (t.full.get().1 >= 60).then(|| Rc::new(t))
    }

    /// Looks at the size of the window. Says whether it is another one now.
    fn changed(&self) -> bool {
        let now = unsafe { DwmQueryThumbnailSourceSize(self.id) }.map_or(self.full.get(), |s: SIZE| (s.cx, s.cy));
        self.full.replace(now) != now
    }

    /// Width for one of height.
    pub fn shape(&self) -> f32 {
        let (w, h) = self.full.get();
        w.max(1) as f32 / h.max(1) as f32
    }

    /// Fits it into the middle of an area, keeping its shape.
    pub fn place(&self, b: Bounds<Pixels>, scale: f32, strength: f32) {
        let at = (fit([b.origin.x, b.origin.y, b.size.width, b.size.height].map(|v| f32::from(v) * scale), self.full.get()), (strength.clamp(0., 1.) * 255.).round() as u8);
        if self.at.replace(at) == at {
            return;
        }
        let ([l, t, r, b], opacity) = at;
        let how = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: l, top: t, right: r, bottom: b },
            opacity,
            fVisible: (opacity > 0).into(),
            ..Default::default()
        };
        unsafe { _ = DwmUpdateThumbnailProperties(self.id, &how) };
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        unsafe { _ = DwmUnregisterThumbnail(self.id) };
    }
}

/// Left, top, right and bottom of a window of size `full` in the middle of an area, never
/// larger than it is.
fn fit([x, y, w, h]: [f32; 4], full: (i32, i32)) -> [i32; 4] {
    let (fw, fh) = (full.0.max(1) as f32, full.1.max(1) as f32);
    let k = (w / fw).min(h / fh).min(1.0);
    let (l, t) = (x + (w - fw * k) / 2.0, y + (h - fh * k) / 2.0);
    [l, t, l + fw * k, t + fh * k].map(|v| v.round() as i32)
}

/// The pictures one window shows.
#[derive(Default)]
pub struct Thumbs(RefCell<HashMap<isize, Rc<Thumb>>>);

impl Thumbs {
    pub fn of(&self, w: &Win, window: &Window) -> Option<Rc<Thumb>> {
        if let Some(t) = self.0.borrow().get(&w.hwnd) {
            return Some(t.clone());
        }
        let new = Thumb::new(sheet::hwnd(window)?, w.hwnd)?;
        self.0.borrow_mut().insert(w.hwnd, new.clone());
        Some(new)
    }

    pub fn keep(&self, windows: &[Win]) {
        self.0.borrow_mut().retain(|h, _| windows.iter().any(|w| w.hwnd == *h));
    }

    /// Whether one of the windows has another size now. Asked for as long as they are seen,
    /// because Windows does not say so.
    fn changed(&self) -> bool {
        self.0.borrow().values().fold(false, |any, t| t.changed() | any)
    }
}

/// Follows the windows in `thumbs` when they change their size, until the view is gone.
pub fn follow<V: 'static>(cx: &mut Context<V>, thumbs: impl Fn(&V) -> &Thumbs + 'static) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let on = this.update(cx, |this, cx| {
                if thumbs(this).changed() {
                    cx.notify();
                }
            });
            if on.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// Keeps a window out of sight although Windows and GPUI treat it as shown. So it can be drawn
/// in full before anyone sees it, and appears at once and complete.
pub fn cloak(h: HWND, on: bool) {
    let on = BOOL::from(on);
    unsafe { _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &on as *const _ as *const c_void, size_of::<BOOL>() as u32) };
}

/// Draws a window right now instead of with the next frame.
pub fn draw(h: HWND) {
    unsafe { _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
}

/// Returns when everything drawn so far is what Windows would show.
pub async fn drawn(cx: &AsyncApp) {
    cx.background_executor().spawn(async { _ = unsafe { DwmFlush() } }).await;
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn a_picture_keeps_its_shape_and_never_grows() {
        assert_eq!(fit([10., 10., 200., 100.], (400, 100)), [10, 35, 210, 85]);
        assert_eq!(fit([0., 0., 200., 100.], (100, 400)), [88, 0, 113, 100]);
        assert_eq!(fit([0., 0., 200., 100.], (20, 20)), [90, 40, 110, 60]);
        assert_eq!(fit([0., 0., 200., 100.], (0, 0))[0], 100);
    }
}
