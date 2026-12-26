//! Pictures of the screen: the newest one on the bar, and the last ones in a panel. Both can
//! be dragged into any other program.

use super::quick::after_close;
use super::*;
use crate::hub::{Hub, Panel};
use crate::keep::{Look, Shots as Conf};
use crate::sys::drag::{self, Pull};
use crate::sys::shots::{Ask, Do, News, Shot, TILE};
use crate::sys::{Pixels as Bytes, dib};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

const ACROSS: usize = 4;
const GAP: f32 = 10.;
const WIDE: f32 = ACROSS as f32 * TILE.0 + (ACROSS - 1) as f32 * GAP;
const LARGE: f32 = 327.;
/// Rows of small pictures that are seen without scrolling.
const ROWS: f32 = 2.45;
/// With the line around it.
pub const SIZE: (f32, f32) = (WIDE + 2. * PAD + 2., 752.);
/// More pictures than this are not held for the panel, however far someone scrolls.
const HELD: usize = 48;

/// The newest picture, waiting on the bar.
pub struct Waiting {
    pub id: u64,
    picture: Arc<RenderImage>,
    /// How many came since someone looked.
    pub count: usize,
    /// Nothing was here before it.
    first: bool,
    until: Option<Instant>,
    leaving: bool,
    /// The pointer is on it.
    over: bool,
}

/// What the bar and the panel know about them.
pub struct Shelf {
    /// The newest first.
    pub all: Vec<Shot>,
    pub ask: Ask,
    pub waiting: Option<Waiting>,
    tiles: HashMap<u64, Arc<RenderImage>>,
    asked: HashSet<u64>,
    large: Option<(u64, Arc<RenderImage>)>,
    /// How many panels show them.
    open: usize,
    /// Draws them in the demo, where there are no files.
    pub drawn: Option<fn(u64, u32, u32) -> Bytes>,
}

fn paint(p: &Bytes) -> Arc<RenderImage> {
    crate::dust::picture(p.w, p.h, p.bgra.to_vec())
}

impl Shelf {
    pub fn new(ask: Ask) -> Self {
        Self { all: vec![], ask, waiting: None, tiles: HashMap::new(), asked: HashSet::new(), large: None, open: 0, drawn: None }
    }

    pub fn wait(&mut self, id: u64, p: &Bytes, stay: u32, cx: &mut App) {
        let old = self.waiting.take().filter(|w| !w.leaving);
        let count = old.as_ref().map_or(0, |w| w.count) + 1;
        let first = old.is_none();
        let over = old.as_ref().is_some_and(|w| w.over);
        if let Some(w) = old {
            cx.drop_image(w.picture, None);
        }
        let until = (stay > 0).then(|| Instant::now() + Duration::from_secs(stay as u64 * 60));
        self.waiting = Some(Waiting { id, picture: paint(p), count, first, until, leaving: false, over });
    }

    /// In the demo a new one is only drawn.
    fn pretend(&mut self, cx: &mut App) {
        let (Some(draw), Some(last)) = (self.drawn, self.all.first().cloned()) else { return };
        self.all.insert(0, Shot { id: last.id + 1, own: true, ..last });
        self.wait(last.id + 1, &draw(last.id + 1, 96, 60), 0, cx);
    }

    /// Takes in what the thread found out. Says what to tell the owner.
    pub fn hear(&mut self, n: News, conf: &Conf, cx: &mut App) -> Option<(&'static str, String)> {
        match n {
            News::Said(icon, text) => return Some((icon, text)),
            News::New(id, p) => self.wait(id, &p, conf.stay, cx),
            News::All(all) => {
                self.all = all;
                let known: HashSet<u64> = self.all.iter().map(|s| s.id).collect();
                self.asked.retain(|id| known.contains(id));
                let gone: Vec<u64> = self.tiles.keys().filter(|id| !known.contains(id)).copied().collect();
                gone.iter().filter_map(|id| self.tiles.remove(id)).for_each(|p| cx.drop_image(p, None));
                if self.waiting.as_ref().is_some_and(|w| !known.contains(&w.id)) {
                    self.waiting.take().into_iter().for_each(|w| cx.drop_image(w.picture, None));
                }
            }
            // Whoever closed the panel does not need them any more.
            News::Tile(id, p) if self.open > 0 => {
                if let Some(old) = self.tiles.insert(id, paint(&p)) {
                    cx.drop_image(old, None);
                }
            }
            News::Large(id, p) if self.open > 0 => {
                if let Some(old) = self.large.replace((id, paint(&p))) {
                    cx.drop_image(old.1, None);
                }
            }
            News::Tile(..) | News::Large(..) => {}
        }
        None
    }

    /// Every second. Says whether something changed.
    pub fn second(&mut self, cx: &mut App) -> bool {
        let Some(w) = &mut self.waiting else { return false };
        if w.leaving {
            self.waiting.take().into_iter().for_each(|w| cx.drop_image(w.picture, None));
            return true;
        }
        w.leaving = !w.over && w.until.is_some_and(|u| u <= Instant::now());
        w.leaving
    }

    fn close(&mut self, cx: &mut App) {
        self.open -= 1;
        if self.open == 0 {
            self.ask.send(Do::Enough);
            self.asked.clear();
            self.tiles.drain().for_each(|t| cx.drop_image(t.1, None));
            self.large.take().into_iter().for_each(|l| cx.drop_image(l.1, None));
        }
    }

    /// Asks for the pictures that are seen now, and lets go of those far away.
    fn see(&mut self, seen: Range<usize>, scale: f32, cx: &mut App) {
        let ids: Vec<u64> = self.all.get(seen.start..seen.end.min(self.all.len())).unwrap_or_default().iter().map(|s| s.id).collect();
        if let Some(draw) = self.drawn {
            for id in ids {
                self.tiles.entry(id).or_insert_with(|| paint(&draw(id, (TILE.0 * scale) as u32, (TILE.1 * scale) as u32)));
            }
            return;
        }
        if ids.iter().any(|id| !self.tiles.contains_key(id) && !self.asked.contains(id)) {
            self.asked = ids.iter().copied().collect();
            self.ask.send(Do::Tiles(ids.iter().filter(|id| !self.tiles.contains_key(id)).copied().collect()));
        }
        if self.tiles.len() > HELD {
            let gone: Vec<u64> = self.tiles.keys().filter(|id| !ids.contains(id)).copied().collect();
            gone.iter().take(self.tiles.len() - HELD).filter_map(|id| self.tiles.remove(id)).for_each(|p| cx.drop_image(p, None));
        }
    }
}

/// What is held down at the moment, and can be dragged away.
pub type Hand = Rc<RefCell<Pull<PathBuf>>>;

/// Lies over something that shows a picture, and lets it be dragged out as a file.
fn handle(hand: &Hand, hub: &Entity<Hub>, path: PathBuf) -> Canvas<Hitbox> {
    let (hand, hub) = (hand.clone(), hub.clone());
    let at = |p: Point<Pixels>| (f32::from(p.x), f32::from(p.y));
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event({
                let (hand, path) = (hand.clone(), path.clone());
                move |e: &MouseDownEvent, phase, window, _| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                        hand.borrow_mut().down(at(e.position), path.clone());
                    }
                }
            });
            // The pointer is often outside already when it is far enough.
            window.on_mouse_event({
                let hand = hand.clone();
                move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(path) = hand.borrow_mut().moved(at(e.position), e.dragging())
                    {
                        carry(&hub, path, window, cx);
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    hand.borrow_mut().up();
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Hands a file over to Windows, which drags it until the button is released.
fn carry(hub: &Entity<Hub>, path: PathBuf, window: &mut Window, cx: &mut App) {
    let Some(from) = sheet::hwnd(window).map(|h| h.0 as isize) else { return };
    let (view, demo) = (window.window_handle(), hub.read(cx).demo);
    cx.spawn(async move |cx| {
        // From here on Windows keeps the mouse for itself. For GPUI the button comes up now,
        // and far away, so that nothing counts as clicked.
        let up = MouseUpEvent { button: MouseButton::Left, position: point(px(-1e4), px(-1e4)), modifiers: Modifiers::default(), click_count: 1 };
        _ = view.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseUp(up), cx));
        if !demo {
            _ = drag::begin(from, vec![path], true).recv().await;
        }
        // Where the pointer is now. It does not move by itself once the button is up.
        _ = view.update(cx, |_, window, cx| {
            let (x, y) = drag::pointer(from);
            let position = point(px(x as f32 / window.scale_factor()), px(y as f32 / window.scale_factor()));
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() }), cx);
        });
    })
    .detach();
}

/// The picture in the middle of an area that may be larger than it.
fn middle(p: Arc<RenderImage>, round: f32) -> Canvas<()> {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let (k, s) = (window.scale_factor(), p.size(0));
        let fit = |have: i32, room: Pixels| if (have as f32 - f32::from(room) * k).abs() < 2. { room } else { px(have as f32 / k).min(room) };
        let s = size(fit(s.width.0, b.size.width), fit(s.height.0, b.size.height));
        let snap = |v: Pixels| px((f32::from(v) * k).round() / k);
        let b = Bounds::new(point(snap(b.center().x - s.width / 2.), snap(b.center().y - s.height / 2.)), s);
        _ = window.paint_image(b, b, Corners::all(px(round)), p, 0, false);
    })
}

/// All of a picture, as large as `s` or as the area allows.
fn whole(p: Arc<RenderImage>, s: Size<Pixels>) -> Canvas<()> {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let k = (b.size.width / s.width).min(b.size.height / s.height).min(1.);
        let s = size(s.width * k, s.height * k);
        let full = b.size.width - s.width < px(3.) && b.size.height - s.height < px(3.);
        let b = Bounds::new(point((b.center().x - s.width / 2.).round(), (b.center().y - s.height / 2.).round()), s);
        _ = window.paint_image(b, b, Corners::all(px(if full { CORNER } else { 6. })), p, 0, false);
    })
}

/// The newest picture on the bar, and how much room it takes. `ground` is what everything on
/// the bar stands on. While its size changes, no picture is made for it.
pub fn pill(ground: Div, look: &Look, changing: bool, monitor: isize, left: f32, scale: f32, hand: &Hand, hub: &Entity<Hub>, cx: &App) -> Option<(AnyElement, f32)> {
    let h = hub.read(cx);
    let w = h.shots.waiting.as_ref()?;
    let shot = h.shots.all.iter().find(|s| s.id == w.id)?;
    let (inner, unit, high) = (look.inner(), look.unit(), look.shot());
    let wide = (high * 1.6).round();
    let text = 13.75 * unit;
    if !changing {
        h.shots.ask.small((wide * scale).round() as u32, (high * scale).round() as u32);
    }
    let open = h.open.as_ref().is_some_and(|o| o.panel == Panel::Shots && o.monitor == monitor);
    let many = w.count > 1;
    let full = wide + 10. * unit + 2. + if many { 11. * unit + text * 0.64 * w.count.to_string().len() as f32 } else { 0. };
    let (first, leaving, id) = (w.first, w.leaving, w.id as usize);
    let (over, click) = (hub.clone(), hub.clone());

    let picture = div().absolute().inset_0().child(middle(w.picture.clone(), 6.).size_full());
    let picture = if leaving { picture.into_any_element() } else { picture.with_animation(("shot-in", id), Animation::new(Duration::from_millis(300)).with_easing(ease_out_quint()), move |e, t| {
        // It comes down from the screen, large at first.
        let more = (1. - t) * 0.5;
        e.top(px(-(1. - t) * high * 0.9 - more * high / 2.)).left(px(-more * wide / 2.)).right(px(-more * wide / 2.)).bottom(px((1. - t) * high * 0.9 - more * high / 2.)).opacity(t)
    }).into_any_element() };
    // Those before it look out from behind.
    let behind = many.then(|| div().absolute().top(px(2.)).bottom(px(2.)).right(px(-3.)).w(px(12.)).rounded(px(5.)).bg(ink(0.28)).with_animation(("shot-behind", id), Animation::new(Duration::from_millis(300)), |e, t| e.opacity(t * t)));
    let body = div()
        .id("shot")
        .h(px(inner - 6.))
        .px(px(5. * unit))
        .flex()
        .items_center()
        .gap(px(8. * unit))
        .rounded(px(look.corner(inner - 6.).min(9. * unit)))
        .cursor_pointer()
        .when(open, |s| s.bg(ink(0.12)))
        .hover(|s| s.bg(ink(0.10)))
        .child(div().relative().flex_none().w(px(wide)).h(px(high)).children(behind).child(picture))
        .children(many.then(|| div().text_size(px(text)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).child(w.count.to_string())))
        .on_click(move |e: &ClickEvent, _, cx| toggle(&click, Panel::Shots, left + f32::from(e.position().x) * scale, monitor, cx))
        .on_hover(move |on: &bool, _, cx| {
            over.update(cx, |h, _| {
                if let Some(w) = &mut h.shots.waiting {
                    w.over = *on;
                }
            });
        });
    let pill = ground.relative().overflow_hidden().child(body).child(handle(hand, hub, shot.path.clone()));
    let pill = if leaving {
        pill.with_animation(("shot-out", id), Animation::new(Duration::from_millis(220)).with_easing(ease_in_out), move |e, t| e.w(px(full * (1. - t))).opacity(1. - t)).into_any_element()
    } else if first {
        pill.with_animation(("shot-room", id), Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), move |e, t| e.w(px(full * t))).into_any_element()
    } else {
        pill.w(px(full)).into_any_element()
    };
    Some((pill, full))
}

#[derive(Clone, Copy, PartialEq)]
enum Sure {
    Delete(u64),
    Clear,
}

/// The panel.
pub struct Album {
    hub: Entity<Hub>,
    chosen: Option<u64>,
    /// The small picture below the pointer. It is shown large for as long as it is.
    over: Option<u64>,
    /// The settings instead of the pictures.
    settings: bool,
    /// What was clicked once and has to be clicked again.
    sure: Option<Sure>,
    /// What the button below the pointer does.
    hint: Option<&'static str>,
    /// The large picture that was asked for last.
    asked: Option<u64>,
    hand: Hand,
    list: UniformListScrollHandle,
    focus: FocusHandle,
}

fn date(when: [u32; 6], today: i64) -> String {
    let day = crate::day::days(when[0] as i32, when[1], when[2]);
    let time = format!("{:02}:{:02}", when[3], when[4]);
    match today - day {
        0 => format!("Today, {time}"),
        1 => format!("Yesterday, {time}"),
        _ => format!("{} {}, {time}", when[2], crate::day::MONTHS[(when[1] as usize + 11) % 12]),
    }
}

fn weight(bytes: u64) -> String {
    if bytes < 1 << 20 { format!("{} KB", bytes.div_ceil(1024)) } else { format!("{:.1} MB", bytes as f64 / 1_048_576.) }
}

/// How long a copy of ours still has.
fn left(at: SystemTime, hours: u32) -> String {
    let age = SystemTime::now().duration_since(at).unwrap_or_default().as_secs();
    match (hours as u64 * 3600).saturating_sub(age).div_ceil(60) {
        m if m > 48 * 60 => format!("goes in {} days", m / (24 * 60)),
        m if m > 90 => format!("goes in {} h", m / 60),
        m => format!("goes in {m} min"),
    }
}

fn keeping(hours: u32) -> &'static str {
    match hours {
        ..=1 => "an hour",
        ..=24 => "a day",
        _ => "a week",
    }
}

impl Album {
    pub fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |this: &mut Self, hub, cx| {
            let all = &hub.read(cx).shots.all;
            let there = |id: &u64| all.iter().any(|s| s.id == *id);
            this.chosen = this.chosen.filter(there).or(all.first().map(|s| s.id));
            this.over = this.over.filter(there);
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| this.hub.clone().update(cx, |h, cx| h.shots.close(cx))).detach();
        let chosen = hub.update(cx, |h, cx| {
            h.shots.open += 1;
            h.shots.ask.send(Do::Look);
            // They have been seen now.
            if let Some(w) = &mut h.shots.waiting {
                w.count = 1;
            }
            cx.notify();
            h.shots.all.first().map(|s| s.id)
        });
        let focus = cx.focus_handle();
        if !hub.read(cx).demo {
            window.focus(&focus, cx);
        }
        Self { hub, chosen, over: None, settings: false, sure: None, hint: None, asked: None, hand: Hand::default(), list: UniformListScrollHandle::new(), focus }
    }

    fn shown(&self, cx: &App) -> Option<Shot> {
        let id = self.over.or(self.chosen)?;
        self.hub.read(cx).shots.all.iter().find(|s| s.id == id).cloned()
    }

    fn send(&self, what: Do, cx: &App) {
        if crate::sys::desk::looking_only() {
            return;
        }
        self.hub.read(cx).shots.ask.send(what);
    }

    fn open(&self, s: &Shot, cx: &mut Context<Self>) {
        self.hub.read(cx).launch(&s.path.to_string_lossy(), false);
        close(&self.hub, cx);
    }

    /// A copy of ours goes at once. A file of the owner needs a second click.
    fn delete(&mut self, s: &Shot, cx: &mut Context<Self>) {
        if !s.own && self.sure != Some(Sure::Delete(s.id)) {
            self.sure = Some(Sure::Delete(s.id));
            return cx.notify();
        }
        self.sure = None;
        // The next one takes its place, so that several can go one after the other.
        let hub = self.hub.read(cx);
        let at = hub.shots.all.iter().position(|a| a.id == s.id).unwrap_or(0);
        self.chosen = hub.shots.all.get(at + 1).or(at.checked_sub(1).and_then(|i| hub.shots.all.get(i))).map(|s| s.id);
        self.send(Do::Delete(s.id), cx);
        cx.notify();
    }

    fn set(&self, f: impl FnOnce(&mut Conf), cx: &mut Context<Self>) {
        self.hub.update(cx, |h, cx| {
            f(&mut h.keep.shots);
            h.save();
            h.shots.ask.send(Do::Conf(h.keep.shots));
            if h.demo && !h.keep.shots.on {
                h.shots.hear(News::All(vec![]), &h.keep.shots, cx);
            }
            cx.notify();
        });
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = match e.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            "up" => -(ACROSS as isize),
            "down" => ACROSS as isize,
            _ => 0,
        };
        let Some(s) = self.shown(cx).filter(|_| !self.settings) else { return };
        let all = &self.hub.read(cx).shots.all;
        let at = all.iter().position(|a| a.id == s.id).unwrap_or(0);
        match e.keystroke.key.as_str() {
            _ if step != 0 => {
                if let Some(next) = at.checked_add_signed(step).and_then(|i| Some((i, all.get(i)?.id))) {
                    (self.chosen, self.over, self.sure) = (Some(next.1), None, None);
                    self.list.scroll_to_item(next.0 / ACROSS, ScrollStrategy::Top);
                    cx.notify();
                }
            }
            "enter" => self.open(&s, cx),
            "delete" => self.delete(&s, cx),
            "c" if e.keystroke.modifiers.control => self.send(Do::Copy(s.id), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn head(&self, cx: &mut Context<Self>) -> Div {
        let hub = self.hub.read(cx);
        let n = hub.shots.all.len();
        let about = match n {
            _ if self.settings => String::new(),
            0 => String::new(),
            1 => "1 picture".into(),
            n => format!("{n} pictures"),
        };
        div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(self.settings.then(|| button("pictures", "back", 30.).on_click(cx.listener(|this, _, _, cx| {
                this.settings = false;
                cx.notify();
            }))))
            .child(div().text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).child(if self.settings { "Screenshot settings" } else { "Screenshots" }))
            .child(note(about).flex_1())
            .children((!self.settings).then(|| button("settings", "gear", 32.).on_click(cx.listener(|this, _, _, cx| {
                (this.settings, this.sure, this.hint) = (true, None, None);
                cx.notify();
            }))))
            .child(chip("take", "New", true).pl(px(10.)).child(icon("screenshot", 16., rgb(0x061022).into())).flex_row_reverse().on_click(cx.listener(|this, _, _, cx| {
                after_close(&this.hub, cx, |h| h.launch("ms-screenclip:", false));
                if this.hub.read(cx).demo {
                    this.hub.update(cx, |h, cx| h.shots.pretend(cx));
                    cx.notify();
                }
            })))
    }

    /// The large picture. Until it was read, the small one stands in for it.
    fn large(&mut self, s: &Shot, scale: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let to = dib::inside(s.size, ((WIDE * scale) as u32, (LARGE * scale) as u32));
        if self.asked != Some(s.id) {
            self.asked = Some(s.id);
            let id = s.id;
            self.hub.update(cx, |h, cx| match h.shots.drawn {
                Some(draw) => {
                    if let Some(old) = h.shots.large.replace((id, paint(&draw(id, to.0, to.1)))) {
                        cx.drop_image(old.1, None);
                    }
                }
                None => h.shots.ask.send(Do::Large(id, to.0, to.1)),
            });
        }
        let shelf = &self.hub.read(cx).shots;
        let sharp = shelf.large.as_ref().filter(|l| l.0 == s.id).map(|l| l.1.clone());
        let p = sharp.or_else(|| shelf.tiles.get(&s.id).cloned());
        let (w, h) = (to.0 as f32 / scale, to.1 as f32 / scale);
        let open = s.clone();
        card()
            .id("large")
            .relative()
            .w_full()
            .h(px(LARGE))
            .min_h(px(120.))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .cursor_pointer()
            .children(p.map(|p| whole(p, size(px(w), px(h))).size_full()))
            .child(handle(&self.hand, &self.hub, s.path.clone()))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() > 1 {
                    this.open(&open, cx);
                }
            }))
    }

    /// What is known about the large picture, and what can be done with it.
    fn about(&self, s: &Shot, cx: &mut Context<Self>) -> Div {
        let hub = self.hub.read(cx);
        let what = if s.own { left(s.at, hub.keep.shots.hours) } else { "in your Screenshots folder".into() };
        let (sure, today) = (self.sure == Some(Sure::Delete(s.id)), hub.today());
        let below = match self.hint {
            _ if sure => "Click again to move your file to the Recycle Bin".into(),
            Some(h) => h.to_string(),
            None => format!("{} × {}, {}, {what}", s.size.0, s.size.1, weight(s.bytes)),
        };
        let act = |id: &'static str, symbol: &str, hint: &'static str, cx: &mut Context<Self>| {
            // Red until the pointer goes elsewhere.
            let red = || div().id(id).size(px(34.)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().bg(rgb(0xD9484D)).child(icon(symbol, 19., white()));
            if sure && id == "delete" { red() } else { button(id, symbol, 34.) }.on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.hint = Some(hint);
                } else if this.hint == Some(hint) {
                    this.hint = None;
                    this.sure = None;
                }
                cx.notify();
            }))
        };
        let (id, own, open, gone) = (s.id, s.own, s.clone(), s.clone());
        let trash = act("delete", "trash", if own { "Delete" } else { "Move to the Recycle Bin" }, cx).on_click(cx.listener(move |this, _, _, cx| this.delete(&gone, cx)));
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).truncate().child(date(s.when, today)))
                    .child(div().text_size(pt(12.)).text_color(ink(SOFT)).truncate().child(below)),
            )
            .child(act("copy", "copy", "Copy the picture", cx).on_click(cx.listener(move |this, _, _, cx| this.send(Do::Copy(id), cx))))
            .child(act("open", "open", "Open", cx).on_click(cx.listener(move |this, _, _, cx| this.open(&open, cx))))
            .child(act("folder", "folder", "Show in its folder", cx).on_click(cx.listener(move |this, _, _, cx| {
                this.send(Do::Folder(id), cx);
                close(&this.hub, cx);
            })))
            .children(own.then(|| act("save", "download", "Keep it in your Pictures folder", cx).on_click(cx.listener(move |this, _, _, cx| this.send(Do::Save(id), cx)))))
            .child(trash)
    }

    fn tile(&self, s: &Shot, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.hub.read(cx).shots.tiles.get(&s.id).cloned();
        let (id, open, chosen) = (s.id, s.clone(), self.chosen == Some(s.id));
        div()
            .id(("tile", id as usize))
            .relative()
            .flex_none()
            .w(px(TILE.0))
            .h(px(TILE.1))
            .rounded(px(10.))
            .bg(ink(0.05))
            .cursor_pointer()
            .children(p.map(|p| middle(p, 10.).absolute().inset_0().size_full()))
            // Above the picture, so that it is seen on every one.
            .child(div().absolute().inset_0().rounded(px(10.)).map(|d| if chosen { d.border_2().border_color(blue()) } else { d.border_1().border_color(ink(0.08)).hover(|d| d.border_color(ink(0.40))) }))
            .child(handle(&self.hand, &self.hub, s.path.clone()))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.over = Some(id);
                } else if this.over == Some(id) {
                    this.over = None;
                }
                this.sure = None;
                cx.notify();
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                this.chosen = Some(id);
                if e.click_count() > 1 {
                    this.open(&open, cx);
                }
                cx.notify();
            }))
    }

    fn grid(&self, cx: &mut Context<Self>) -> Div {
        let n = self.hub.read(cx).shots.all.len();
        let rows = n.div_ceil(ACROSS);
        let row = TILE.1 + GAP;
        let high = (rows as f32 * row - GAP).min(ROWS * row);
        let list = uniform_list("shots", rows, cx.processor(move |this: &mut Self, seen: Range<usize>, window, cx| {
            let scale = window.scale_factor();
            this.hub.update(cx, |h, cx| h.shots.see(seen.start * ACROSS..seen.end * ACROSS, scale, cx));
            seen.map(|r| {
                let all = &this.hub.read(cx).shots.all;
                let few: Vec<Shot> = all[(r * ACROSS).min(all.len())..((r + 1) * ACROSS).min(all.len())].to_vec();
                div().h(px(row)).flex().gap(px(GAP)).children(few.iter().map(|s| this.tile(s, cx)).collect::<Vec<_>>())
            })
            .collect::<Vec<_>>()
        }));
        div().w_full().h(px(high)).min_h(px(TILE.1)).child(list.track_scroll(&self.list).size_full())
    }

    fn foot(&self, cx: &mut Context<Self>) -> Div {
        let hub = self.hub.read(cx);
        let own = hub.shots.all.iter().filter(|s| s.own).count();
        let sure = self.sure == Some(Sure::Clear);
        let about = format!("Drag them into any program. Copies are kept for {}.", keeping(hub.keep.shots.hours));
        let clear = chip("clear", if sure { "Sure?" } else { "Clear all" }, sure).on_click(cx.listener(|this, _, _, cx| {
            if this.sure.replace(Sure::Clear) == Some(Sure::Clear) {
                this.sure = None;
                this.send(Do::Clear, cx);
            }
            cx.notify();
        }));
        div().h(px(30.)).flex_none().flex().items_center().gap(px(10.)).child(note(about).flex_1().min_w_0().truncate()).children((own > 0).then_some(clear))
    }

    /// Nothing to show, and what to do about it.
    fn nothing(&self, on: bool, cx: &mut Context<Self>) -> Div {
        let (head, text) = if on { ("No screenshots yet", "Press Win + Shift + S or Print Screen. The picture then waits on the bar, ready to be dragged into any program.") } else { ("Screenshots are off", "Turn them on, and every new one waits on the bar, ready to be dragged into any program.") };
        card()
            .flex()
            .flex_col()
            .items_center()
            .px(px(40.))
            .py(px(44.))
            .gap(px(8.))
            .child(icon("screenshot", 34., blue()))
            .child(div().pt(px(6.)).text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).child(head))
            .child(note(text).max_w(px(380.)).text_center())
            .children((!on).then(|| div().pt(px(8.)).child(chip("on", "Turn on", true).on_click(cx.listener(|this, _, _, cx| this.set(|c| c.on = true, cx))))))
    }

    /// A line with a name, what it means, and the choices for it.
    fn choice(&self, name: &'static str, about: &'static str, of: &[(&'static str, u32)], now: u32, set: fn(&mut Conf, u32), cx: &mut Context<Self>) -> Div {
        let parts = of.iter().map(|(label, v)| {
            let v = *v;
            div()
                .id((name, v as usize))
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .rounded(px(CORNER - 3.))
                .cursor_pointer()
                .text_size(pt(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .map(|d| if v == now { d.bg(blue()).text_color(rgb(0x061022)) } else { d.text_color(ink(SOFT)).hover(|s| s.bg(ink(0.07))) })
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| this.set(|c| set(c, v), cx)))
        });
        let parts = parts.collect::<Vec<_>>();
        div()
            .min_h(px(46.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(div().text_size(pt(13.)).child(name)).child(note(about)))
            .child(card().flex_none().h(px(36.)).p(px(3.)).flex().gap(px(3.)).children(parts))
    }

    fn choices(&self, cx: &mut Context<Self>) -> Div {
        let c = self.hub.read(cx).keep.shots;
        const SWITCH: &[(&str, u32)] = &[("Off", 0), ("On", 1)];
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.choice("Show screenshots", "On the bar, as soon as they are taken", SWITCH, c.on as u32, |c, v| c.on = v == 1, cx))
            .child(self.choice("On the bar for", "Then they are still here", &[("1 min", 1), ("5 min", 5), ("30 min", 30), ("Always", 0)], c.stay, |c, v| c.stay = v, cx))
            .child(self.choice("Keep copies for", "Your own files are never touched", &[("1 hour", 1), ("1 day", 24), ("1 week", 168)], c.hours, |c, v| c.hours = v, cx))
            .child(self.choice("Screenshots folder", "Show what Windows saves there, too", SWITCH, c.folder as u32, |c, v| c.folder = v == 1, cx))
    }
}

impl Render for Album {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().w_full().max_h_full().p(px(PAD)).flex().flex_col().gap(px(12.)).text_color(ink(TEXT)).track_focus(&self.focus).on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key(e, cx))).child(self.head(cx));
        if self.settings {
            return root.child(self.choices(cx));
        }
        let Some(s) = self.shown(cx) else {
            let on = self.hub.read(cx).keep.shots.on;
            return root.child(self.nothing(on, cx));
        };
        let large = self.large(&s, window.scale_factor(), cx);
        root.child(large).child(self.about(&s, cx)).child(self.grid(cx)).child(self.foot(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{date, left, weight};
    use std::time::{Duration, SystemTime};

    #[test]
    fn plain_words() {
        let today = crate::day::days(2026, 5, 14);
        assert_eq!(date([2026, 5, 14, 9, 5, 0], today), "Today, 09:05");
        assert_eq!(date([2026, 5, 13, 23, 59, 0], today), "Yesterday, 23:59");
        assert_eq!(date([2026, 4, 30, 1, 2, 0], today), "30 April, 01:02");
        assert_eq!((weight(1), weight(400 << 10), weight(5 << 19)), ("1 KB".into(), "400 KB".into(), "2.5 MB".into()));
        let ago = |minutes: u64| SystemTime::now() - Duration::from_secs(minutes * 60 + 1);
        assert_eq!(left(ago(0), 1), "goes in 60 min");
        assert_eq!(left(ago(60), 24), "goes in 23 h");
        assert_eq!(left(ago(0), 168), "goes in 7 days");
        assert_eq!(left(ago(9000), 24), "goes in 0 min");
    }
}
