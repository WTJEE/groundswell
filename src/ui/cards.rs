//! When the previews above the bar come and go, and the windows they stand in.
//!
//! Two windows take turns. The next preview is drawn in the one nobody sees, and then they
//! change places, so there is never a half-drawn one, two of them, or none in between.

use super::live::{cloak, draw, drawn};
use super::sheet::{self, Motion};
use super::*;
use crate::hub::{Hub, Open, Panel};
use crate::sys::desk;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

/// A program on the bar of one screen.
type Spot = (String, isize);

/// What there is to do about the pointer.
#[derive(Debug, PartialEq)]
enum Do {
    Show,
    Close,
    /// Look again in a moment.
    Watch,
    Nothing,
}

/// `over` is what the pointer rests on, `shown` what can be seen, and `inside` whether the
/// pointer is over that.
fn decide(over: Option<&Spot>, shown: Option<&Spot>, busy: bool, inside: bool) -> Do {
    match (over, shown) {
        _ if busy => Do::Nothing,
        (Some(o), s) if s != Some(o) => Do::Show,
        (None, Some(_)) if !inside => Do::Close,
        (_, Some(_)) => Do::Watch,
        _ => Do::Nothing,
    }
}

/// How long the pointer has to rest, or to be away, until something happens.
fn patience(over: bool, warm: bool) -> Duration {
    Duration::from_millis(match (over, warm) {
        (true, false) => 380,
        (true, true) => 90,
        // Long enough to cross the gap to the next icon.
        (false, _) => 240,
    })
}

#[derive(Default)]
struct Perch {
    seats: [Option<WindowHandle<Seat>>; 2],
    /// The window that can be seen.
    front: Option<usize>,
    /// Tells everyone who waits whether that still matters.
    turn: u64,
    /// The preview that was asked for last, and where it goes.
    want: Option<(String, f32, isize, [i32; 4])>,
    over: Option<Spot>,
    steps: u64,
    closed: Option<Instant>,
}

impl Global for Perch {}

/// Forgets what the pointer rests on, because something was clicked.
pub fn calm(cx: &mut App) {
    cx.default_global::<Perch>().steps += 1;
}

fn shown(hub: &Entity<Hub>, cx: &App) -> Option<Spot> {
    hub.read(cx).open.as_ref().and_then(|o| match &o.panel {
        Panel::Peek(id) => Some((id.clone(), o.monitor)),
        Panel::Song => Some((song::KEY.into(), o.monitor)),
        _ => None,
    })
}

/// The pointer came to a program or left it. `x` is the middle of its icon, in pixels of the
/// screen.
pub fn hover(hub: &Entity<Hub>, id: &str, on: bool, x: f32, monitor: isize, cx: &mut App) {
    let open = shown(hub, cx).is_some();
    let p = cx.default_global::<Perch>();
    let spot = (id.to_string(), monitor);
    if on {
        p.over = Some(spot);
    } else if p.over.as_ref() == Some(&spot) {
        p.over = None;
    } else {
        // It is over another one already.
        return;
    }
    p.steps += 1;
    let (step, hub) = (p.steps, hub.clone());
    let wait = patience(on, open || p.closed.is_some_and(|c| c.elapsed() < Duration::from_millis(600)));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        while cx.update(|cx| look(&hub, step, x, cx)) {
            cx.background_executor().timer(Duration::from_millis(200)).await;
        }
    })
    .detach();
}

/// Says whether to look again.
fn look(hub: &Entity<Hub>, step: u64, x: f32, cx: &mut App) -> bool {
    if cx.default_global::<Perch>().steps != step {
        return false;
    }
    let busy = hub.read(cx).open.as_ref().is_some_and(|o| !matches!(o.panel, Panel::Peek(_) | Panel::Song));
    let (shown, inside) = (shown(hub, cx), sheet::pointer_inside(hub, cx));
    // A bar that is hidden below the pointer does not say that it left.
    if !hub.read(cx).demo && !inside && !desk::on_bar() {
        cx.default_global::<Perch>().over = None;
    }
    let over = cx.default_global::<Perch>().over.clone();
    match decide(over.as_ref(), shown.as_ref(), busy, inside) {
        Do::Show => {
            let Some((id, monitor)) = over else { return false };
            let panel = if id == song::KEY { Panel::Song } else { Panel::Peek(id) };
            toggle(hub, panel, x, monitor, cx);
            true
        }
        Do::Close => {
            close(hub, cx);
            false
        }
        Do::Watch => true,
        Do::Nothing => false,
    }
}

/// One of the two windows.
struct Seat {
    n: usize,
    hub: Entity<Hub>,
    body: Option<Entity<peek::Peek>>,
    turn: u64,
    motion: Motion,
}

impl Seat {
    fn new(n: usize, hub: Entity<Hub>, cx: &mut Context<Self>) -> Self {
        // With one window more or less the preview has another size.
        cx.observe(&hub, |this, hub, cx| {
            let n = this.n;
            let hub = hub.clone();
            cx.defer(move |cx| {
                let p = cx.default_global::<Perch>();
                let Some((id, x, monitor, spot)) = p.want.clone().filter(|_| p.front == Some(n)) else { return };
                let panel = Panel::Peek(id.clone());
                if sheet::is_open(&hub, &panel, cx)
                    && let Some(s) = sheet::screen(monitor)
                    && sheet::spot(hub.read(cx), &panel, x, s) != spot
                {
                    show(&hub, id, x, monitor, cx);
                }
            });
        })
        .detach();
        Self { n, hub, body: None, turn: 0, motion: Motion::Still(0.) }
    }
}

impl Render for Seat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let hub = &self.hub;
        let shut = |hub: &Entity<Hub>| {
            let hub = hub.clone();
            move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| close(&hub, cx)
        };
        sheet::margins(div().id("seat"))
            .on_mouse_down(MouseButton::Left, shut(hub))
            .on_mouse_down(MouseButton::Right, shut(hub))
            .children(self.body.clone().map(|b| sheet::frame(("card", self.turn as usize), b, sheet::shape(&Panel::Peek(String::new())), self.motion)))
    }
}

/// Shows the preview of a program, in place of another one if there is one.
pub fn show(hub: &Entity<Hub>, id: String, x: f32, monitor: isize, cx: &mut App) {
    let Some(s) = sheet::screen(monitor) else { return };
    let panel = Panel::Peek(id.clone());
    let spot = hub.update(cx, |h, _| {
        h.screen = ((s.all[2] - s.all[0]) as f32 / s.scale, (s.all[3] - s.all[1]) as f32 / s.scale);
        sheet::spot(h, &panel, x, s)
    });
    let p = cx.default_global::<Perch>();
    p.turn += 1;
    p.want = Some((id.clone(), x, monitor, spot));
    let (turn, front) = (p.turn, p.front);
    let n = front.map_or(0, |f| 1 - f);
    let seen = front.and_then(|f| p.seats[f]);
    hub.update(cx, |hub, cx| {
        hub.open = Some(Open { panel, monitor, x, window: seen.map(Into::into) });
        cx.notify();
    });
    let hub = hub.clone();
    cx.spawn(async move |cx| {
        let window = seat(&hub, n, cx).await?;
        let now = |cx: &mut App| cx.default_global::<Perch>().turn == turn;
        let swap = seen.is_some();
        let me = hub.clone();
        let at = cx.update(|cx| {
            if !now(cx) {
                return None;
            }
            window
                .update(cx, |seat, window, cx| {
                    seat.body = Some(cx.new(|cx| peek::Peek::new(me, id, window, cx)));
                    (seat.turn, seat.motion) = (turn, Motion::Still(if swap { 1. } else { 0. }));
                    cx.notify();
                    sheet::hwnd(window)
                })
                .ok()?
        });
        let Some(at) = at else { return anyhow::Ok(()) };
        // Moving a window makes GPUI ask for the app again, so that waits until it is free.
        sheet::place(at, spot[0], spot[1], spot[2], spot[3], false);
        draw(at);
        drawn(cx).await;
        let old = cx.update(|cx| {
            if !now(cx) {
                return None;
            }
            cx.default_global::<Perch>().front = Some(n);
            hub.update(cx, |h, _| h.open.iter_mut().for_each(|o| o.window = Some(window.into())));
            if !swap {
                _ = window.update(cx, |seat, _, cx| {
                    seat.motion = Motion::Arrive;
                    cx.notify();
                });
            }
            Some(seen.and_then(|w| w.update(cx, |_, window, _| sheet::hwnd(window)).ok().flatten()))
        });
        let Some(old) = old else { return Ok(()) };
        cloak(at, false);
        if let (Some(old), Some(seen)) = (old, seen) {
            cloak(old, true);
            _ = seen.update(cx, |seat, _, _| seat.body = None);
        }
        Ok(())
    })
    .detach_and_log_err(cx);
}

/// The window number `n`, a new one if there is none.
async fn seat(hub: &Entity<Hub>, n: usize, cx: &mut AsyncApp) -> anyhow::Result<WindowHandle<Seat>> {
    if let Some(w) = cx.update(|cx| cx.default_global::<Perch>().seats[n]) {
        return Ok(w);
    }
    let hub = hub.clone();
    let window = cx.update(|cx| {
        cx.open_window(sheet::options(80., 80., false), move |window, cx| {
            sheet::strip(window, false);
            sheet::hwnd(window).into_iter().for_each(|h| cloak(h, true));
            cx.new(|cx| Seat::new(n, hub, cx))
        })
    });
    let window = window.await?;
    Ok(cx.update(|cx| {
        // Another one may have been faster.
        let old = cx.default_global::<Perch>().seats[n];
        if let Some(old) = old {
            _ = window.update(cx, |_, window, _| window.remove_window());
            return old;
        }
        cx.default_global::<Perch>().seats[n] = Some(window);
        window
    }))
}

/// Lets the preview fade away. Its windows stay for a while, for the next one.
pub fn leave(cx: &mut App) {
    let p = cx.default_global::<Perch>();
    p.turn += 1;
    p.want = None;
    p.closed = Some(Instant::now());
    let (turn, front) = (p.turn, p.front.and_then(|f| p.seats[f]));
    if let Some(w) = front {
        _ = w.update(cx, |seat, _, cx| {
            seat.motion = Motion::Leave;
            seat.turn = turn;
            cx.notify();
        });
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(sheet::LEAVE).await;
        let gone = |cx: &mut App| cx.default_global::<Perch>().turn == turn;
        let at: Vec<HWND> = cx.update(|cx| {
            if !gone(cx) {
                return vec![];
            }
            let p = cx.default_global::<Perch>();
            p.front = None;
            let seats = p.seats;
            seats.into_iter().flatten().filter_map(|w| w.update(cx, |_, window, _| sheet::hwnd(window)).ok().flatten()).collect()
        });
        at.iter().for_each(|h| cloak(*h, true));
        cx.update(|cx| {
            if gone(cx) {
                let seats = cx.default_global::<Perch>().seats;
                for w in seats.into_iter().flatten() {
                    _ = w.update(cx, |seat, _, _| seat.body = None);
                }
            }
        });
        cx.background_executor().timer(Duration::from_secs(20)).await;
        cx.update(|cx| {
            if gone(cx) {
                let seats = std::mem::take(&mut cx.default_global::<Perch>().seats);
                for w in seats.into_iter().flatten() {
                    _ = w.update(cx, |_, window, _| window.remove_window());
                }
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{Do, decide, patience};

    #[test]
    fn the_pointer_decides() {
        let s = |id: &str, m| (id.to_string(), m);
        let (a, b, far) = (s("a", 1), s("b", 1), s("a", 2));
        assert_eq!(decide(Some(&a), None, false, false), Do::Show);
        assert_eq!(decide(Some(&b), Some(&a), false, false), Do::Show);
        // The same program on the bar of another screen is another place.
        assert_eq!(decide(Some(&far), Some(&a), false, false), Do::Show);
        assert_eq!(decide(Some(&a), Some(&a), false, false), Do::Watch);
        assert_eq!(decide(None, Some(&a), false, true), Do::Watch);
        assert_eq!(decide(None, Some(&a), false, false), Do::Close);
        assert_eq!(decide(None, None, false, false), Do::Nothing);
        // A menu stays, whatever the pointer passes.
        assert_eq!(decide(Some(&b), None, true, false), Do::Nothing);
    }

    #[test]
    fn a_gap_between_icons_closes_nothing() {
        assert!(patience(false, true) > patience(true, true) && patience(true, false) > patience(true, true));
    }
}
