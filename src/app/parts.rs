//! Pieces that Tasks and the Cleaner share.

use crate::ui::*;
use std::cell::Cell;
use std::rc::Rc;

/// For what cannot be undone.
pub fn ember() -> Hsla {
    rgb(0xE5604C).into()
}

/// One of a few pages or views, all of them in sight.
pub fn tabs<V: 'static>(id: &'static str, of: &[(&'static str, &'static str)], now: usize, cx: &mut Context<V>, pick: fn(&mut V, usize, &mut Window, &mut Context<V>)) -> Div {
    let one = |(i, (symbol, label)): (usize, &(&'static str, &'static str))| {
        let on = i == now;
        div()
            .id((id, i))
            .h_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(CORNER - 3.))
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(pt(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .map(|d| if on { d.bg(ink(0.11)) } else { d.text_color(ink(SOFT)).hover(|s| s.bg(ink(0.05))) })
            .child(icon(symbol, 16., if on { blue() } else { ink(SOFT) }))
            .child(*label)
            .on_click(cx.listener(move |v, _, window, cx| pick(v, i, window, cx)))
    };
    let all = of.iter().enumerate().map(one).collect::<Vec<_>>();
    card().h(px(38.)).flex_none().p(px(3.)).flex().gap(px(3.)).children(all)
}

/// A button for what cannot be undone.
pub fn danger(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    chip(id, label, false).bg(ember()).hover(|s| s.bg(ember().opacity(0.86))).text_color(rgb(0x1A0604))
}

/// A button that cannot be used now. Whoever puts it there says why beside it.
pub fn dull(label: impl Into<SharedString>) -> Div {
    div().h(px(30.)).px(px(12.)).flex().flex_none().items_center().rounded_full().bg(ink(0.04)).text_size(pt(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink(0.32)).child(label.into())
}

/// A switch. Without `able` it only shows how things are.
pub fn switch(id: impl Into<ElementId>, on: bool, able: bool) -> Stateful<Div> {
    let knob = if on { rgb(0x061022).into() } else { ink(if able { 0.72 } else { 0.38 }) };
    div()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .flex_none()
        .p(px(3.))
        .flex()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .bg(if on { blue().opacity(if able { 1. } else { 0.4 }) } else { ink(0.12) })
        .when(able, |d| d.cursor_pointer().hover(|s| s.opacity(0.88)))
        .child(div().size(px(16.)).rounded_full().bg(knob))
}

/// A box to tick.
pub fn tick(on: bool, able: bool) -> Div {
    let d = div().size(px(20.)).flex_none().flex().items_center().justify_center().rounded(px(6.));
    match (on, able) {
        (true, true) => d.bg(blue()).child(icon("check", 14., rgb(0x061022).into())),
        (_, true) => d.border_1().border_color(ink(0.30)),
        _ => d.border_1().border_color(ink(0.12)),
    }
}

/// How full something is.
pub fn meter(part: f32, colour: Hsla, high: f32) -> Div {
    div().w_full().h(px(high)).rounded_full().bg(ink(0.08)).child(div().h_full().rounded_full().bg(colour).w(relative(part.clamp(0.006, 1.))))
}

/// The last while as a line, the newest at the right. `most` is what reaches the top, and
/// `long` is how many values the whole width holds.
pub fn curve(values: Vec<f32>, most: f32, long: usize, colour: Hsla, filled: bool, wide: f32) -> Canvas<()> {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let n = values.len();
        if n < 2 {
            return;
        }
        let step = b.size.width / (long.max(2) - 1) as f32;
        let high = b.size.height - px(wide + 1.);
        let at = |i: usize| point(b.right() - step * (n - 1 - i) as f32, b.bottom() - px(wide / 2. + 0.5) - high * (values[i] / most).clamp(0.0, 1.0));
        let trace = |p: &mut PathBuilder| {
            for i in 1..n {
                let (p0, p1) = (at(i - 1), at(i));
                // A line at rest needs no curves.
                if p0.y == p1.y {
                    p.line_to(p1);
                } else {
                    let mid = (p0.x + p1.x) / 2.0;
                    p.cubic_bezier_to(p1, point(mid, p0.y), point(mid, p1.y));
                }
            }
        };
        window.with_content_mask(Some(ContentMask { bounds: b, ..Default::default() }), |window| {
            if filled {
                let mut p = PathBuilder::fill();
                p.move_to(point(at(0).x, b.bottom()));
                p.line_to(at(0));
                trace(&mut p);
                p.line_to(point(at(n - 1).x, b.bottom()));
                p.close();
                if let Ok(p) = p.build() {
                    window.paint_path(p, colour.opacity(0.12));
                }
            }
            let mut p = PathBuilder::stroke(px(wide));
            p.move_to(at(0));
            trace(&mut p);
            if let Ok(p) = p.build() {
                window.paint_path(p, colour);
            }
        });
    })
}

/// A thin bar at the right that shows how far a list is, and can be dragged.
pub fn scroller(at: &ScrollHandle, held: &Rc<Cell<Option<Pixels>>>) -> Canvas<Hitbox> {
    let (at, held) = (at.clone(), held.clone());
    let place = move |b: Bounds<Pixels>, at: &ScrollHandle| {
        let most = at.max_offset().y;
        if most <= px(1.) {
            return None;
        }
        let high = (b.size.height * (b.size.height / (b.size.height + most))).max(px(32.));
        let way = b.size.height - high;
        Some((Bounds::new(point(b.right() - px(7.), b.top() + way * (-at.offset().y / most).clamp(0., 1.)), size(px(4.), high)), way, most))
    };
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |b, hitbox, window, _| {
            let Some((thumb, way, most)) = place(b, &at) else { return };
            let near = hitbox.is_hovered(window) || held.get().is_some();
            window.paint_quad(fill(thumb, ink(if near { 0.34 } else { 0.16 })).corner_radii(px(2.)));
            window.on_mouse_event({
                let (at, held, hitbox) = (at.clone(), held.clone(), hitbox.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                        let on = e.position.y >= thumb.top() && e.position.y <= thumb.bottom();
                        let grip = if on { e.position.y - thumb.top() } else { thumb.size.height / 2. };
                        held.set(Some(grip));
                        at.set_offset(point(at.offset().x, -most * ((e.position.y - grip - b.top()) / way).clamp(0., 1.)));
                        window.refresh();
                        cx.stop_propagation();
                    }
                }
            });
            window.on_mouse_event({
                let (at, held) = (at.clone(), held.clone());
                let over = Cell::new(hitbox.is_hovered(window));
                move |e: &MouseMoveEvent, phase, window, _| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    if let Some(grip) = held.get() {
                        if e.dragging() {
                            at.set_offset(point(at.offset().x, -most * ((e.position.y - grip - b.top()) / way).clamp(0., 1.)));
                        } else {
                            held.set(None);
                        }
                        window.refresh();
                    } else if over.replace(hitbox.is_hovered(window)) != hitbox.is_hovered(window) {
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, window, _| {
                if held.take().is_some() {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .right_0()
    .top_0()
    .w(px(10.))
    .h_full()
}

/// Dims what is behind and puts a question in the middle. Clicks beside it do nothing, so that
/// nobody answers by accident.
pub fn question(symbol: &str, title: impl Into<SharedString>, body: Vec<AnyElement>, buttons: Vec<AnyElement>) -> impl IntoElement {
    let card = div()
        .w(px(470.))
        .max_h(relative(0.9))
        .p(px(22.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(ROUND - 2.))
        .bg(rgb(0x181B21))
        .border_1()
        .border_color(ink(0.09))
        .shadow(vec![BoxShadow { color: black().opacity(0.5), offset: point(px(0.), px(14.)), blur_radius: px(44.), spread_radius: px(0.), inset: false }])
        .child(div().flex_none().flex().items_center().gap(px(10.)).child(icon(symbol, 20., ember())).child(div().text_size(pt(16.)).font_weight(FontWeight::SEMIBOLD).child(title.into())))
        .child(div().id("question-body").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(10.)).text_size(pt(13.)).text_color(ink(0.78)).children(body))
        .child(div().flex_none().pt(px(2.)).flex().justify_end().gap(px(8.)).children(buttons));
    let ease = Animation::new(std::time::Duration::from_millis(150)).with_easing(ease_out_quint());
    deferred(div().absolute().inset_0().flex().items_center().justify_center().bg(black().opacity(0.52)).occlude().child(card).with_animation("question", ease, |d, t| d.opacity(t))).with_priority(2)
}

/// A line of a menu.
pub fn line(id: impl Into<ElementId>, symbol: &str, label: impl Into<SharedString>, able: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.))
        .px(px(9.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .map(|d| if able { d.cursor_pointer().hover(|s| s.bg(ink(0.08))).active(|s| s.bg(ink(0.13))) } else { d.text_color(ink(0.32)) })
        .child(icon(symbol, 16., ink(if able { SOFT } else { 0.26 })))
        .child(div().flex_1().whitespace_nowrap().child(label.into()))
}

pub fn gap() -> Div {
    div().flex_none().h(px(9.)).px(px(9.)).flex().items_center().child(div().w_full().h(px(1.)).bg(ink(0.08)))
}

/// A small menu at the pointer. `out` closes it.
pub fn popup(at: Point<Pixels>, lines: Vec<AnyElement>, out: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let ease = Animation::new(std::time::Duration::from_millis(130)).with_easing(ease_out_quint());
    let menu = div()
        .w(px(236.))
        .p(px(6.))
        .flex()
        .flex_col()
        .rounded(px(13.))
        .bg(rgb(0x1A1D23))
        .border_1()
        .border_color(ink(0.10))
        .shadow(vec![BoxShadow { color: black().opacity(0.45), offset: point(px(0.), px(8.)), blur_radius: px(26.), spread_radius: px(0.), inset: false }])
        .occlude()
        .text_size(pt(13.))
        .on_mouse_down_out(out)
        .children(lines)
        .with_animation("popup", ease, |d, t| d.opacity(t));
    deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(1)
}

struct Tip(&'static str);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(9.)).py(px(5.)).rounded(px(8.)).bg(rgb(0x22262E)).border_1().border_color(ink(0.10)).font_family("Inter").text_size(pt(12.)).text_color(ink(TEXT)).child(self.0)
    }
}

/// A word about a button that has only a symbol.
pub fn tip(text: &'static str, cx: &mut App) -> AnyView {
    cx.new(|_| Tip(text)).into()
}
