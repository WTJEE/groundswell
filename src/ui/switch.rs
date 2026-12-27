//! Alt+Tab: every open window as a live picture, the latest first.
//!
//! Its window is made once and then waits, small and out of sight. When the keys come it only
//! has to be filled, drawn and uncovered.

use super::live::{self, Thumb, Thumbs, cloak, draw, drawn};
use super::living::{Kind, Living};
use super::sheet::{self, Motion, Shape};
use super::*;
use crate::hub::Hub;
use crate::sys::{apps, apps::Win, desk, tab};
use crate::turns::{Deal, Lay, Turn};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{HWND_BOTTOM, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos};

/// Between the edge of the panel and the cards.
const EDGE: f32 = 16.0;
const WAVES: f32 = 170.0;
/// Someone who only taps the keys gets the other window without seeing this.
const TAP: Duration = Duration::from_millis(45);

#[derive(Default)]
struct Room {
    window: Option<WindowHandle<Switch>>,
    asked: bool,
}

impl Global for Room {}

pub struct Switch {
    hub: Entity<Hub>,
    deal: Deal,
    windows: Vec<Win>,
    lay: Lay,
    first: usize,
    thumbs: Thumbs,
    waves: Option<Entity<Living>>,
    /// Counts how often it was opened.
    turn: u64,
    open: bool,
    /// The window that was in use.
    front: isize,
    /// Where the pointer was. One that only happens to lie there chooses nothing.
    pointer: (i32, i32),
}

/// Gets the window ready while nobody waits for it, and lets go of it when it is not wanted.
pub fn tend(hub: &Entity<Hub>, cx: &mut App) {
    cx.set_global(Room::default());
    let look = |hub: Entity<Hub>, cx: &mut App| {
        let on = hub.read(cx).keep.alt_tab;
        let room = cx.global_mut::<Room>();
        if std::mem::replace(&mut room.asked, on) == on {
            return;
        }
        match room.window.take() {
            Some(old) => _ = old.update(cx, |_, window, _| window.remove_window()),
            None if on => make(hub, cx).detach_and_log_err(cx),
            None => {}
        }
    };
    let first = hub.clone();
    cx.defer(move |cx| look(first, cx));
    cx.observe(hub, move |hub, cx| {
        if cx.global::<Room>().asked != hub.read(cx).keep.alt_tab {
            cx.defer(move |cx| look(hub, cx));
        }
    })
    .detach();
}

fn make(hub: Entity<Hub>, cx: &mut App) -> Task<anyhow::Result<()>> {
    let window = cx.open_window(sheet::options(60., 60., false), move |window, cx| {
        sheet::strip(window, false);
        cx.new(|cx| Switch::new(hub, window, cx))
    });
    cx.spawn(async move |cx| {
        let window = window.await?;
        let at = cx.update(|cx| {
            let at = sheet::settle(window, cx.global::<Room>().asked, cx)?;
            cx.global_mut::<Room>().window = Some(window);
            Some(at)
        });
        if let Some(at) = at {
            cloak(at, true);
            rest(at);
        }
        Ok(())
    })
}

/// Small, so that nothing is kept for it but the window itself.
fn rest(at: HWND) {
    unsafe { _ = SetWindowPos(at, Some(HWND_BOTTOM), 0, 0, 60, 60, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
}

/// Alt+Tab was pressed, or a key while it is open.
pub fn hear(hub: &Entity<Hub>, n: u32, turn: Turn, when: Instant, cx: &mut App) {
    if !tab::heard(n) {
        // Windows has done it, because this comes too late.
        if let Some(w) = cx.global::<Room>().window {
            _ = w.update(cx, |s, window, cx| if s.open { s.end(None, window, cx) });
        }
        return;
    }
    let Some(window) = cx.global::<Room>().window else {
        // Too early after the start. Without pictures, but the keys do what they always do.
        if let Turn::Step { back, .. } = turn {
            let (all, front) = apps::latest(&hub.read(cx).desktop.windows);
            Deal::new(all, front, back).chosen().into_iter().for_each(apps::show);
        }
        return tab::ended();
    };
    match window.update(cx, |s, window, cx| s.turn(turn, window, cx)) {
        Ok(Next::Open(screen)) => uncover(window, screen, when, cx),
        Ok(Next::Close(take)) => shut(window, take, cx),
        _ => {}
    }
}

enum Next {
    Open(desk::Screen),
    Close(Option<isize>),
    Stay,
}

/// Fills the window where nobody sees it and shows it when it is complete.
fn uncover(window: WindowHandle<Switch>, s: desk::Screen, when: Instant, cx: &mut App) {
    let Ok((turn, size, at)) = window.update(cx, |w, window, _| (w.turn, w.size(), sheet::hwnd(window))) else { return };
    let Some(at) = at else { return };
    let (w, h) = ((size.0 * s.scale).round() as i32, (size.1 * s.scale).round() as i32);
    cx.spawn(async move |cx| {
        sheet::place(at, (s.all[0] + s.all[2] - w) / 2, (s.all[1] + s.all[3] - h) / 2, w, h, false);
        draw(at);
        let ready = when.elapsed();
        drawn(cx).await;
        if let Some(left) = TAP.checked_sub(when.elapsed()) {
            cx.background_executor().timer(left).await;
        }
        // Uncovered in the same breath, so that it cannot come after the end.
        cx.update(|cx| {
            if window.read_with(cx, |w, _| w.open && w.turn == turn).unwrap_or(false) {
                cloak(at, false);
                if desk::looking_only() {
                    eprintln!("switch: drawn after {:.1} ms, seen after {:.1} ms", ready.as_secs_f32() * 1e3, when.elapsed().as_secs_f32() * 1e3);
                }
            }
        });
    })
    .detach();
}

fn shut(window: WindowHandle<Switch>, take: Option<isize>, cx: &mut App) {
    let at = window.update(cx, |_, window, _| sheet::hwnd(window)).ok().flatten();
    if desk::looking_only() {
        eprintln!("switch: closed, takes {take:?}");
    }
    cx.spawn(async move |cx| {
        take.into_iter().for_each(apps::show);
        let Some(at) = at else { return };
        // Another one may be open already.
        if window.read_with(cx, |w, _| !w.open).unwrap_or(false) {
            cloak(at, true);
            _ = window.update(cx, |w, _, cx| w.clear(cx));
            rest(at);
        }
    })
    .detach();
}

impl Switch {
    fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Windows close while it is open, and somebody may click past it.
        cx.observe_in(&hub, window, |this, hub, window, cx| {
            if !this.open {
                return;
            }
            let desktop = &hub.read(cx).desktop;
            if desktop.front != this.front && this.windows.iter().any(|w| w.hwnd == desktop.front) {
                return this.end(None, window, cx);
            }
            let there: Vec<isize> = desktop.windows.iter().map(|w| w.hwnd).collect();
            if this.windows.iter().any(|w| !there.contains(&w.hwnd)) {
                this.deal.keep(|h| there.contains(&h));
                this.windows.retain(|w| there.contains(&w.hwnd));
                this.thumbs.keep(&this.windows);
                if this.windows.is_empty() {
                    return this.end(None, window, cx);
                }
                this.arrange(window);
                cx.notify();
            }
        })
        .detach();
        live::follow(cx, |this: &Self| &this.thumbs);
        Self { hub, deal: Deal::default(), windows: vec![], lay: Lay::default(), first: 0, thumbs: Thumbs::default(), waves: None, turn: 0, open: false, front: 0, pointer: (0, 0) }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.windows.clear();
        self.deal = Deal::default();
        self.thumbs = Thumbs::default();
        self.waves = None;
        cx.notify();
    }

    fn turn(&mut self, turn: Turn, window: &mut Window, cx: &mut Context<Self>) -> Next {
        match turn {
            Turn::Step { back, again } if self.open => self.deal.step(back, again),
            Turn::Step { back, .. } => return self.begin(back, window, cx),
            _ if !self.open => return Next::Stay,
            Turn::Move(x, y) => self.deal.go(x, y, &self.lay),
            Turn::Close => {
                self.deal.chosen().into_iter().for_each(|h| self.hub.read(cx).close_window(h));
                return Next::Stay;
            }
            Turn::Take | Turn::Drop => {
                self.open = false;
                return Next::Close(self.deal.chosen().filter(|_| turn == Turn::Take));
            }
        }
        self.first = self.lay.first(self.deal.at, self.first);
        cx.notify();
        Next::Stay
    }

    fn begin(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> Next {
        let hub = self.hub.read(cx);
        let (all, front) = apps::latest(&hub.desktop.windows);
        let Some(s) = desk::screen_of(front).filter(|_| !all.is_empty()) else {
            tab::ended();
            return Next::Stay;
        };
        self.windows = all.iter().filter_map(|h| hub.desktop.windows.iter().find(|w| w.hwnd == *h).cloned()).collect();
        self.deal = Deal::new(all, front, back);
        self.front = hub.desktop.front;
        self.thumbs.keep(&self.windows);
        let p = desk::pointer();
        self.pointer = (p.x, p.y);
        self.turn += 1;
        self.open = true;
        let shapes = self.shapes(window);
        let room = ((s.all[2] - s.all[0]) as f32 / s.scale, (s.all[3] - s.all[1]) as f32 / s.scale);
        self.lay = Lay::new(&shapes, (room.0 * 0.88 - 2. * EDGE, room.1 * 0.80 - 2. * EDGE));
        self.first = self.lay.first(self.deal.at, 0);
        let w = self.size().0 - 2. * sheet::MARGIN;
        self.waves = (hub.keep.look.waves > 0).then(|| cx.new(|cx| Living::new(Kind::Hills, w, WAVES, cx)));
        cx.notify();
        Next::Open(s)
    }

    fn shapes(&self, window: &Window) -> Vec<f32> {
        self.windows.iter().map(|w| self.thumbs.of(w, window).map_or(1.5, |t| t.shape())).collect()
    }

    /// The cards that are left, in the room there is. The panel keeps its size, so nothing
    /// jumps but the cards.
    fn arrange(&mut self, window: &Window) {
        let size = self.lay.size;
        self.lay = Lay::new(&self.shapes(window), size);
        self.lay.size = size;
        self.first = self.lay.first(self.deal.at, self.first);
    }

    /// Of the window, with the room for its shadow.
    fn size(&self) -> (f32, f32) {
        let around = 2. * (EDGE + sheet::MARGIN);
        (self.lay.size.0.max(220.) + around, self.lay.size.1 + around)
    }

    /// Ended without a key.
    fn end(&mut self, take: Option<isize>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        tab::ended();
        if let Some(me) = window.window_handle().downcast::<Self>() {
            cx.defer(move |cx| shut(me, take, cx));
        }
    }

    fn card(&self, i: usize, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let w = self.windows.get(i)?;
        let (hwnd, on, hub) = (w.hwnd, i == self.deal.at, self.hub.read(cx));
        let open = (!w.exe.is_empty()).then_some(w.exe.as_str());
        let drawn = |size: f32| match hub.icon(&w.id, open) {
            Some(p) => Some(img(if size > 20. { p.1 } else { p.0 }).size(px(size)).flex_none().into_any_element()),
            None => Some(crate::app::tile(crate::app::symbol(&w.id)?, size).into_any_element()),
        };
        let view = match self.thumbs.of(w, window) {
            Some(t) => live_view(t),
            None => div().size_full().flex().items_center().justify_center().rounded(px(8.)).bg(ink(0.04)).children(drawn(48.)).into_any_element(),
        };
        let head = div()
            .h(px(Lay::HEAD))
            .pl(px(Lay::PAD))
            .pr(px(5.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .children(drawn(16.))
            .child(div().flex_1().min_w_0().truncate().text_size(pt(12.5)).text_color(ink(if on { TEXT } else { SOFT })).child(w.title.clone()))
            // Its place is kept, so that no title changes its length when the choice moves on.
            .child(div().size(px(22.)).flex_none().children(on.then(|| {
                button(("shut", hwnd as usize), "close", 22.).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.hub.read(cx).close_window(hwnd);
                }))
            })));
        let card = div()
            .id(("window", hwnd as usize))
            .flex_none()
            .w(px(self.lay.wide[i]))
            .h(px(self.lay.row()))
            .flex()
            .flex_col()
            .rounded(px(CORNER))
            .border_1()
            .cursor_pointer()
            .map(|d| if on { d.bg(blue().opacity(0.16)).border_color(blue().opacity(0.85)) } else { d.bg(ground().opacity(0.5)).border_color(ink(0.07)) })
            .child(head)
            .child(div().flex_1().min_h_0().px(px(Lay::PAD)).pb(px(Lay::PAD)).child(view))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                let p = desk::pointer();
                if this.deal.at != i && (p.x - this.pointer.0).abs().max((p.y - this.pointer.1).abs()) > 5 {
                    this.deal.at = i;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.end(Some(hwnd), window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.hub.read(cx).close_window(hwnd)));
        Some(card)
    }
}

fn live_view(t: Rc<Thumb>) -> AnyElement {
    canvas(|_, _, _| (), move |b, _, window, _| t.place(b, window.scale_factor(), sheet::seen())).size_full().into_any_element()
}

impl Render for Switch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div().size_full();
        if !self.open || self.windows.is_empty() {
            return base;
        }
        let rows = self.lay.rows.iter().skip(self.first).take(self.lay.fits);
        let rows = rows.map(|r| div().flex().flex_none().justify_center().gap(px(Lay::GAP)).children(r.clone().filter_map(|i| self.card(i, window, cx)).collect::<Vec<_>>())).collect::<Vec<_>>();
        // More rows than there is room for.
        let (many, seen) = (self.lay.rows.len(), self.lay.fits);
        let more = (many > seen).then(|| {
            let (part, from) = (seen as f32 / many as f32, self.first as f32 / many as f32);
            div().absolute().right(px(5.)).top(px(EDGE)).bottom(px(EDGE)).w(px(3.)).child(div().absolute().w_full().top(relative(from)).h(relative(part)).rounded_full().bg(ink(0.25)))
        });
        let body = div()
            .size_full()
            .relative()
            .children(self.waves.clone().map(|w| div().absolute().left_0().bottom_0().opacity(0.9).child(w)))
            .child(div().absolute().inset_0().flex().flex_col().items_center().justify_center().gap(px(Lay::GAP)).children(rows))
            .children(more);
        base.p(px(sheet::MARGIN)).child(sheet::frame(("switch", self.turn as usize), body, Shape { small: false, still: true, fits: false, tall: false }, Motion::Still(1.)))
    }
}
