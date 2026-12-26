//! The bar.

use super::*;
use crate::hub::{Group, Hub, Panel};
use crate::sys::{audio, desk::Screen, media};
use std::sync::Arc;
use std::time::Duration;

/// One bar on one screen: the waves behind, everything else in front.
pub struct Bar {
    hub: Entity<Hub>,
    deck: Entity<Deck>,
    wave: Option<(Arc<RenderImage>, [f32; 3])>,
    fresh: bool,
}

impl Bar {
    pub fn new(hub: Entity<Hub>, screen: Screen, cx: &mut Context<Self>) -> Self {
        let tide = hub.read(cx).tide.clone();
        cx.observe(&tide, |this, tide, cx| {
            // Still water needs no new picture.
            if !tide.read(cx).calm() || this.fresh {
                this.fresh = !tide.read(cx).calm();
                this.wave = this.wave.take().map(|w| (w.0, [-1.0, w.1[1], w.1[2]]));
                cx.notify();
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(w) = this.wave.take() {
                cx.drop_image(w.0, None);
            }
        })
        .detach();
        let deck = cx.new(|cx| Deck::new(hub.clone(), screen, cx));
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        Self { hub, deck, wave: None, fresh: true }
    }
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let (dust, tide) = (hub.keep.dust, hub.tide.clone());
        // In the stage the bar is a part of a larger window.
        let (w, h) = self.deck.read(cx).size;
        let want = [w, h, window.scale_factor()];
        if dust && self.wave.as_ref().is_none_or(|x| x.1 != want) {
            let next = tide.update(cx, |t, _| t.draw(want[0], want[1], want[2]));
            if let Some(old) = self.wave.replace((next, want)) {
                cx.drop_image(old.0, None);
            }
        }
        let wave = self.wave.as_ref().filter(|_| dust).map(|w| w.0.clone());
        div()
            .size_full()
            .relative()
            .font_family("Inter")
            .children(wave.map(|p| picture(p, 0.).absolute().inset_0()))
            .child(AnyView::from(self.deck.clone()).cached(StyleRefinement::default().absolute().inset_0().size_full()))
    }
}

/// Buttons and numbers, drawn again only when one of them changed.
struct Deck {
    hub: Entity<Hub>,
    screen: Screen,
    size: (f32, f32),
    /// The program below the pointer. The number tells later timers whether they still matter.
    over: Option<String>,
    turn: usize,
}

impl Deck {
    fn new(hub: Entity<Hub>, screen: Screen, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let size = ((screen.all[2] - screen.all[0]) as f32 / screen.scale, (screen.all[3] - screen.top) as f32 / screen.scale);
        Self { hub, screen, size, over: None, turn: 0 }
    }

    fn toggle(&mut self, panel: Panel, x: Pixels, cx: &mut Context<Self>) {
        self.turn += 1;
        let x = self.screen.all[0] as f32 + f32::from(x) * self.screen.scale;
        toggle(&self.hub, panel, x, self.screen.monitor, cx);
    }

    fn peeking(&self, cx: &App) -> Option<String> {
        self.hub.read(cx).open.as_ref().and_then(|o| if let Panel::Peek(id) = &o.panel { Some(id.clone()) } else { None })
    }

    /// Shows the windows of a program once the pointer rests on it, and hides them once it left.
    fn hover(&mut self, id: String, on: bool, x: Pixels, cx: &mut Context<Self>) {
        if on {
            self.over = Some(id);
        } else if self.over.as_ref() == Some(&id) {
            self.over = None;
        }
        self.turn += 1;
        let turn = self.turn;
        let open = self.peeking(cx).is_some();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(if open { 130 } else { 420 })).await;
            loop {
                let again = this.update(cx, |this, cx| {
                    if this.turn != turn {
                        return false;
                    }
                    let busy = this.hub.read(cx).open.as_ref().is_some_and(|o| !matches!(o.panel, Panel::Peek(_)));
                    match (&this.over, this.peeking(cx)) {
                        _ if busy => false,
                        (Some(id), now) if now.as_ref() != Some(id) => {
                            let panel = Panel::Peek(id.clone());
                            this.toggle(panel, x, cx);
                            false
                        }
                        (None, Some(_)) => {
                            let hub = this.hub.clone();
                            if sheet::pointer_inside(&hub, cx) {
                                return true;
                            }
                            close(&hub, cx);
                            false
                        }
                        _ => false,
                    }
                });
                if !again.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(180)).await;
            }
        })
        .detach();
    }

    fn press(&mut self, g: &Group, new: bool, x: Pixels, cx: &mut Context<Self>) {
        self.turn += 1;
        let hub = self.hub.read(cx);
        match (&g.windows[..], &g.open) {
            ([], Some(open)) => hub.launch(open, false),
            (_, Some(open)) if new => hub.launch(open, false),
            ([w], _) if g.front && !w.minimized => hub.minimize_window(w.hwnd),
            ([w], _) => hub.show_window(w.hwnd),
            ([_, ..], _) => {
                // Several windows: the choice stays open.
                if self.peeking(cx).as_ref() != Some(&g.id) {
                    self.toggle(Panel::Peek(g.id.clone()), x, cx);
                }
                return;
            }
            _ => {}
        }
        if self.peeking(cx).is_some() {
            close(&self.hub, cx);
        }
    }

    /// Something that stands on the bar.
    fn pill(&self) -> Div {
        let h = self.size.1 - 6.0;
        div().h(px(h)).flex().flex_none().items_center().rounded(px(h / 2.0)).bg(ground().opacity(0.97)).border_1().border_color(ink(0.09)).occlude()
    }

    fn program(&self, g: Group, picture: Option<crate::hub::Pair>, wide: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let h = self.size.1 - 8.0;
        let side = if self.size.1 >= 46.0 { 26.0 } else { 22.0 };
        let open = self.hub.read(cx).open.as_ref().is_some_and(|o| matches!(&o.panel, Panel::Menu(Some(id)) | Panel::Peek(id) if *id == g.id));
        let mark = match (g.windows.len(), g.front) {
            (0, _) => None,
            (_, true) => Some((14.0, blue())),
            (1, _) => Some((4.0, ink(0.55))),
            _ => Some((9.0, ink(0.55))),
        };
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
            .rounded(px(10.))
            .cursor_pointer()
            .when(g.front || open, |s| s.bg(ink(0.10)))
            .hover(|s| s.bg(ink(0.13)))
            .active(|s| s.bg(ink(0.18)))
            .child(match picture {
                Some(p) => canvas(|_, _, _| (), move |b, _, window, _| {
                    // On whole pixels, or the icon turns soft.
                    let k = window.scale_factor();
                    let snap = |v: Pixels| px((f32::from(v) * k).round() / k);
                    let b = Bounds::new(point(snap(b.origin.x), snap(b.origin.y)), b.size);
                    _ = window.paint_image(b, b, Corners::default(), p.0, 0, false);
                })
                .size(px(side))
                .into_any_element(),
                None => div().size(px(side)).rounded(px(7.)).bg(ink(0.12)).flex().items_center().justify_center().text_size(px(12.)).font_weight(FontWeight::BOLD).child(g.name.chars().next().unwrap_or('?').to_uppercase().to_string()).into_any_element(),
            })
            .children(mark.map(|(w, colour)| div().absolute().bottom(px(1.)).left(px((wide - w) / 2.0)).w(px(w)).h(px(2.5)).rounded_full().bg(colour)))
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
fn curve(load: Vec<f32>) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        if load.len() < 2 {
            return;
        }
        let at = |i: usize| point(b.left() + b.size.width * (i as f32 / (load.len() - 1) as f32), b.bottom() - px(1.) - (b.size.height - px(2.)) * load[i].clamp(0.0, 1.0));
        let mut line = PathBuilder::stroke(px(1.5));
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
    .w(px(46.))
    .h(px(16.))
}

/// A ring that is full at 1.
fn ring(part: f32, colour: Hsla) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let (r, mid) = (b.size.width / 2.0 - px(1.5), b.center());
        let mut arc = |from: f32, to: f32, colour: Hsla| {
            let at = |t: f32| point(mid.x + r * (t * std::f32::consts::TAU).sin(), mid.y - r * (t * std::f32::consts::TAU).cos());
            let mut p = PathBuilder::stroke(px(2.5));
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
    .size(px(17.))
}

fn words(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).whitespace_nowrap().child(text.into())
}

pub fn volume_icon(s: &audio::Sound) -> &'static str {
    if s.mute || s.volume <= 0.0 { "mute" } else { "volume" }
}

impl Render for Deck {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let (w, h) = self.size;
        let inner = h - 6.0;
        let roomy = w >= 1500.0;
        let open = |p: &Panel| hub.open.as_ref().is_some_and(|o| o.panel == *p && o.monitor == self.screen.monitor);
        let part = |id: &'static str, on: bool| div().id(id).h(px(inner - 6.0)).px(px(9.)).flex().items_center().gap(px(8.)).rounded_full().cursor_pointer().when(on, |s| s.bg(ink(0.12))).hover(|s| s.bg(ink(0.10))).active(|s| s.bg(ink(0.16)));

        let begin = self.pill().px(px(2.)).child(
            div()
                .id("start")
                .size(px(inner - 6.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .when(open(&Panel::Start), |s| s.bg(blue().opacity(0.22)))
                .hover(|s| s.bg(blue().opacity(0.22)))
                .active(|s| s.bg(blue().opacity(0.32)))
                .child(icon("wave", 20., blue()))
                .on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Start, px(0.), cx))),
        );

        let s = hub.stats.clone();
        let tight = |v: f32| if v > 0.9 { rgb(0xF2B45A).into() } else { blue() };
        let load = self.pill().px(px(3.)).child(
            part("load", false)
                .gap(px(9.))
                .child(icon("chip", 16., ink(SOFT)))
                .child(words(format!("{:.0}%", s.cpu * 100.0)).w(px(31.)))
                .when(roomy, |d| d.child(curve(hub.load.iter().copied().collect())))
                .child(div().w(px(1.)).h(px(14.)).bg(ink(0.12)))
                .child(ring(s.memory, tight(s.memory)))
                .child(words(format!("{:.0} GB", s.memory_used)))
                .on_click(cx.listener(|this, _, _, cx| {
                    close(&this.hub, cx);
                    this.hub.read(cx).launch("taskmgr", false);
                })),
        );

        let groups = hub.groups();
        let pictures: Vec<_> = groups.iter().map(|g| hub.icon(&g.id, g.open.as_deref())).collect();
        // Many programs move closer together before any of them disappears.
        let wide = ((w - if roomy { 1080.0 } else { 760.0 }) / groups.len().max(1) as f32).clamp(28.0, if h >= 46.0 { 44.0 } else { 38.0 });

        let song = hub.media.clone().filter(|_| roomy).map(|m| {
            let length = m.length.max(1.0);
            let done = (m.now() / length) as f32;
            self.pill()
                .pl(px(5.))
                .pr(px(5.))
                .gap(px(4.))
                .relative()
                .overflow_hidden()
                .child(
                    part("song", false)
                        .pl(px(0.))
                        .child(match hub.cover.clone() {
                            Some(p) => picture(p, inner).size(px(inner - 10.)).into_any_element(),
                            None => div().size(px(inner - 10.)).flex().items_center().justify_center().child(icon("songs", 15., blue())).into_any_element(),
                        })
                        .child(words(m.title.clone()).max_w(px(150.)).overflow_hidden().text_ellipsis())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx))),
                )
                .child(button("play", if m.playing { "pause" } else { "play" }, inner - 8.0).on_click(cx.listener(|this, _, _, cx| _ = this.hub.read(cx).player.send(media::Do::Toggle))))
                .child(button("next", "next", inner - 8.0).on_click(cx.listener(|this, _, _, cx| _ = this.hub.read(cx).player.send(media::Do::Next))))
                .child(div().absolute().left(px(14.)).right(px(14.)).bottom(px(0.)).h(px(1.5)).child(div().h_full().w(relative(done)).rounded_full().bg(blue())))
        });

        let message = if let Some(c) = hub.colour {
            Some((div().size(px(15.)).rounded(px(5.)).border_1().border_color(ink(0.3)).bg(rgb(u32::from_be_bytes([0, c[0], c[1], c[2]]))).into_any_element(), format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])))
        } else if let Some((symbol, text, _)) = &hub.notice {
            Some((icon(symbol, 16., blue()).into_any_element(), text.clone()))
        } else {
            hub.timer.as_ref().map(|t| (icon("clock", 16., blue()).into_any_element(), crate::day::short(t.left().ceil())))
        };
        let message = message.map(|(symbol, text)| {
            self.pill().border_color(blue().opacity(0.45)).px(px(3.)).child(part("message", false).child(symbol).child(words(text).max_w(px(220.)).overflow_hidden().text_ellipsis()).on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx))))
        });

        let state = part("state", open(&Panel::Quick))
            .child(icon(if s.network.as_ref().is_some_and(|n| n.1) { "wifi" } else { "cable" }, 16., ink(if s.network.is_some() { 0.86 } else { 0.35 })))
            .child(icon(volume_icon(&hub.sound), 16., ink(0.86)))
            .children(s.battery.map(|b| words(format!("{:.0}%", b.0 * 100.0))))
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| this.toggle(Panel::Quick, e.position().x, cx)))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let up = f32::from(e.delta.pixel_delta(px(20.)).y);
                this.hub.update(cx, |h, cx| {
                    h.sound.volume = (h.sound.volume + 0.02 * up.signum()).clamp(0.0, 1.0);
                    _ = h.audio.send(audio::Do::Volume(h.sound.volume));
                    cx.notify();
                });
            }));
        let c = hub.clock;
        let day = crate::day::DAYS[crate::day::weekday(hub.today())];
        let clock = part("clock", open(&Panel::Day))
            .child(div().text_size(px(12.5)).text_color(ink(SOFT)).whitespace_nowrap().child(format!("{} {}", &day[..3], c[2])))
            .child(words(format!("{:02}:{:02}", c[3], c[4])))
            .on_click(cx.listener(|this, _, _, cx| this.toggle(Panel::Day, px(1e5), cx)));
        let tray = button("tray", "expand", inner - 8.0).on_click(cx.listener(|this, _, _, cx| sheet::reveal(&this.hub, cx)));

        let programs = self.pill().px(px(5.)).gap(px(2.)).children(groups.into_iter().zip(pictures).map(|(g, p)| self.program(g, p, wide, cx)).collect::<Vec<_>>());
        let side = |right: bool| div().flex_1().min_w_0().flex().items_center().gap(px(8.)).when(right, |d| d.justify_end());
        div()
            .id("deck")
            .size_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.turn += 1;
                close(&this.hub, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _, cx| this.toggle(Panel::Menu(None), e.position.x, cx)))
            .child(side(false).child(begin).child(load))
            .child(programs)
            .child(side(true).children(message).children(song).child(self.pill().px(px(3.)).gap(px(1.)).child(tray).child(state).child(clock)))
    }
}

