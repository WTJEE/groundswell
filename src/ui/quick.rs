//! Quick settings: network, sound, light, and the small helpers of Windows.

use super::grown as px;
use super::*;
use crate::hub::{Hub, Panel};
use crate::sys::{audio, desk};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub const SIZE: (f32, f32) = (380., 480.);
const TILE: f32 = 58.;
const SLIDER: f32 = 38.;
const FOCUS: &str = "Focus";

type Cx<'a> = Context<'a, Quick>;
/// What a click on a button does.
type Press = fn(&mut Quick, &mut Cx);

#[derive(Clone, Copy, PartialEq)]
enum Slider {
    Light,
    Volume,
}

pub struct Quick {
    hub: Entity<Hub>,
    /// The list of outputs instead of the tiles.
    outputs: bool,
    /// The ways to leave instead of the foot, and the one that was clicked once.
    leaving: bool,
    sure: Option<desk::Leave>,
    /// The value under the pointer while a slider is dragged.
    held: Option<(Slider, f32)>,
    light: Rc<Cell<bool>>,
    volume: Rc<Cell<bool>>,
}

/// Follows the pointer from press to release, wherever it goes in between. Tells `f` the
/// place along the element, 0..1, and whether it was let go.
pub fn grip<V: 'static>(held: &Rc<Cell<bool>>, view: &Entity<V>, f: impl Fn(&mut V, f32, bool, &mut Context<V>) + 'static) -> Canvas<Hitbox> {
    let (held, view, f) = (held.clone(), view.clone(), Rc::new(f));
    canvas(
        // At both ends half of the thumb stands out, and it can be held there, too.
        |b, window, _| window.insert_hitbox(Bounds::new(b.origin - point(px(9.), px(0.)), b.size + size(px(18.), px(0.))), HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let tell = Rc::new(move |x: Pixels, done: bool, cx: &mut App| {
                let at = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
                view.update(cx, |v, cx| f(v, at, done, cx));
            });
            window.on_mouse_event({
                let (held, tell) = (held.clone(), tell.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                        held.set(true);
                        tell(e.position.x, false, cx);
                        cx.stop_propagation();
                    }
                }
            });
            window.on_mouse_event({
                let (held, tell) = (held.clone(), tell.clone());
                move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && held.get() {
                        // The button may have been released outside of the window.
                        let done = !e.dragging();
                        held.set(!done);
                        tell(e.position.x, done, cx);
                    }
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && held.replace(false) {
                    tell(e.position.x, true, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// Closes the panel and does `f` once it is gone, so that it is neither in the picture nor in the way.
pub fn after_close(hub: &Entity<Hub>, cx: &mut App, f: impl FnOnce(&mut Hub) + 'static) {
    close(hub, cx);
    let hub = hub.downgrade();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(230)).await;
        _ = hub.update(cx, |hub, _| f(hub));
    })
    .detach();
}

fn remaining(seconds: u32) -> String {
    let (h, m) = (seconds / 3600, seconds / 60 % 60);
    if h > 0 { format!("{h} h {m} min left") } else { format!("{m} min left") }
}

impl Quick {
    pub fn new(hub: Entity<Hub>, _: &mut Window, cx: &mut Cx) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        _ = hub.read(cx).desk.send(desk::Do::Look);
        Self { hub, outputs: false, leaving: false, sure: None, held: None, light: Default::default(), volume: Default::default() }
    }

    fn go(&self, what: &'static str, cx: &mut Cx) {
        after_close(&self.hub, cx, move |hub| hub.launch(what, false));
    }

    /// Asks Windows for a change. Whether it happened comes back from there; only the demo has to pretend.
    fn set(&self, order: desk::Do, cx: &mut Cx) {
        self.hub.update(cx, |hub, cx| {
            _ = hub.desk.send(order);
            if hub.demo {
                let s = &mut hub.settings;
                match order {
                    desk::Do::Dark(on) => s.dark = on,
                    desk::Do::Mode(m) => s.mode = m,
                    desk::Do::Wifi(on) => s.wifi = Some(on),
                    desk::Do::Bluetooth(on) => s.bluetooth = Some(on),
                    desk::Do::Look | desk::Do::Light(_) => {}
                }
                cx.notify();
            }
        });
    }

    fn slide(&mut self, which: Slider, at: f32, done: bool, cx: &mut Cx) {
        self.held = (!done).then_some((which, at));
        self.hub.update(cx, |hub, cx| {
            match which {
                Slider::Light => {
                    _ = hub.desk.send(desk::Do::Light(at));
                    hub.settings.light = Some(at);
                }
                Slider::Volume => {
                    _ = hub.audio.send(audio::Do::Volume(at));
                    hub.sound.volume = at;
                    hub.sound.mute &= at == 0.;
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn mute(&mut self, cx: &mut Cx) {
        self.hub.update(cx, |hub, cx| {
            hub.sound.mute = !hub.sound.mute;
            _ = hub.audio.send(audio::Do::Mute(hub.sound.mute));
            cx.notify();
        });
    }

    fn slider(&self, which: Slider, value: f32, cx: &mut Cx) -> AnyElement {
        let muted = which == Slider::Volume && self.hub.read(cx).sound.mute;
        let (name, held, symbol) = match which {
            Slider::Light => ("light", &self.light, "sun"),
            Slider::Volume => ("volume", &self.volume, if muted { "mute" } else { "volume" }),
        };
        let value = self.held.filter(|h| h.0 == which).map_or(value, |h| h.1);
        let mark = div().absolute().left(px(5.)).top(px((SLIDER - 28.) / 2.)).size(px(28.)).flex().items_center().justify_center().rounded_full();
        // The symbol lies on the filled part, except when there is hardly any.
        let ink_on = if value > 0.07 && !muted { rgb(0x061022).into() } else { ink(0.86) };
        div()
            .id(name)
            .relative()
            .h(px(SLIDER))
            .w_full()
            .flex_none()
            .rounded_full()
            .overflow_hidden()
            .bg(ink(0.09))
            .cursor_pointer()
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                let lines = e.delta.pixel_delta(px(20.)).y / px(20.);
                this.slide(which, (value + lines.clamp(-3., 3.) * 0.02).clamp(0., 1.), true, cx);
                cx.stop_propagation();
            }))
            .child(div().absolute().left_0().top_0().h_full().w(relative(value)).min_w(px(SLIDER)).rounded_full().bg(if muted { ink(0.16) } else { blue() }))
            .child(grip(held, &cx.entity(), move |this: &mut Self, at, done, cx| this.slide(which, at, done, cx)))
            .child(div().absolute().right(px(14.)).top_0().h_full().flex().items_center().text_size(pt(12.)).font_weight(FontWeight::SEMIBOLD).text_color(if value > 0.9 && !muted { rgb(0x061022).into() } else { ink(SOFT) }).child(format!("{}", (value * 100.).round())))
            .child(match which {
                Slider::Light => mark.child(icon(symbol, 17., ink_on)).into_any_element(),
                Slider::Volume => mark.id("mute").occlude().hover(|s| s.bg(black().opacity(0.14))).child(icon(symbol, 17., ink_on)).on_click(cx.listener(|this, _, _, cx| this.mute(cx))).into_any_element(),
            })
            .into_any_element()
    }

    /// A tile whose round symbol switches (`toggle`) and whose rest goes deeper.
    #[expect(clippy::too_many_arguments)]
    fn tile(&self, id: &'static str, symbol: &str, name: &str, about: String, on: bool, toggle: Option<Press>, deeper: Press, cx: &mut Cx) -> AnyElement {
        let round = div().id((id, 1usize)).size(px(36.)).flex_none().flex().items_center().justify_center().rounded_full().bg(if on { blue() } else { ink(0.10) }).child(icon(symbol, 19., if on { rgb(0x061022).into() } else { ink(0.86) }));
        let round = match toggle {
            Some(toggle) => round.occlude().hover(move |s| s.bg(if on { blue().opacity(0.84) } else { ink(0.18) })).on_click(cx.listener(move |this, _, _, cx| {
                toggle(this, cx);
                cx.stop_propagation();
            })),
            None => round,
        };
        let (back, over) = if on { (blue().opacity(0.15), blue().opacity(0.22)) } else { (ink(0.045), ink(0.085)) };
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .h(px(TILE))
            .px(px(11.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(16.))
            .bg(back)
            .cursor_pointer()
            .hover(move |s| s.bg(over))
            .child(round)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).truncate().child(name.to_string()))
                    .child(div().text_size(pt(11.5)).text_color(ink(SOFT)).truncate().child(about)),
            )
            .child(icon("right", 13., ink(FAINT)))
            .on_click(cx.listener(move |this, _, _, cx| deeper(this, cx)))
            .into_any_element()
    }

    fn tiles(&self, cx: &mut Cx) -> Div {
        let hub = self.hub.read(cx);
        let (s, network) = (hub.settings.clone(), hub.stats.network.clone());
        let output = hub.sound.name().split(" (").next().unwrap_or_default().to_string();
        let silent = hub.sound.mute || hub.sound.outputs.is_empty();
        let headphones = ["head", "ear", "buds"].iter().any(|w| output.to_lowercase().contains(w));
        let name = network.as_ref().map(|n| n.0.clone());
        let net = match s.wifi {
            Some(on) => {
                let about = if !on { "Off".into() } else { network.filter(|n| n.1).map_or("Not connected".into(), |n| n.0) };
                self.tile("wifi", "wifi", "Wi-Fi", about, on, Some(|this, cx| this.set(desk::Do::Wifi(this.hub.read(cx).settings.wifi != Some(true)), cx)), |this, cx| this.go("ms-settings:network-wifi", cx), cx)
            }
            None => self.tile("wired", "cable", "Network", name.clone().unwrap_or("Not connected".into()), name.is_some(), None, |this, cx| this.go("ms-settings:network-status", cx), cx),
        };
        let about = match s.bluetooth {
            Some(true) => "On",
            Some(false) => "Off",
            None => "Not available",
        };
        let toggle: Option<Press> = s.bluetooth.map(|_| (|this, cx| this.set(desk::Do::Bluetooth(this.hub.read(cx).settings.bluetooth != Some(true)), cx)) as Press);
        let bluetooth = self.tile("bluetooth", "bluetooth", "Bluetooth", about.into(), s.bluetooth == Some(true), toggle, |this, cx| this.go("ms-settings:bluetooth", cx), cx);
        let deeper: Press = |this, cx| {
            this.outputs = true;
            cx.notify();
        };
        let sound = self.tile("sound", if headphones { "headphones" } else if silent { "mute" } else { "volume" }, "Sound", output, !silent, Some(Self::mute), deeper, cx);
        let step: Press = |this, cx| {
            let next = match this.hub.read(cx).settings.mode {
                desk::Mode::Saving => desk::Mode::Balanced,
                desk::Mode::Balanced => desk::Mode::Fast,
                desk::Mode::Fast => desk::Mode::Saving,
            };
            this.set(desk::Do::Mode(next), cx);
        };
        let mode = match s.mode {
            desk::Mode::Saving => "Power saving",
            desk::Mode::Balanced => "Balanced",
            desk::Mode::Fast => "Performance",
        };
        let power = self.tile("mode", "gauge", "Power", mode.into(), s.mode != desk::Mode::Balanced, None, step, cx);
        let row = || div().flex().gap(px(10.));
        div().flex().flex_col().gap(px(10.)).child(row().child(net).child(bluetooth)).child(row().child(sound).child(power))
    }

    fn helpers(&self, cx: &mut Cx) -> Div {
        let hub = self.hub.read(cx);
        let focus = hub.timer.as_ref().is_some_and(|t| t.label == FOCUS);
        let all: [(&'static str, &'static str, bool, Press); 8] = [
            ("focus", FOCUS, focus, |this, cx| {
                this.hub.update(cx, |hub, cx| if hub.timer.as_ref().is_some_and(|t| t.label == FOCUS) { hub.stop_timer(cx) } else { hub.start_timer(FOCUS, 25 * 60, cx) });
            }),
            ("moon", "Dark", hub.settings.dark, |this, cx| this.set(desk::Do::Dark(!this.hub.read(cx).settings.dark), cx)),
            ("screenshot", "Screenshot", false, |this, cx| this.go("ms-screenclip:", cx)),
            ("picker", "Pick a colour", false, |this, cx| after_close(&this.hub, cx, |hub| hub.pick_colour())),
            ("night", "Night light", false, |this, cx| this.go("ms-settings:nightlight", cx)),
            ("awake", "Stay awake", hub.awake, |this, cx| this.hub.update(cx, |hub, cx| hub.stay_awake(!hub.awake, cx))),
            ("cast", "Cast", false, |this, cx| after_close(&this.hub, cx, |hub| hub.windows_shortcut(b'K'))),
            ("access", "Accessibility", false, |this, cx| this.go("ms-settings:easeofaccess", cx)),
        ];
        let one = |(symbol, name, on, press): (&'static str, &'static str, bool, Press), cx: &mut Cx| {
            let (back, over) = if on { (blue(), blue().opacity(0.86)) } else { (ink(0.045), ink(0.09)) };
            let colour: Hsla = if on { rgb(0x061022).into() } else { ink(0.86) };
            div()
                .id(name)
                .flex_1()
                .min_w_0()
                .h(px(64.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .rounded(px(14.))
                .bg(back)
                .cursor_pointer()
                .hover(move |s| s.bg(over))
                .child(icon(symbol, 19., colour))
                .child(div().text_size(pt(10.5)).font_weight(FontWeight::MEDIUM).text_color(if on { colour } else { ink(0.78) }).whitespace_nowrap().child(name))
                .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
        };
        let row = |four: &[(&'static str, &'static str, bool, Press)], cx: &mut Cx| div().flex().gap(px(8.)).children(four.iter().map(|b| one(*b, cx)).collect::<Vec<_>>());
        div().flex().flex_col().gap(px(8.)).child(row(&all[..4], cx)).child(row(&all[4..], cx))
    }

    fn foot(&self, cx: &mut Cx) -> Div {
        let row = div().h(px(32.)).flex_none().flex().items_center().gap(px(6.));
        if self.leaving {
            let ways = [("Sleep", desk::Leave::Sleep), ("Sign out", desk::Leave::SignOut), ("Restart", desk::Leave::Restart), ("Shut down", desk::Leave::ShutDown)];
            return row
                .children(ways.map(|(name, how)| {
                    let sure = self.sure == Some(how);
                    chip(name, if sure { "Sure?" } else { name }, sure).flex_1().px_0().text_size(pt(12.)).on_click(cx.listener(move |this, _, _, cx| {
                        // Unsaved work would be lost, so one stray click must not be enough.
                        if how == desk::Leave::Sleep || this.sure == Some(how) {
                            after_close(&this.hub, cx, move |hub| hub.leave(how));
                        } else {
                            this.sure = Some(how);
                            cx.notify();
                        }
                    }))
                }))
                .child(button("stay", "close", 30.).on_click(cx.listener(|this, _, _, cx| {
                    this.leaving = false;
                    cx.notify();
                })));
        }
        let stats = &self.hub.read(cx).stats;
        let about = match stats.battery {
            Some((left, true, _)) => format!("{:.0}%, charging", left * 100.),
            Some((left, _, time)) => format!("{:.0}%{}", left * 100., time.map_or(String::new(), |t| format!(", {}", remaining(t)))),
            None => format!("{:.0} GB free on C:", stats.disk_free),
        };
        row.child(note(about).pl(px(4.)).flex_1())
            .child(button("lock", "lock", 32.).on_click(cx.listener(|this, _, _, cx| after_close(&this.hub, cx, |hub| hub.leave(desk::Leave::Lock)))))
            .child(button("settings", "gear", 32.).on_click(cx.listener(|this, _, _, cx| this.go("ms-settings:", cx))))
            .child(button("power", "power", 32.).on_click(cx.listener(|this, _, _, cx| {
                (this.leaving, this.sure) = (true, None);
                cx.notify();
            })))
    }

    fn output_list(&self, cx: &mut Cx) -> Div {
        let sound = self.hub.read(cx).sound.clone();
        let volume = self.slider(Slider::Volume, sound.volume, cx);
        let rows: Vec<_> = sound
            .outputs
            .iter()
            .map(|(id, name)| {
                let (on, id, key) = (*id == sound.current, id.clone(), SharedString::from(id.clone()));
                div()
                    .id(key)
                    .h(px(46.))
                    .px(px(14.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(CORNER))
                    .bg(if on { blue().opacity(0.15) } else { ink(0.045) })
                    .cursor_pointer()
                    .hover(move |s| s.bg(if on { blue().opacity(0.22) } else { ink(0.085) }))
                    .child(div().flex_1().min_w_0().truncate().text_size(pt(13.)).text_color(ink(TEXT)).child(name.clone()))
                    .children(on.then(|| icon("check", 17., blue())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.hub.update(cx, |hub, cx| {
                            _ = hub.audio.send(audio::Do::Output(id.clone()));
                            if hub.demo {
                                hub.sound.current = id.clone();
                                cx.notify();
                            }
                        });
                    }))
            })
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(button("back", "back", 30.).on_click(cx.listener(|this, _, _, cx| {
                        this.outputs = false;
                        cx.notify();
                    })))
                    .child(title("Play sound on").flex_1())
                    .child(button("sound-settings", "gear", 30.).on_click(cx.listener(|this, _, _, cx| this.go("ms-settings:sound", cx)))),
            )
            .child(div().id("outputs").max_h(px(300.)).overflow_y_scroll().flex().flex_col().gap(px(8.)).when(rows.is_empty(), |d| d.child(note("Nothing is connected that could play sound."))).children(rows))
            .child(volume)
    }
}

impl Render for Quick {
    fn render(&mut self, _: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let _zoom = zoom(self.hub.read(cx).zoom(&Panel::Quick));
        let root = div().w_full().p(px(PAD));
        if self.outputs {
            return root.child(self.output_list(cx));
        }
        let (light, volume) = (self.hub.read(cx).settings.light, self.hub.read(cx).sound.volume);
        root.flex()
            .flex_col()
            .gap(px(16.))
            .child(self.tiles(cx))
            .child(div().flex().flex_col().gap(px(10.)).children(light.map(|v| self.slider(Slider::Light, v, cx))).child(self.slider(Slider::Volume, volume, cx)))
            .child(self.helpers(cx))
            .child(self.foot(cx))
    }
}
