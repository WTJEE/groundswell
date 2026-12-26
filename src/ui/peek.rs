//! The windows of a program, seen before they are opened.

use super::*;
use crate::hub::{Group, Hub, Panel};
use crate::sys::apps::Win;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;

const EDGE: f32 = 8.0;
const CARD: (f32, f32) = (216.0, 158.0);
const HEAD: f32 = 32.0;
const ROW: f32 = 36.0;
const LIST: f32 = 300.0;
/// More windows than this become a plain list, and more than the second number are scrolled.
const MOST: usize = 5;
const ROWS: usize = 12;

/// A live picture of another window, drawn by Windows on top of this one.
struct Thumb {
    id: isize,
    /// Where it is drawn now, in pixels.
    at: Cell<[i32; 4]>,
}

impl Thumb {
    fn new(on: HWND, of: isize) -> Option<Rc<Self>> {
        let id = unsafe { DwmRegisterThumbnail(on, HWND(of as *mut c_void)) }.ok()?;
        Some(Rc::new(Self { id, at: Cell::default() }))
    }

    /// Fits it into the middle of an area, keeping its shape.
    fn place(&self, b: Bounds<Pixels>, scale: f32) {
        let [x, y, w, h] = [b.origin.x, b.origin.y, b.size.width, b.size.height].map(|v| f32::from(v) * scale);
        unsafe {
            let Ok(full) = DwmQueryThumbnailSourceSize(self.id) else { return };
            let (fw, fh) = (full.cx.max(1) as f32, full.cy.max(1) as f32);
            let k = (w / fw).min(h / fh).min(1.0);
            let (l, t) = (x + (w - fw * k) / 2.0, y + (h - fh * k) / 2.0);
            let at = [l, t, l + fw * k, t + fh * k].map(|v| v.round() as i32);
            if self.at.replace(at) == at {
                return;
            }
            let how = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                rcDestination: RECT { left: at[0], top: at[1], right: at[2], bottom: at[3] },
                fVisible: true.into(),
                ..Default::default()
            };
            _ = DwmUpdateThumbnailProperties(self.id, &how);
        }
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        unsafe { _ = DwmUnregisterThumbnail(self.id) };
    }
}

pub struct Peek {
    hub: Entity<Hub>,
    id: String,
    thumbs: RefCell<HashMap<isize, Option<Rc<Thumb>>>>,
}

pub fn size(hub: &Hub, id: &str) -> (f32, f32) {
    let group = hub.group(id);
    match group.as_ref().map_or(0, |g| g.windows.len()) {
        0 => ((group.map_or(0, |g| g.name.chars().count()) as f32 * 8.0 * f32::from(pt(1.)) + 34.0).clamp(60.0, 380.0), 36.0),
        n if n <= MOST => (n as f32 * (CARD.0 + EDGE) + EDGE, CARD.1 + EDGE * 2.0),
        n => (LIST, n.min(ROWS) as f32 * ROW + EDGE * 2.0),
    }
}

impl Peek {
    pub fn new(hub: Entity<Hub>, id: String, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let had = hub.read(cx).group(&id).is_some_and(|g| !g.windows.is_empty());
        cx.observe(&hub, move |this, hub, cx| {
            let windows = hub.read(cx).group(&this.id).map(|g| g.windows).unwrap_or_default();
            this.thumbs.borrow_mut().retain(|h, _| windows.iter().any(|w| w.hwnd == *h));
            if had && windows.is_empty() && sheet::is_open(&hub, &Panel::Peek(this.id.clone()), cx) {
                close(&this.hub, cx);
            }
            cx.notify();
        })
        .detach();
        Self { hub, id, thumbs: RefCell::default() }
    }

    /// A picture of the window if Windows gives one. Minimized windows have none.
    fn thumb(&self, w: &Win, window: &Window, cx: &App) -> Option<Rc<Thumb>> {
        if w.minimized || self.hub.read(cx).demo {
            self.thumbs.borrow_mut().remove(&w.hwnd);
            return None;
        }
        let own = sheet::hwnd(window)?;
        self.thumbs.borrow_mut().entry(w.hwnd).or_insert_with(|| Thumb::new(own, w.hwnd)).clone()
    }

    /// Clicks that mean the same on a card and on a line of the list.
    fn clicks(&self, d: Stateful<Div>, hwnd: isize, cx: &mut Context<Self>) -> Stateful<Div> {
        d.cursor_pointer()
            .hover(|s| s.bg(ink(0.08)))
            .active(|s| s.bg(ink(0.12)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.hub.read(cx).show_window(hwnd);
                close(&this.hub, cx);
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.hub.read(cx).close_window(hwnd)))
    }

    /// Picture, title and close button.
    fn head(&self, g: &Group, w: &Win, cx: &mut Context<Self>) -> Div {
        let hwnd = w.hwnd;
        let small = self.hub.read(cx).icon(&g.id, g.open.as_deref()).map(|p| img(p.0).size(px(16.)).flex_none());
        div()
            .w_full()
            .h(px(HEAD))
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .children(small)
            .child(div().flex_1().min_w_0().truncate().text_size(pt(12.5)).child(w.title.clone()))
            .child(button(("close", hwnd as usize), "close", 24.).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.hub.read(cx).close_window(hwnd);
            })))
    }

    fn card(&self, g: &Group, w: &Win, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let view = match self.thumb(w, window, cx) {
            Some(t) => canvas(|_, _, _| (), move |b, _, window, _| t.place(b, window.scale_factor())).size_full().into_any_element(),
            None => {
                let big = self.hub.read(cx).icon(&g.id, g.open.as_deref()).map(|p| img(p.1).size(px(40.)));
                div().size_full().flex().items_center().justify_center().rounded(px(8.)).bg(ink(0.04)).children(big).into_any_element()
            }
        };
        let front = self.hub.read(cx).desktop.front == w.hwnd;
        let card = card().id(("card", w.hwnd as usize)).flex_none().w(px(CARD.0)).h(px(CARD.1)).flex().flex_col().border_1().border_color(if front { blue().opacity(0.45) } else { ink(0.05) });
        self.clicks(card, w.hwnd, cx).child(self.head(g, w, cx)).child(div().flex_1().min_h_0().px(px(8.)).pb(px(8.)).child(view))
    }
}

impl Render for Peek {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div().id("peek").size_full().flex().text_color(ink(TEXT));
        let Some(g) = self.hub.read(cx).group(&self.id) else { return base };
        match g.windows.len() {
            0 => base.items_center().justify_center().px(px(12.)).child(div().truncate().text_size(pt(13.)).child(g.name)),
            n if n <= MOST => {
                let cards = g.windows.iter().map(|w| self.card(&g, w, window, cx)).collect::<Vec<_>>();
                base.p(px(EDGE)).gap(px(EDGE)).children(cards)
            }
            _ => {
                let rows = g.windows.iter().map(|w| {
                    let row = div().id(("row", w.hwnd as usize)).flex_none().h(px(ROW)).flex().items_center().rounded(px(9.));
                    self.clicks(row, w.hwnd, cx).child(self.head(&g, w, cx))
                });
                let rows = rows.collect::<Vec<_>>();
                base.p(px(EDGE)).flex_col().overflow_y_scroll().children(rows)
            }
        }
    }
}
