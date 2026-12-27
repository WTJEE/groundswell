//! The windows of a program, seen before they are opened.

use super::live::{self, Thumb, Thumbs};
use super::*;
use crate::hub::{Group, Hub, Panel};
use crate::sys::apps::Win;
use std::rc::Rc;

const EDGE: f32 = 8.0;
const CARD: (f32, f32) = (216.0, 158.0);
const HEAD: f32 = 32.0;
const ROW: f32 = 36.0;
const LIST: f32 = 300.0;
/// More windows than this become a plain list, and more than the second number are scrolled.
const MOST: usize = 5;
const ROWS: usize = 12;

pub struct Peek {
    hub: Entity<Hub>,
    id: String,
    /// The program as it was when the window for it got its size.
    group: Option<Group>,
    thumbs: Thumbs,
}

/// How many cards fit beside each other on this screen.
fn most(hub: &Hub) -> usize {
    (((hub.screen.0 - 20.0 - EDGE) / (CARD.0 + EDGE)) as usize).clamp(1, MOST)
}

pub fn size(hub: &Hub, id: &str) -> (f32, f32) {
    let group = hub.group(id);
    match group.as_ref().map_or(0, |g| g.windows.len()) {
        0 => ((group.map_or(0, |g| g.name.chars().count()) as f32 * 8.0 * f32::from(pt(1.)) + 34.0).clamp(60.0, 380.0), 36.0),
        n if n <= most(hub) => (n as f32 * (CARD.0 + EDGE) + EDGE, CARD.1 + EDGE * 2.0),
        n => (LIST, n.min(ROWS) as f32 * ROW + EDGE * 2.0),
    }
}

impl Peek {
    pub fn new(hub: Entity<Hub>, id: String, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let group = hub.read(cx).group(&id);
        let had = group.as_ref().is_some_and(|g| !g.windows.is_empty());
        cx.observe(&hub, move |this, hub, cx| {
            let now = hub.read(cx).group(&this.id);
            let count = |g: &Option<Group>| g.as_ref().map_or(0, |g| g.windows.len());
            if had && count(&now) == 0 && sheet::is_open(&hub, &Panel::Peek(this.id.clone()), cx) {
                return close(&this.hub, cx);
            }
            // One window more or less needs more room or less, and gets a preview of its own.
            if count(&now) == count(&this.group) || hub.read(cx).demo {
                this.group = now;
                this.thumbs.keep(this.group.as_ref().map_or(&[], |g| &g.windows));
                cx.notify();
            }
        })
        .detach();
        live::follow(cx, |this: &Self| &this.thumbs);
        Self { hub, id, group, thumbs: Thumbs::default() }
    }

    /// A picture of the window if Windows gives one.
    fn thumb(&self, w: &Win, window: &Window, cx: &App) -> Option<Rc<Thumb>> {
        if self.hub.read(cx).demo { None } else { self.thumbs.of(w, window) }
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
        let small = self.hub.read(cx).icon(&g.id, g.open.as_deref()).map(|p| img(p.0).size(px(16.)).flex_none().into_any_element()).or_else(|| Some(crate::app::tile(crate::app::symbol(&g.id)?, 16.).into_any_element()));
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
            Some(t) => canvas(|_, _, _| (), move |b, _, window, _| t.place(b, window.scale_factor(), sheet::seen())).size_full().into_any_element(),
            None => {
                let big = self.hub.read(cx).icon(&g.id, g.open.as_deref()).map(|p| img(p.1).size(px(40.)).into_any_element()).or_else(|| Some(crate::app::tile(crate::app::symbol(&g.id)?, 40.).into_any_element()));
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
        let Some(g) = self.group.clone() else { return base };
        match g.windows.len() {
            0 => base.items_center().justify_center().px(px(12.)).child(div().truncate().text_size(pt(13.)).child(g.name)),
            n if n <= most(self.hub.read(cx)) => {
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
