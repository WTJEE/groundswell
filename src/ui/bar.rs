//! The bar.

use super::fit::{Fit, Want};
use super::flow::{Mark, Unfold};
use super::*;
use crate::hub::{Group, Hub, Panel};
use crate::keep::Look;
use crate::looks::{Element as Part, Knob};
use crate::sea;
use crate::sys::{audio, desk::Screen, media};
use crate::sys::tray;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One bar on one screen: the waves behind, everything else in front.
pub struct Bar {
    hub: Entity<Hub>,
    deck: Entity<Deck>,
    /// Its name in the sea.
    number: u64,
}

impl Bar {
    pub fn new(hub: Entity<Hub>, screen: Screen, cx: &mut Context<Self>) -> Self {
        let tide = hub.read(cx).tide.clone();
        cx.observe(&tide, |_, _, cx| cx.notify()).detach();
        let deck = cx.new(|cx| Deck::new(hub.clone(), screen, cx));
        // Everything else is the matter of the deck.
        let mut waves = hub.read(cx).keep.look.waves;
        cx.observe(&hub, move |_, hub, cx| {
            if std::mem::replace(&mut waves, hub.read(cx).keep.look.waves) != waves {
                cx.notify();
            }
        })
        .detach();
        let number = cx.entity_id().as_u64();
        cx.on_release(move |_, _| sea::leave(number)).detach();
        Self { hub, deck, number }
    }

    /// The same bar gets another place.
    pub fn refit(&self, screen: Screen, cx: &mut Context<Self>) {
        self.deck.update(cx, |d, cx| {
            (d.wide, d.least) = room(&screen);
            d.screen = screen;
            cx.notify();
        });
        cx.notify();
    }
}

/// Width of a bar on this screen, and the height it has in any case, in points.
fn room(s: &Screen) -> (f32, f32) {
    ((s.all[2] - s.all[0]) as f32 / s.scale, (s.all[3] - s.top - s.more) as f32 / s.scale)
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let (waves, tide, editing, demo) = (hub.keep.look.waves > 0, hub.tide.clone(), hub.editing(), hub.demo);
        // In the stage the bar is a part of a larger window, and an edited one has room to grow.
        let deck = self.deck.read(cx);
        let (w, h, changing) = (deck.wide, deck.high(), deck.changing);
        let scale = window.scale_factor();
        // Mostly they lie on a layer below this one and move without us.
        let layered = !demo && sea::there();
        if layered && let Some(window) = sheet::hwnd(window) {
            sea::stand(sea::Place { bar: self.number, window: window.0 as isize, scale, high: h, shore: false });
        }
        let waves = waves && !layered;
        let wave = waves.then(|| {
            let (wave, old) = tide.update(cx, |t, _| t.show(w, h, scale, changing));
            old.into_iter().for_each(|p| cx.drop_image(p, None));
            wave
        });
        // Dark enough for the dust and for every word on it, whatever picture lies behind.
        let veil = waves.then(|| div().absolute().left_0().bottom_0().w_full().h(px(h)).bg(linear_gradient(180., linear_color_stop(ground().opacity(0.34), 0.), linear_color_stop(ground().opacity(0.74), 1.))));
        div()
            .size_full()
            .relative()
            .font_family("Inter")
            // Above the bar there is nothing while it is edited, so a click there ends that.
            .when(editing, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| close(&this.hub, cx))))
            .children(veil)
            .children(wave.map(|p| picture(p, 0.).absolute().left_0().bottom_0().w_full().h(px(h))))
            .child(AnyView::from(self.deck.clone()).cached(StyleRefinement::default().absolute().inset_0().size_full()))
    }
}

/// Buttons and numbers, drawn again only when one of them changed.
struct Deck {
    hub: Entity<Hub>,
    screen: Screen,
    wide: f32,
    /// The bar is at least this high, because that much is kept free on this screen anyway.
    least: f32,
    /// How it looks now, on the way to how it should look.
    look: Look,
    changing: bool,
    fit: Fit,
    /// The program below the pointer.
    over: Option<String>,
    /// Where the programs stand.
    middles: Rc<RefCell<HashMap<String, Pixels>>>,
    moves: HashMap<String, Move>,
    drawn: Instant,
    unfold: Unfold,
    mark: Mark,
    /// The screenshot that is held down.
    shot: shots::Hand,
}

/// Where the movements of an icon stand.
#[derive(Default)]
struct Move {
    /// Lifted by the pointer, 0..1.
    lift: f32,
    /// Length of the line below it.
    mark: f32,
    /// When it was clicked.
    hop: Option<Instant>,
}

impl Move {
    const HOP: f32 = 0.34;

    /// Goes on for `dt` seconds. Says whether there is more to come.
    fn step(&mut self, over: bool, mark: f32, dt: f32) -> bool {
        let near = |v: &mut f32, to: f32, close: f32, speed: f32| {
            *v += (to - *v) * (1.0 - (-dt * speed).exp());
            let more = (to - *v).abs() > close;
            if !more {
                *v = to;
            }
            more
        };
        let more = near(&mut self.lift, if over { 1.0 } else { 0.0 }, 0.01, 20.0) | near(&mut self.mark, mark, 0.2, 16.0);
        self.hop = self.hop.filter(|h| h.elapsed().as_secs_f32() < Self::HOP);
        more || self.hop.is_some()
    }

    /// Size and height above its place, in parts of the icon.
    fn pose(&self) -> (f32, f32) {
        let hop = self.hop.map_or(0.0, |h| (h.elapsed().as_secs_f32() / Self::HOP).min(1.0));
        let down = (hop * std::f32::consts::PI).sin() * (1.0 - hop);
        (1.0 + 0.17 * self.lift - 0.30 * down, 0.07 * self.lift)
    }
}

impl Deck {
    fn new(hub: Entity<Hub>, screen: Screen, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let (wide, least) = room(&screen);
        let look = hub.read(cx).keep.look;
        let unfold = Unfold::new(look.tray);
        Self { hub, screen, wide, least, look, changing: false, fit: Fit::default(), over: None, middles: Default::default(), moves: HashMap::new(), drawn: Instant::now(), unfold, mark: Mark::default(), shot: Default::default() }
    }

    fn toggle(&mut self, panel: Panel, x: Pixels, cx: &mut Context<Self>) {
        cards::calm(cx);
        toggle(&self.hub, panel, self.on_screen(x), self.screen.monitor, cx);
    }

    fn peeking(&self, cx: &App) -> Option<String> {
        self.hub.read(cx).open.as_ref().and_then(|o| match &o.panel {
            Panel::Peek(id) => Some(id.clone()),
            Panel::Song => Some(song::KEY.into()),
            _ => None,
        })
    }

    /// Shows the windows of a program once the pointer rests on it, and hides them once it left.
    fn hover(&mut self, id: String, on: bool, x: Pixels, cx: &mut Context<Self>) {
        if on {
            self.over = Some(id.clone());
        } else if self.over.as_ref() == Some(&id) {
            self.over = None;
        }
        cx.notify();
        cards::hover(&self.hub, &id, on, self.on_screen(self.middle(&id, x)), self.screen.monitor, cx);
    }

    /// The middle of an icon, or else where the pointer is.
    fn middle(&self, id: &str, x: Pixels) -> Pixels {
        self.middles.borrow().get(id).copied().unwrap_or(x)
    }

    /// Notes where a program stands on the bar.
    fn measured(&self, id: &str) -> impl IntoElement + use<> {
        let (all, id) = (self.middles.clone(), id.to_string());
        canvas(move |b, _, _| _ = all.borrow_mut().insert(id, b.center().x), |_, _, _, _| ()).absolute().size_full()
    }

    fn on_screen(&self, x: Pixels) -> f32 {
        self.screen.all[0] as f32 + f32::from(x) * self.screen.scale
    }

    fn press(&mut self, g: &Group, new: bool, x: Pixels, cx: &mut Context<Self>) {
        cards::calm(cx);
        self.moves.entry(g.id.clone()).or_default().hop = Some(Instant::now());
        cx.notify();
        let hub = self.hub.read(cx);
        match (&g.windows[..], &g.open) {
            ([], Some(open)) => hub.launch(open, false),
            (_, Some(open)) if new => hub.launch(open, false),
            ([w], _) if g.front && !w.minimized => hub.minimize_window(w.hwnd),
            ([w], _) => hub.show_window(w.hwnd),
            ([_, ..], _) => {
                // Several windows: the choice stays open.
                if self.peeking(cx).as_ref() != Some(&g.id) {
                    self.toggle(Panel::Peek(g.id.clone()), self.middle(&g.id, x), cx);
                }
                return;
            }
            _ => {}
        }
        if self.peeking(cx).is_some() {
            close(&self.hub, cx);
        }
    }

    fn high(&self) -> f32 {
        self.look.high().max(self.least)
    }

    /// Height of what stands on the bar.
    fn inner(&self) -> f32 {
        self.look.inner()
    }

    /// While the bar is edited, a click on a part of it chooses that part and the wheel changes its size.
    fn part(&self, part: Part, body: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        if !hub.editing() {
            return body.into_any_element();
        }
        let (picked, pointed, unit) = (hub.picked == part, hub.pointed == Some(part), self.look.unit());
        let first = part.about().2[0];
        let round = self.look.corner(self.inner());
        let line = if picked { blue() } else { ink(if pointed { 0.55 } else { 0. }) };
        // The mark of what is chosen steps back while the pointer is over something else.
        let named = pointed || picked && hub.pointed.is_none();
        let name = || {
            let value = div().text_color(blue()).child(first.say(hub.keep.look.get(first)));
            let label = div().flex_none().h(px(26.)).px(px(10.)).flex().items_center().gap(px(7.)).rounded(px(9.)).bg(ground()).border_1().border_color(ink(0.16)).whitespace_nowrap().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).child(part.name()).child(value);
            let row = div().absolute().left_0().right_0().bottom(px(self.inner() + 7.)).flex();
            // At the ends of the bar the label stays on the screen.
            match part {
                Part::Start => row.justify_start(),
                Part::Clock => row.justify_end(),
                _ => row.justify_center(),
            }
            .child(label)
        };
        let cover = div()
            .id(("part", part as usize))
            .absolute()
            .top(px(-2.))
            .bottom(px(-2.))
            .left(px(-2.))
            .right(px(-2.))
            .rounded(px((round + 2.).min(self.inner() / 2. + 2.)))
            .border_2()
            .border_color(line)
            .when(picked, |d| d.bg(blue().opacity(0.10)))
            .occlude()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.hub.update(cx, |h, cx| h.point(part, *on, cx))))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.hub.update(cx, |h, cx| h.pick(part, cx));
            }))
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                this.wheel(first, e, cx);
            }));
        div().relative().flex_none().flex().items_center().h(px(self.inner())).rounded(px(round * unit.min(1.))).child(body).child(cover).when(named, |d| d.child(name())).into_any_element()
    }

    fn wheel(&mut self, k: Knob, e: &ScrollEvent, cx: &mut Context<Self>) {
        let up = f32::from(e.delta.pixel_delta(px(20.)).y);
        if up != 0. {
            self.hub.update(cx, |h, cx| h.nudge(k, up.signum(), cx));
        }
    }

    /// Something that stands on the bar.
    fn pill(&self) -> Div {
        let h = self.inner();
        div().h(px(h)).flex().flex_none().items_center().rounded(px(self.look.corner(h))).bg(ground().opacity(if self.look.waves > 0 { 0.5 } else { 0.97 })).border_1().border_color(ink(0.09)).occlude()
    }

    fn program(&self, g: Group, picture: Option<crate::hub::Pair>, wide: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let h = self.inner() - 2.0;
        let (side, unit) = (self.fit.icon, self.look.unit());
        let (size, up, line) = self.moves.get(&g.id).map_or((1.0, 0.0, 0.0), |m| (m.pose().0, m.pose().1, m.mark));
        let open = self.hub.read(cx).open.as_ref().is_some_and(|o| matches!(&o.panel, Panel::Menu(Some(id)) | Panel::Peek(id) if *id == g.id));
        let mark = (line > 0.5).then_some((line, if g.front { blue() } else { ink(0.55) }));
        let id = SharedString::from(g.id.clone());
        let (a, b, c, d) = (g.clone(), g.clone(), g.id.clone(), g.id.clone());
        div()
            .id(id)
            .w(px(wide))
            .h(px(h - 2.0))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(self.look.corner(h - 2.0).min(10. * unit)))
            .cursor_pointer()
            .when(g.front || open, |s| s.bg(ink(0.10)))
            .hover(|s| s.bg(ink(0.13)))
            .active(|s| s.bg(ink(0.18)))
            .child(self.measured(&g.id))
            .child(match picture {
                Some(p) => canvas(|_, _, _| (), move |b, _, window, _| {
                    // On whole pixels, or the icon turns soft.
                    let k = window.scale_factor();
                    let snap = |v: Pixels| px((f32::from(v) * k).round() / k);
                    let made = p.0.size(0).width.0 as f32;
                    if size == 1.0 && up == 0.0 && (made - f32::from(b.size.width) * k).abs() < 1.0 {
                        let b = Bounds::new(point(snap(b.origin.x), snap(b.origin.y)), b.size);
                        _ = window.paint_image(b, b, Corners::default(), p.0, 0, false);
                    } else {
                        let (mid, full) = (b.center(), b.size.width * size);
                        let b = Bounds::new(point(mid.x - full / 2.0, mid.y - b.size.height * up - full / 2.0), gpui::size(full, full));
                        _ = window.paint_image(b, b, Corners::default(), p.1, 0, false);
                    }
                })
                .size(px(side))
                .into_any_element(),
                None if crate::app::symbol(&g.id).is_some() => crate::app::tile(crate::app::symbol(&g.id).unwrap_or_default(), side * size).into_any_element(),
                None => div().size(px(side)).rounded(px(7.)).bg(ink(0.12)).flex().items_center().justify_center().text_size(px(side * 0.5)).font_weight(FontWeight::BOLD).child(g.name.chars().next().unwrap_or('?').to_uppercase().to_string()).into_any_element(),
            })
            .children(mark.map(|(w, colour)| div().absolute().bottom(px(1.)).left(px((wide - w * unit) / 2.0)).w(px(w * unit)).h(px(2.5 * unit)).rounded_full().bg(colour)))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| this.press(&a, e.modifiers().shift, e.position().x, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press(&b, true, e.position.x, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.toggle(Panel::Menu(Some(c.clone())), e.position.x, cx);
            }))
            .on_hover(cx.listener(move |this, on: &bool, window, cx| this.hover(d.clone(), *on, window.mouse_position().x, cx)))
    }
}

/// How busy the processor was, as a line.
fn curve(load: Vec<f32>, size: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        if load.len() < 2 {
            return;
        }
        let at = |i: usize| point(b.left() + b.size.width * (i as f32 / (load.len() - 1) as f32), b.bottom() - px(1.) - (b.size.height - px(2.)) * load[i].clamp(0.0, 1.0));
        let mut line = PathBuilder::stroke(px(1.5 * size));
        line.move_to(at(0));
        for i in 1..load.len() {
            let (p, q) = (at(i - 1), at(i));
            let mid = (p.x + q.x) / 2.0;
            line.cubic_bezier_to(q, point(mid, p.y), point(mid, q.y));
        }
        if let Ok(p) = line.build() {
            window.paint_path(p, blue());
        }
    })
    .w(px(46. * size))
    .h(px(16. * size))
}

/// A ring that is full at 1.
fn ring(part: f32, colour: Hsla, size: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let (r, mid) = (b.size.width / 2.0 - px(1.5 * size), b.center());
        let mut arc = |from: f32, to: f32, colour: Hsla| {
            let at = |t: f32| point(mid.x + r * (t * std::f32::consts::TAU).sin(), mid.y - r * (t * std::f32::consts::TAU).cos());
            let mut p = PathBuilder::stroke(px(2.5 * size));
            p.move_to(at(from));
            for i in 1..=36 {
                p.line_to(at(from + (to - from) * i as f32 / 36.0));
            }
            if let Ok(p) = p.build() {
                window.paint_path(p, colour);
            }
        };
        arc(0.0, 1.0, ink(0.14));
        arc(0.0, part.clamp(0.02, 1.0), colour);
    })
    .size(px(17. * size))
}

fn words(text: impl Into<SharedString>, size: f32) -> Div {
    div().text_size(px(size)).line_height(relative(1.3)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).whitespace_nowrap().child(text.into())
}

pub fn volume_icon(s: &audio::Sound) -> &'static str {
    if s.mute || s.volume <= 0.0 { "mute" } else { "volume" }
}

impl Render for Deck {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (run, running) = self.mark.step();
        let (shown, unfolding) = self.unfold.step(self.hub.read(cx).keep.look.tray);
        let dt = self.drawn.elapsed().as_secs_f32().min(0.017);
        self.drawn = Instant::now();
        let hub = self.hub.read(cx);
        self.changing = self.look.follow(&hub.keep.look, dt);
        let look = self.look;
        let editing = hub.editing();
        let (inner, unit) = (self.inner(), look.unit());
        let open = |p: &Panel| hub.open.as_ref().is_some_and(|o| o.panel == *p && o.monitor == self.screen.monitor);
        let part = |id: &'static str, on: bool| div().id(id).h(px(inner - 6.0)).px(px(9. * unit)).flex().flex_none().items_center().gap(px(8. * unit)).rounded(px(look.corner(inner - 6.0))).cursor_pointer().when(on, |s| s.bg(ink(0.12))).hover(|s| s.bg(ink(0.10))).active(|s| s.bg(ink(0.16)));

        let begin = self.pill().px(px(2.)).child(
            div()
                .id("start")
                .size(px(inner - 6.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(look.corner(inner - 6.0)))
                .cursor_pointer()
                .when(open(&Panel::Start), |s| s.bg(blue().opacity(0.22)))
                .hover(|s| s.bg(blue().opacity(0.22)))
                .active(|s| s.bg(blue().opacity(0.32)))
                .child(Mark::draw(run, look.start()))
                .on_hover(cx.listener(|this, on: &bool, _, cx| {
                    if *on {
                        this.mark.stir();
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mark.stir();
                    this.toggle(Panel::Start, px(0.), cx);
                })),
        );

        let s = hub.stats.clone();
        let tight = |v: f32| if v > 0.9 { rgb(0xF2B45A).into() } else { blue() };
        let (load_text, load_unit) = (look.load_text(), look.load() / 17.);
        let load = |curved: bool| self.pill().px(px(3.)).child(
            part("load", false)
                .gap(px(9. * unit))
                .child(icon("chip", look.load(), ink(SOFT)))
                .child(words(format!("{:.0}%", s.cpu * 100.0), load_text).w(px(load_text * 2.64)))
                .when(curved, |d| d.child(curve(hub.load.iter().copied().collect(), load_unit)))
                .child(div().w(px(1.)).h(px(14. * unit)).bg(ink(0.12)))
                .child(ring(s.memory, tight(s.memory), load_unit))
                .child(words(format!("{:.0} GB", s.memory_used), load_text))
                .on_click(cx.listener(|this, _, _, cx| {
                    close(&this.hub, cx);
                    this.hub.read(cx).launch("groundswell:--tasks", false);
                })),
        );

        let groups = hub.groups();
        let pictures: Vec<_> = groups.iter().map(|g| hub.icon(&g.id, g.open.as_deref())).collect();

        // Who edits the bar wants to see the song on it, even while nothing plays.
        let example = || media::Media { title: "Title of a song".into(), artist: String::new(), cover: None, playing: false, position: 30., length: 90., at: Instant::now() };
        let playing = hub.media.clone().or_else(|| editing.then(example)).filter(|_| look.song);
        let title = playing.as_ref().map(|m| m.title.clone()).unwrap_or_default();
        let song = |longest: f32| playing.clone().map(|m| {
            let length = m.length.max(1.0);
            let done = (m.now() / length) as f32;
            let press = inner - 8.0;
            self.pill()
                .pl(px(5. * unit))
                .pr(px(5. * unit))
                .gap(px(4. * unit))
                .relative()
                .overflow_hidden()
                .child(
                    part("song", false)
                        .pl(px(0.))
                        .child(match hub.cover.clone() {
                            Some(p) => picture(p, look.corner(look.cover())).size(px(look.cover())).into_any_element(),
                            None => div().size(px(look.cover())).flex().items_center().justify_center().child(icon("songs", look.cover() * 0.5, blue())).into_any_element(),
                        })
                        // A new title comes up from below.
                        .child(words(m.title.clone(), look.song_text()).relative().max_w(px(longest)).overflow_hidden().text_ellipsis().with_animation(ElementId::Name(format!("title {}", m.title).into()), Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()), |d, t| d.opacity(t).top(px(9. * (1. - t)))))
                        .on_hover(cx.listener(|this, on: &bool, window, cx| this.hover(song::KEY.into(), *on, window.mouse_position().x, cx)))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx))),
                )
                .child(button("play", if m.playing { "pause" } else { "play" }, press).on_click(cx.listener(|this, _, _, cx| _ = this.hub.read(cx).player.send(media::Do::Toggle))))
                .child(button("next", "next", press).on_click(cx.listener(|this, _, _, cx| _ = this.hub.read(cx).player.send(media::Do::Next))))
                .child(div().absolute().left(px(14. * unit)).right(px(14. * unit)).bottom(px(0.)).h(px(1.5 * unit)).child(div().h_full().w(relative(done)).rounded_full().bg(blue())))
        });

        let message = if let Some(c) = hub.colour {
            Some((div().size(px(15. * unit)).rounded(px(5. * unit)).border_1().border_color(ink(0.3)).bg(rgb(u32::from_be_bytes([0, c[0], c[1], c[2]]))).into_any_element(), format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])))
        } else if let Some((symbol, text, _)) = &hub.notice {
            Some((icon(symbol, 16. * unit, blue()).into_any_element(), text.clone()))
        } else {
            hub.timer.as_ref().map(|t| (icon("clock", 16. * unit, blue()).into_any_element(), crate::day::short(t.left().ceil())))
        };
        let message_text = message.as_ref().map(|m| m.1.clone());

        let state = part("state", open(&Panel::Quick))
            .child(icon(if s.network.as_ref().is_some_and(|n| n.1) { "wifi" } else { "cable" }, look.status(), ink(if s.network.is_some() { 0.86 } else { 0.35 })))
            .child(icon(volume_icon(&hub.sound), look.status(), ink(0.86)))
            .children(s.battery.filter(|_| look.battery).map(|b| words(format!("{:.0}%", b.0 * 100.0), look.status_text())))
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.toggle(Panel::Quick, e.position().x, cx)))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                // By how far it turned: a touchpad tells of many tiny steps, and some go sideways.
                let lines = e.delta.pixel_delta(px(20.)).y / px(20.);
                if lines == 0. {
                    return;
                }
                this.hub.update(cx, |h, cx| {
                    h.sound.volume = (h.sound.volume + 0.02 * lines.clamp(-3., 3.)).clamp(0.0, 1.0);
                    _ = h.audio.send(audio::Do::Volume(h.sound.volume));
                    cx.notify();
                });
            }));
        let c = hub.clock;
        let day = crate::day::DAYS[crate::day::weekday(hub.today())];
        let date = format!("{} {}", &day[..3], c[2]);
        let time = if look.seconds { format!("{:02}:{:02}:{:02}", c[3], c[4], c[5]) } else { format!("{:02}:{:02}", c[3], c[4]) };
        let clock = part("clock", open(&Panel::Day))
            .children(look.date.then(|| words(date.clone(), look.date_text()).font_weight(FontWeight::NORMAL).text_color(ink(SOFT))))
            .child(words(time.clone(), look.clock()))
            .on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx)));
        // Unfolds the icons of what runs in the background, right here on the bar.
        let unfolded = look.tray;
        let arrow = button("tray", if unfolded { "right" } else { "back" }, inner - 8.0).on_click(cx.listener(move |this, _, _, cx| {
            cards::calm(cx);
            close(&this.hub, cx);
            this.hub.update(cx, |h, cx| h.set_look(|l| l.tray = !unfolded, cx));
        }));
        let arrow = (!hub.tray.is_empty() && look.arrow).then_some(arrow);
        // A cell for each small icon, never higher than what it stands on.
        let cell = (look.small() + 13. * unit).min(inner - 4.);
        let each = cell + 1.;

        // What there is room for.
        let measure = |text: &str, size: f32, weight: FontWeight| {
            // As wide as it gets, so that nothing moves with every second.
            let text: SharedString = text.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>().into();
            let run = TextRun { len: text.len(), font: Font { weight, ..font("Inter") }, color: white(), background_color: None, underline: None, strikethrough: None };
            f32::from(window.text_system().shape_line(text, px(size), &[run], None).width).ceil() + 1.
        };
        let (bold, normal, gap) = (FontWeight::SEMIBOLD, FontWeight::NORMAL, 8. * unit);
        let pads = 18. * unit;
        let words_min = 3.5 * look.song_text();
        let battery = s.battery.filter(|_| look.battery).map_or(0., |b| gap + measure(&format!("{:.0}%", b.0 * 100.), look.status_text(), bold));
        let dated = if look.date { gap + measure(&date, look.date_text(), normal) } else { 0. };
        let folder = if arrow.is_some() { inner - 7. } else { 0. };
        let shot = if look.shot { shots::pill(self.pill().px(px(1.)), &look, self.changing, self.screen.monitor, self.screen.all[0] as f32, self.screen.scale, &self.shot, &self.hub, cx) } else { None };
        let want = Want {
            wide: self.wide - 16.,
            gap: 8.,
            start: inner,
            load: look.load.then(|| 8. + pads + look.load() + load_text * 2.64 + 1. + 17. * load_unit + measure(&format!("{:.0} GB", s.memory_used), load_text, bold) + 36. * unit),
            curve: 46. * load_unit + 9. * unit,
            programs: groups.len(),
            icon: look.icon(),
            space: look.space(),
            edge: 10. * unit + 2.,
            seam: 2. * unit,
            song: playing.as_ref().map(|_| 2. + 10. * unit + pads / 2. + look.cover() + gap + 2. * (inner - 8.) + 8. * unit),
            title: (measure(&title, look.song_text(), bold).min(look.title()), words_min),
            message: message_text.as_ref().map(|t| (8. + pads + 16. * unit + gap, measure(t, 13.75 * unit, bold).min(220. * unit))),
            small: (if shown > 0. { hub.tray.len() } else { 0 }, each),
            right: 8. + shot.as_ref().map_or(0., |s| 8. + s.1) + folder + 2. * pads + 2. * look.status() + gap + battery + dated + measure(&time, look.clock(), bold) + 2.,
            middle: !look.left,
        };
        let fit = want.fit();
        let crowded: Vec<Part> = [(Part::Load, look.load && !fit.load), (Part::Song, playing.is_some() && !fit.song), (Part::Tray, fit.small < want.small.0)].into_iter().filter(|p| p.1).map(|p| p.0).collect();
        // Every screen has other room. The editor tells about the one it is on.
        let news = editing && hub.open.as_ref().is_some_and(|o| o.monitor == self.screen.monitor) && crowded != hub.crowded;
        let message = message.map(|(symbol, text)| {
            self.pill().border_color(blue().opacity(0.45)).px(px(3.)).child(part("message", false).child(symbol).when(fit.words > 0., |d| d.child(words(text, 13.75 * unit).max_w(px(fit.words)).overflow_hidden().text_ellipsis())).on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx))))
        });
        let song = if fit.song { song(fit.title) } else { None };
        let load = fit.load.then(|| load(fit.curve));

        let many = if shown > 0. { fit.small } else { 0 };
        let small: Vec<_> = hub.tray.iter().take(many).cloned().collect();
        let small = small.into_iter().enumerate().map(|(i, (item, picture))| {
            let there = Unfold::icon(shown, i, many);
            let (key, target) = (item.key.clone(), item.target);
            div()
                .id(SharedString::from(item.key))
                .size(px(cell))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(look.corner(cell).min(9. * unit)))
                .cursor_pointer()
                .hover(|s| s.bg(ink(0.11)))
                .active(|s| s.bg(ink(0.17)))
                .opacity(there)
                .relative()
                .child(self.measured(&key))
                .child(super::picture(picture, 0.).size(px(look.small() * (0.55 + 0.45 * there))))
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    cards::calm(cx);
                    close(&this.hub, cx);
                    tray::press(target, if e.click_count() > 1 { tray::Press::Double } else { tray::Press::Left });
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    cards::calm(cx);
                    close(&this.hub, cx);
                }))
                // Its menu would vanish again if it came before the button is up.
                .on_mouse_up(MouseButton::Right, move |_, _, _| tray::press(target, tray::Press::Right))
                .on_hover(cx.listener(move |this, on: &bool, window, cx| this.hover(key.clone(), *on, window.mouse_position().x, cx)))
        });
        let small = small.collect::<Vec<_>>();
        // The icons keep their place beside the clock while the room for them grows.
        let small = (many > 0).then(|| {
            let row = div().absolute().right_0().h_full().flex().items_center().gap(px(1.)).children(small);
            div().relative().flex_none().h_full().w(px(Unfold::width(shown, each * many as f32))).overflow_hidden().child(row).children(unfolding.then(|| Unfold::dust(shown, many, each)))
        });

        if news {
            let hub = self.hub.downgrade();
            cx.defer(move |cx| _ = hub.update(cx, |h, cx| {
                h.crowded = crowded;
                cx.notify();
            }));
        }

        // Icons on their way.
        self.moves.retain(|id, _| groups.iter().any(|g| g.id == *id));
        let mut more = running || unfolding || self.changing;
        for g in &groups {
            let mark = match (g.windows.len(), g.front) {
                (0, _) => 0.0,
                (_, true) => 16.0,
                (1, _) => 5.0,
                _ => 10.0,
            };
            more |= self.moves.entry(g.id.clone()).or_default().step(self.over.as_ref() == Some(&g.id), mark, dt);
        }
        if more {
            window.request_animation_frame();
        }

        self.fit = fit;
        // The bar as a whole, chosen or under the pointer.
        let frame = editing.then(|| self.hub.read(cx)).and_then(|h| if h.picked == Part::Bar { Some(blue().opacity(0.8)) } else if h.pointed == Some(Part::Bar) { Some(ink(0.4)) } else { None });
        // Many programs move closer together before any of them disappears.
        let wide = fit.icon + fit.space;
        let full = want.edge + groups.len() as f32 * (wide + want.seam) - want.seam;
        let programs = self.pill().px(px(5. * unit)).gap(px(2. * unit)).when(fit.programs + 1. < full, |d| d.w(px(fit.programs)).overflow_hidden()).children(groups.into_iter().zip(pictures).map(|(g, p)| self.program(g, p, wide, cx)).collect::<Vec<_>>());
        let (begin, programs) = (self.part(Part::Start, begin, cx), self.part(Part::Programs, programs, cx));
        let load = load.map(|l| self.part(Part::Load, l, cx));
        let song = song.map(|s| self.part(Part::Song, s, cx));
        let shot = shot.map(|s| self.part(Part::Shot, s.0, cx));
        // Edited, the arrow and its icons are one thing.
        let (arrow, small) = if editing && (arrow.is_some() || small.is_some()) {
            (Some(self.part(Part::Tray, div().h_full().flex().items_center().gap(px(1.)).children(arrow).children(small), cx)), None)
        } else {
            (arrow.map(IntoElement::into_any_element), small)
        };
        let (state, clock) = (self.part(Part::Status, state, cx), self.part(Part::Clock, clock, cx));
        // Each side takes at least what is in it, so that programs leave the middle before they are covered.
        let side = |right: bool| div().flex_1().flex().items_center().gap(px(8.)).when(right, |d| d.justify_end());
        div()
            .id("deck")
            .absolute()
            .left_0()
            .bottom_0()
            .w_full()
            .h(px(self.high()))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                cards::calm(cx);
                if editing {
                    // The bar itself is chosen like everything on it.
                    cx.stop_propagation();
                    return this.hub.update(cx, |h, cx| h.pick(Part::Bar, cx));
                }
                close(&this.hub, cx);
            }))
            .when(editing, |d| d.on_hover(cx.listener(|this, on: &bool, _, cx| this.hub.update(cx, |h, cx| h.point(Part::Bar, *on, cx)))).cursor_pointer())
            .children(frame.map(|line| div().absolute().top_0().bottom_0().left_0().right_0().border_2().rounded(px(look.corner(inner).min(14.))).border_color(line)))
            .when(editing, |d| d.on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.wheel(Knob::Bar, e, cx))))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _, cx| this.toggle(Panel::Menu(None), e.position.x, cx)))
            .map(|d| {
                if look.left { d.child(begin).child(programs).children(load) } else { d.child(side(false).child(begin).children(load)).child(programs) }
            })
            .child(side(true).children(message).children(shot).children(song).child(self.pill().px(px(3.)).gap(px(1.)).children(arrow).children(small).child(state).child(clock)))
    }
}

