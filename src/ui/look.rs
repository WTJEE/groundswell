//! How the bar looks, for its owner to choose.

use super::*;
use crate::hub::Hub;
use crate::keep::Look;

pub const SIZE: (f32, f32) = (400., 440.);
const SIZES: &[&str] = &["Small", "Medium", "Large"];

pub struct Looks {
    hub: Entity<Hub>,
}

impl Looks {
    pub fn new(hub: Entity<Hub>, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        Self { hub }
    }

    /// A line with a name and the choices for it.
    fn choice(&self, name: &'static str, of: &[&'static str], now: u8, set: fn(&mut Look, u8), cx: &mut Context<Self>) -> Div {
        let parts = of.iter().zip(0u8..).map(|(label, i)| {
            div()
                .id((name, i as usize))
                .flex_1()
                .h_full()
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .rounded(px(CORNER - 3.))
                .cursor_pointer()
                .text_size(pt(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .map(|d| if i == now { d.bg(blue()).text_color(rgb(0x061022)) } else { d.text_color(ink(SOFT)).hover(|s| s.bg(ink(0.07))) })
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| this.hub.update(cx, |h, cx| h.set_look(|l| set(l, i), cx))))
        });
        let parts = parts.collect::<Vec<_>>();
        div().h(px(36.)).flex().items_center().child(div().w(px(92.)).flex_none().text_size(pt(13.)).child(name)).child(card().flex_1().h_full().p(px(3.)).flex().gap(px(3.)).children(parts))
    }
}

impl Render for Looks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = self.hub.read(cx).keep.look;
        div()
            .w_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_color(ink(TEXT))
            .child(div().pb(px(4.)).text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).child("Make it yours"))
            .child(self.choice("Bar", SIZES, l.bar, |l, i| l.bar = i, cx))
            .child(self.choice("Icons", SIZES, l.icons, |l, i| l.icons = i, cx))
            .child(self.choice("Text", SIZES, l.text, |l, i| l.text = i, cx))
            .child(self.choice("Programs", &["Middle", "Left"], l.left as u8, |l, i| l.left = i == 1, cx))
            .child(self.choice("Waves", &["Off", "With music", "Always"], l.waves, |l, i| l.waves = i, cx))
            .child(self.choice("System load", &["Hide", "Show"], l.load as u8, |l, i| l.load = i == 1, cx))
            .child(self.choice("Song", &["Hide", "Show"], l.song as u8, |l, i| l.song = i == 1, cx))
    }
}
