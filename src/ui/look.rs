//! The editor for how everything looks. It stands above the bar, and whatever is clicked
//! there is what it changes.

use super::input::{InputEvent, TextInput};
use super::quick::grip;
use super::*;
use crate::hub::{Hub, Panel};
use crate::keep::Look;
use crate::looks::{COUNT, Element as Part, Knob, colour};
use std::rc::Rc;

const SIZE: (f32, f32) = (800., 640.);
/// From the lower edge of the screen to the editor. The highest bar and a label above it fit
/// below, so that the editor stays where it is while the bar grows.
pub const LIFT: f32 = 130.;
const LIST: f32 = 214.;
const ROW: f32 = 28.;

/// Colours that go well with the ground.
pub const COLOURS: [(&str, u32); 9] = [
    ("Dust", crate::looks::BLUE),
    ("Ice", 0x5CCBEA),
    ("Mint", 0x4FD1A5),
    ("Leaf", 0x9BD45F),
    ("Amber", 0xF2B45A),
    ("Coral", 0xFF8B73),
    ("Rose", 0xF277B6),
    ("Violet", 0xA993FF),
    ("Silver", 0xC4CEDC),
];

/// As large as it is made, or as the screen allows.
pub fn size(hub: &Hub) -> (f32, f32) {
    (SIZE.0.min(hub.screen.0 - 20.), SIZE.1.min(hub.screen.1 - LIFT - 10.))
}

pub struct Looks {
    hub: Entity<Hub>,
    focus: FocusHandle,
    hex: Entity<TextInput>,
    /// Whether a slider is held, for each size and for everything together.
    grips: Vec<Rc<Cell<bool>>>,
}

impl Looks {
    pub fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&hub, window, |this, hub, window, cx| {
            // The field follows, unless someone is writing in it.
            let now = hub.read(cx).keep.look.colour;
            let hex = this.hex.read(cx);
            if !hex.focus.is_focused(window) && colour(hex.text()) != Some(now) {
                this.hex.update(cx, |i, cx| i.set_text(&format!("#{now:06X}"), cx));
            }
            cx.notify();
        })
        .detach();
        let hex = cx.new(|cx| {
            let mut i = TextInput::new("#4C9DFF", false, cx);
            i.set_text(&format!("#{:06X}", hub.read(cx).keep.look.colour), cx);
            i
        });
        cx.subscribe(&hex, |this, hex, e: &InputEvent, cx| match e {
            InputEvent::Changed => {
                if let Some(c) = colour(hex.read(cx).text()) {
                    this.change(cx, move |l| l.colour = c);
                }
            }
            InputEvent::Enter => {}
            InputEvent::Escape => close(&this.hub, cx),
        })
        .detach();
        // A slider that was held when the editor closed is let go.
        cx.on_release(|this, cx| this.hub.update(cx, |h, cx| {
            h.pointed = None;
            h.hold(false, cx);
        }))
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { hub, focus, hex, grips: (0..=COUNT).map(|_| Rc::default()).collect() }
    }

    fn change(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Look)) {
        self.hub.update(cx, |h, cx| h.shape(f, cx));
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let writing = self.hex.read(cx).focus.is_focused(window);
        self.hub.update(cx, |h, cx| {
            let all: Vec<_> = Part::BAR.into_iter().chain(Part::PANELS).collect();
            let at = all.iter().position(|p| *p == h.picked).unwrap_or(0);
            match e.keystroke.key.as_str() {
                "z" if m.control => h.step_back(!m.shift, cx),
                "y" if m.control => h.step_back(false, cx),
                _ if writing => {}
                "up" => h.pick(all[at.saturating_sub(1)], cx),
                "down" => h.pick(all[(at + 1).min(all.len() - 1)], cx),
                k @ ("left" | "right") => {
                    if let Some(first) = h.picked.about().2.first() {
                        h.nudge(*first, if k == "left" { -1. } else { 1. }, cx);
                    }
                }
                _ => {}
            }
        });
    }

    /// A line to drag along. `part` and `normal` are places on it, 0..1.
    fn slider(&self, i: usize, part: f32, normal: f32, cx: &mut Context<Self>, f: fn(&mut Hub, usize, f32, &mut Context<Hub>)) -> Stateful<Div> {
        let grip = grip(&self.grips[i], &cx.entity(), move |this: &mut Self, at, done, cx| {
            this.hub.update(cx, |h, cx| {
                h.hold(true, cx);
                f(h, i, at, cx);
                if done {
                    h.hold(false, cx);
                }
            });
        });
        let held = self.grips[i].get();
        let thumb = if held { 18. } else { 14. };
        div()
            .id(("slider", i))
            .relative()
            .flex_1()
            .mx(px(8.))
            .h(px(ROW))
            .cursor_pointer()
            .child(div().absolute().left_0().right_0().top(px(12.)).h(px(4.)).rounded_full().bg(ink(0.13)))
            .child(div().absolute().left_0().top(px(12.)).h(px(4.)).w(relative(part)).rounded_full().bg(blue()))
            // Where it normally is.
            .child(div().absolute().left(relative(normal)).ml(px(-1.5)).top(px(22.)).size(px(3.)).rounded_full().bg(ink(0.34)))
            .child(div().absolute().left(relative(part)).ml(px(-thumb / 2.)).top(px((ROW - thumb) / 2.)).size(px(thumb)).rounded_full().bg(white()))
            .child(grip)
    }

    /// A size with its slider, its number and small steps.
    fn knob(&self, k: Knob, cx: &mut Context<Self>) -> Stateful<Div> {
        let (a, i) = (k.about(), k as usize);
        let v = self.hub.read(cx).keep.look.get(k);
        let place = |v: f32| (v - a.least) / (a.most - a.least);
        let part = self.hub.read(cx).picked;
        let slider = self.slider(i, place(v), place(a.normal), cx, move |h, i, at, cx| {
            if let Some(k) = h.picked.about().2.iter().copied().find(|k| *k as usize == i) {
                let a = k.about();
                h.turn(k, a.least + at * (a.most - a.least), cx);
            }
        });
        let step = |by: f32| cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx| this.hub.update(cx, |h, cx| h.nudge(k, by, cx)));
        let row = line(("knob", i), a.name).child(button(("less", i), "min", ROW).on_click(step(-1.)));
        row.child(slider).child(button(("more", i), "plus", ROW).on_click(step(1.))).child(number(k.say(v))).on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
            let up = f32::from(e.delta.pixel_delta(px(20.)).y);
            if up != 0. && this.hub.read(cx).picked == part {
                this.hub.update(cx, |h, cx| h.nudge(k, up.signum(), cx));
            }
        }))
    }

    /// A line with a name and the choices for it.
    fn choice(&self, name: &'static str, of: &[&'static str], now: usize, set: fn(&mut Look, usize), cx: &mut Context<Self>) -> Stateful<Div> {
        let parts = of.iter().enumerate().map(|(i, label)| segment((name, i), label, i == now).flex_1().on_click(cx.listener(move |this, _, _, cx| this.change(cx, |l| set(l, i)))));
        let parts = parts.collect::<Vec<_>>();
        line(name, name).child(segments().flex_1().children(parts))
    }

    /// Something that is shown or not.
    fn switch(&self, name: &'static str, on: bool, set: fn(&mut Look, bool), cx: &mut Context<Self>) -> Stateful<Div> {
        let knob = div().size(px(16.)).rounded_full().bg(if on { rgb(0x061022).into() } else { ink(0.8) });
        let track = div().w(px(38.)).h(px(22.)).p(px(3.)).flex_none().flex().rounded_full().map(|d| if on { d.justify_end().bg(blue()) } else { d.bg(ink(0.16)) }).child(knob);
        div()
            .id(name)
            .h(px(34.))
            .px(px(10.))
            .mx(px(-10.))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .rounded(px(9.))
            .cursor_pointer()
            .hover(|s| s.bg(ink(0.05)))
            .text_size(pt(13.))
            .child(name)
            .child(track)
            .on_click(cx.listener(move |this, _, _, cx| this.change(cx, |l| set(l, !on))))
    }

    fn list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let (picked, pointed) = (hub.picked, hub.pointed);
        let row = |p: Part| {
            let (name, symbol, _) = p.about();
            let on = p == picked;
            div()
                .id(name)
                .h(px(ROW))
                .px(px(9.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.))
                .rounded(px(9.))
                .cursor_pointer()
                .map(|d| if on { d.bg(blue().opacity(0.18)) } else if pointed == Some(p) { d.bg(ink(0.07)) } else { d })
                .child(icon(symbol, 16., if on { blue() } else { ink(SOFT) }))
                .child(div().flex_1().min_w_0().truncate().text_size(pt(12.5)).text_color(ink(if on { TEXT } else { 0.82 })).child(name))
                .on_hover(cx.listener(move |this, on: &bool, _, cx| this.hub.update(cx, |h, cx| h.point(p, *on, cx))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.hub.update(cx, |h, cx| h.pick(p, cx));
                }))
        };
        let head = |t: &'static str| div().flex_none().px(px(9.)).pb(px(4.)).text_size(pt(11.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(FAINT)).child(t);
        div()
            .id("elements")
            .w(px(LIST))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(head("On the bar"))
            .children(Part::BAR.map(row))
            .child(head("Panels").pt(px(9.)))
            .children(Part::PANELS.map(row))
    }

    /// Everything that can be changed about the chosen element.
    fn controls(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let (part, l) = (hub.picked, hub.keep.look);
        let (name, symbol, knobs) = part.about();
        let touched = l.reset(part) != l;
        let full = hub.crowded.contains(&part);
        let panel = match part {
            Part::Menu => Some(Panel::Start),
            Part::Day => Some(Panel::Day),
            Part::Quick => Some(Panel::Quick),
            _ => None,
        };
        // A panel is never larger than its screen, whatever the slider says.
        let limit = panel.as_ref().filter(|p| **p != Panel::Start).map(|p| hub.zoom(p) * 100.).filter(|z| z.round() < l.get(knobs[0]));
        let head = div()
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.))
            .child(icon(symbol, 18., blue()))
            .child(div().flex_1().text_size(pt(14.5)).font_weight(FontWeight::SEMIBOLD).child(name))
            .when(touched, |d| d.child(chip("reset", "Reset", false).on_click(cx.listener(move |this, _, _, cx| this.change(cx, |l| *l = l.reset(part))))));
        let mut rows: Vec<AnyElement> = knobs.iter().map(|k| self.knob(*k, cx).into_any_element()).collect();
        let mut add = |e: Stateful<Div>| rows.push(e.into_any_element());
        match part {
            Part::Load => add(self.switch("Show processor and memory", l.load, |l, on| l.load = on, cx)),
            Part::Programs => add(self.choice("Stand", &["In the middle", "On the left"], l.left as usize, |l, i| l.left = i == 1, cx)),
            Part::Shot => {
                add(self.switch("Show the newest screenshot", l.shot, |l, on| l.shot = on, cx));
                rows.push(note("It stands on the bar for a while after you took it.").into_any_element());
            }
            Part::Song => add(self.switch("Show the song", l.song, |l, on| l.song = on, cx)),
            Part::Tray => {
                add(self.switch("Show the arrow that folds them", l.arrow, |l, on| l.arrow = on, cx));
                add(self.switch("Unfolded", l.tray, |l, on| l.tray = on, cx));
            }
            Part::Status => add(self.switch("Show how full the battery is", l.battery, |l, on| l.battery = on, cx)),
            Part::Clock => {
                add(self.switch("Show the date", l.date, |l, on| l.date = on, cx));
                add(self.switch("Show seconds", l.seconds, |l, on| l.seconds = on, cx));
            }
            Part::Waves => add(self.choice("Move", &["Off", "With music", "Always"], l.waves as usize, |l, i| l.waves = i as u8, cx)),
            _ => {}
        }
        if part == Part::Colour {
            rows.push(self.colours(l.colour, cx).into_any_element());
        }
        if part == Part::Text {
            rows.push(note("For the start menu, the day, quick settings and this editor.").into_any_element());
        }
        if let Some(p) = panel {
            rows.push(self.preview(p, cx).into_any_element());
        }
        if let Some(z) = limit {
            rows.push(note(format!("This screen has room for {:.0} %.", z)).into_any_element());
        }
        if full {
            rows.push(note("The bar is full, so there is no room for all of this right now.").into_any_element());
        }
        card().id("controls").flex_1().min_w_0().h_full().px(px(18.)).py(px(14.)).flex().flex_col().gap(px(8.)).overflow_y_scroll().child(head).children(rows)
    }

    fn colours(&self, now: u32, cx: &mut Context<Self>) -> Div {
        let swatches = COLOURS.map(|(name, c)| {
            let dot = div().size(px(30.)).rounded_full().bg(rgb(c)).flex().items_center().justify_center().when(c == now, |d| d.child(icon("check", 18., rgb(0x061022).into())));
            div()
                .id(name)
                .w(px(52.))
                .py(px(7.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .rounded(px(10.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(0.06)))
                .child(dot)
                .child(div().text_size(pt(11.)).text_color(ink(if c == now { TEXT } else { SOFT })).child(name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.change(cx, |l| l.colour = c);
                }))
        });
        let focus = self.hex.read(cx).focus.clone();
        let field = div()
            .id("hex")
            .w(px(150.))
            .h(px(36.))
            .px(px(11.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(CORNER - 2.))
            .bg(ink(0.07))
            .text_size(pt(13.))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
            .child(div().size(px(14.)).flex_none().rounded(px(4.)).bg(blue()))
            .child(self.hex.clone());
        div().flex().flex_col().gap(px(14.)).child(div().mx(px(-6.)).flex().flex_wrap().children(swatches)).child(div().flex().items_center().gap(px(12.)).child(field).child(note("Or any other. Dark ones are shown lighter.")))
    }

    /// The panel on a small screen, because the real one cannot be open beside the editor.
    fn preview(&self, panel: Panel, cx: &mut Context<Self>) -> Div {
        let hub = self.hub.read(cx);
        let (screen, high) = (hub.screen, hub.keep.look.high());
        let k = (230. / screen.0).min(132. / screen.1);
        let (w, h) = sheet::measure(hub, &panel);
        let ground = div().relative().flex_none().w(px(screen.0 * k)).h(px(screen.1 * k)).rounded(px(7.)).bg(ink(0.07)).overflow_hidden();
        let shown = div().absolute().bottom(px((high + 6.) * k)).w(px(w * k)).h(px(h * k)).rounded(px(3.)).bg(blue().opacity(0.30)).border_1().border_color(blue());
        let shown = if panel == Panel::Start { shown.left(px(10. * k)) } else { shown.right(px(10. * k)) };
        let open = chip("open", "Open it", false).on_click(cx.listener(move |this, _, _, cx| {
            let Some(o) = this.hub.read(cx).open.clone() else { return };
            let x = if panel == Panel::Start { 0. } else { 1e6 };
            toggle(&this.hub, panel.clone(), x, o.monitor, cx);
        }));
        let about = div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(10.)).child(note("This is how much of the screen it takes.").w_full()).child(open);
        div().pt(px(6.)).flex().items_center().gap(px(16.)).child(ground.child(div().absolute().left_0().right_0().bottom_0().h(px(high * k)).bg(ink(0.16))).child(shown)).child(about)
    }
}

/// The start of a line with something to change.
fn line(id: impl Into<ElementId>, name: &'static str) -> Stateful<Div> {
    div().id(id).h(px(36.)).flex_none().flex().items_center().gap(px(6.)).child(div().w(px(104.)).flex_none().truncate().text_size(pt(13.)).child(name))
}

fn number(text: String) -> Div {
    div().w(px(62.)).flex_none().text_right().whitespace_nowrap().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).child(text)
}

fn segments() -> Div {
    div().h(px(34.)).p(px(3.)).flex().flex_none().gap(px(2.)).rounded(px(CORNER - 1.)).bg(ink(0.06))
}

fn segment(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    let d = div().id(id).h_full().px(px(12.)).flex().items_center().justify_center().whitespace_nowrap().rounded(px(CORNER - 4.)).cursor_pointer().text_size(pt(12.)).font_weight(FontWeight::SEMIBOLD).child(label);
    if on { d.bg(blue()).text_color(rgb(0x061022)) } else { d.text_color(ink(SOFT)).hover(|s| s.bg(ink(0.07))) }
}

impl Render for Looks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let (l, (back, ahead)) = (hub.keep.look, hub.steps.any());
        let bar = Knob::Bar.about();
        let presets = l.presets().into_iter().enumerate().map(|(i, (name, to))| segment(("preset", i), name, to == l).on_click(cx.listener(move |this, _, _, cx| this.change(cx, |l| *l = to))));
        let presets = segments().children(presets.collect::<Vec<_>>());
        let arrow = |id: &'static str, on: bool| button(id, id, 32.).when(!on, |d| d.opacity(0.32));
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(pt(15.5)).font_weight(FontWeight::SEMIBOLD).child("Make it yours"))
                    .child(note("Click anything on the bar, or turn the wheel over it.").truncate()),
            )
            .child(presets)
            .child(div().w(px(6.)))
            .child(arrow("undo", back).on_click(cx.listener(|this, _, _, cx| this.hub.update(cx, |h, cx| h.step_back(true, cx)))))
            .child(arrow("redo", ahead).on_click(cx.listener(|this, _, _, cx| this.hub.update(cx, |h, cx| h.step_back(false, cx)))))
            .child(button("close", "close", 32.).on_click(cx.listener(|this, _, _, cx| close(&this.hub, cx))));
        let place = |high: f32| (high - bar.least) / (bar.most - bar.least);
        let all = self.slider(COUNT, place(l.high()), place(bar.normal), cx, |h, _, at, cx| {
            let bar = Knob::Bar.about();
            h.resize_all((bar.least + at * (bar.most - bar.least)) / 0.48, cx);
        });
        let step = |by: f32| cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx| this.hub.update(cx, |h, cx| h.resize_all((h.keep.look.high() + by) / 0.48, cx)));
        let everything = line("everything", "Everything")
            .px(px(18.))
            .gap(px(6.))
            .child(button("smaller", "min", ROW).on_click(step(-2.)))
            .child(all)
            .child(button("bigger", "plus", ROW).on_click(step(2.)))
            .child(number(format!("{:.0} %", l.whole())))
            .child(div().w(px(8.)))
            .child(chip("reset-all", "Reset all", false).on_click(cx.listener(|this, _, _, cx| this.change(cx, |l| *l = l.fresh()))));
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_color(ink(TEXT))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(head)
            .child(div().flex_1().min_h_0().flex().gap(px(14.)).child(self.list(cx)).child(self.controls(cx)))
            .child(everything)
    }
}
