//! One window that shows the bar and its panels together on a made-up desktop, for
//! pictures and tests. Nothing in it reaches Windows.

use super::bar::Bar;
use super::*;
use crate::hub::{Hub, Open, Panel};
use crate::keep::Pin;
use crate::looks::{Element as Part, Knob};
use crate::sys::desk::Screen;

pub struct Stage {
    hub: Entity<Hub>,
    bar: Entity<Bar>,
    /// Panels that stay open, for a picture of all of them.
    fixed: Vec<(Panel, f32, AnyView)>,
    open: Option<(Panel, f32, AnyView)>,
}

/// What the stage shows: panels that stay open, and changes to how everything looks.
pub struct Scene {
    show: String,
}

impl Scene {
    /// The first word names the panels, as in "start,day". The others change something:
    /// "size=1366x768", "preset=Huge", "all=least", "programs=20", "title=...", `look={...}`
    /// as in the file, "left", "noload", or any size by its name in the file, "bar=96".
    pub fn read(args: &[String], hub: &Entity<Hub>, cx: &mut App) -> Self {
        hub.update(cx, |hub, cx| {
            let mut l = hub.keep.look;
            for a in args.iter().skip(1) {
                let (key, v) = a.split_once('=').unwrap_or((a, ""));
                match key {
                    "size" => hub.screen = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or(hub.screen),
                    "look" => l = serde_json::from_str(v).unwrap_or(l),
                    "preset" => l = l.presets().into_iter().find(|p| p.0 == v).map_or(l, |p| p.1),
                    "all" => Part::BAR.iter().chain(&Part::PANELS).flat_map(|e| e.about().2).for_each(|k| l.set(*k, if v == "least" { k.about().least } else { k.about().most })),
                    "programs" => hub.keep.pins = Some(hub.apps.iter().cycle().take(v.parse().unwrap_or(7)).enumerate().map(|(i, a)| Pin { id: if i < hub.apps.len() { a.id.clone() } else { format!("{}{i}", a.id) }, name: a.name.clone(), open: a.open.clone() }).collect()),
                    "title" => hub.media.iter_mut().for_each(|m| m.title = v.into()),
                    "say" => hub.say("copy", v, cx),
                    "pick" => hub.picked = Part::BAR.into_iter().chain(Part::PANELS).find(|p| p.name() == v).unwrap_or(hub.picked),
                    "colour" => l.colour = crate::looks::colour(v).unwrap_or(l.colour),
                    "left" => l.left = true,
                    "tray" => l.tray = true,
                    "seconds" => l.seconds = true,
                    "noload" => l.load = false,
                    "nosong" => l.song = false,
                    _ => match (Knob::named(key), v.parse()) {
                        (Some(k), Ok(v)) => l.set(k, v),
                        _ => eprintln!("The stage does not know {a}"),
                    },
                }
            }
            hub.set_look(|to| *to = l, cx);
        });
        Self { show: args.first().cloned().unwrap_or_default() }
    }
}

impl Stage {
    pub fn new(hub: Entity<Hub>, scene: Scene, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (w, h) = hub.read(cx).screen;
        // There is no taskbar below, so the bar is as low as it is made.
        let screen = Screen { monitor: 0, scale: 1.0, all: [0, 0, w as i32, h as i32], top: h as i32, more: 0, main: true };
        let bar = cx.new(|cx| Bar::new(hub.clone(), screen, cx));
        let fixed = scene
            .show
            .split(',')
            .filter_map(|s| {
                let (panel, x) = match s {
                    "start" => (Panel::Start, 0.),
                    "quick" => (Panel::Quick, w * 0.59),
                    "day" => (Panel::Day, w),
                    "song" => (Panel::Song, w * 0.7),
                    "shots" => (Panel::Shots, w * 0.68),
                    _ => return None,
                };
                let v = sheet::view(&hub, &panel, window, cx);
                Some((panel, x, v))
            })
            .collect();
        let mut open = None;
        if scene.show.split(',').any(|s| s == "look") {
            // Really open, so that the bar can be edited.
            open = Some((Panel::Look, w / 2., sheet::view(&hub, &Panel::Look, window, cx)));
            hub.update(cx, |h, _| h.open = Some(Open { panel: Panel::Look, monitor: 0, x: w / 2., window: None }));
        }
        cx.observe_in(&hub, window, |this, hub, window, cx| {
            let now = hub.read(cx).open.clone();
            if now.as_ref().map(|o| &o.panel) != this.open.as_ref().map(|o| &o.0) {
                this.open = now.map(|o| {
                    let v = sheet::view(&hub, &o.panel, window, cx);
                    (o.panel, o.x, v)
                });
                cx.notify();
            }
        })
        .detach();
        // A made-up beat, so that the waves have something to do.
        let tide = hub.read(cx).tide.clone();
        cx.spawn(async move |_, cx| {
            for i in 0u32.. {
                cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
                let (beat, slow) = ((i % 16) as f32 / 16.0, (i as f32 * 0.021).sin());
                let level = 0.05 + (1.0 - beat).powi(3) * (0.34 + 0.22 * slow);
                tide.update(cx, |t, cx| {
                    t.hear(level);
                    cx.notify();
                });
            }
        })
        .detach();
        Self { hub, bar, fixed, open }
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let (wide, tall) = hub.screen;
        let (high, editing) = (hub.keep.look.high(), hub.editing());
        let panels: Vec<_> = self
            .fixed
            .iter()
            .chain(&self.open)
            .map(|(p, x, v)| {
                let (w, h) = sheet::measure(hub, p);
                let left = (x - w / 2.).clamp(10., (wide - w - 10.).max(10.));
                let floor = if *p == Panel::Look { look::LIFT } else { high };
                let h = h.min(tall - floor - 10.);
                div().absolute().left(px(left)).top(px(tall - floor - 5. - h)).w(px(w)).h(px(h)).flex().flex_col().justify_end().child(sheet::frame(SharedString::from(format!("{p:?}")), v.clone(), sheet::shape(p), sheet::Motion::Arrive))
            })
            .collect();
        let light = |x: f32, y: f32, w: f32, h: f32, c: u32, a: f32| {
            let c: Hsla = rgb(c).into();
            div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded_full().shadow(vec![BoxShadow { color: c.opacity(a), offset: point(px(0.), px(0.)), blur_radius: px(260.), spread_radius: px(120.), inset: false }])
        };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(linear_gradient(160., linear_color_stop(rgb(0x0A1430), 0.), linear_color_stop(rgb(0x060911), 1.)))
            .child(light(300., 180., 520., 240., 0x1C4FD0, 0.55))
            .child(light(1250., 60., 420., 160., 0x5A35C8, 0.38))
            .child(light(1050., 760., 640., 200., 0x0E6FD6, 0.42))
            .children(panels)
            .child(div().absolute().left_0().bottom_0().w(px(wide)).h(px(if editing { look::LIFT } else { high })).child(self.bar.clone()))
    }
}
