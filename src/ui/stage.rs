//! One window that shows the bar and its panels together on a made-up desktop, for
//! pictures and tests. Nothing in it reaches Windows.

use super::bar::Bar;
use super::*;
use crate::hub::{Hub, Panel};
use crate::sys::desk::Screen;

pub struct Stage {
    hub: Entity<Hub>,
    bar: Entity<Bar>,
    /// Panels that stay open, for a picture of all of them.
    fixed: Vec<(Panel, f32, AnyView)>,
    open: Option<(Panel, f32, AnyView)>,
}

const W: f32 = 1920.0;
const H: f32 = 1080.0;
pub const HIGH: f32 = 48.0;

impl Stage {
    pub fn new(hub: Entity<Hub>, show: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let screen = Screen { monitor: 0, scale: 1.0, all: [0, 0, W as i32, H as i32], top: (H - HIGH) as i32, more: 0, main: true };
        let bar = cx.new(|cx| Bar::new(hub.clone(), screen, cx));
        let fixed = show
            .split(',')
            .filter_map(|s| {
                let (panel, x) = match s {
                    "start" => (Panel::Start, 0.),
                    "quick" => (Panel::Quick, 1130.),
                    "day" => (Panel::Day, W),
                    "shots" => (Panel::Shots, 1300.),
                    "look" => (Panel::Look, 700.),
                    _ => return None,
                };
                let v = sheet::view(&hub, &panel, window, cx);
                Some((panel, x, v))
            })
            .collect();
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
        Self { hub, bar, fixed, open: None }
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        let panels: Vec<_> = self
            .fixed
            .iter()
            .chain(&self.open)
            .map(|(p, x, v)| {
                let (w, h) = sheet::measure(hub, p);
                let left = (x - w / 2.).clamp(10., W - w - 10.);
                div().absolute().left(px(left)).top(px(H - HIGH - 5. - h)).w(px(w)).h(px(h)).flex().flex_col().justify_end().child(sheet::frame(SharedString::from(format!("{p:?}")), v.clone(), sheet::shape(p), false))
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
            .child(div().absolute().left_0().bottom_0().w(px(W)).h(px(HIGH)).child(self.bar.clone()))
    }
}
