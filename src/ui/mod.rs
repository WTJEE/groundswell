//! Everything that is drawn. This file holds what all parts share.

pub mod bar;
pub mod cards;
pub mod day;
pub mod fit;
pub mod flow;
pub mod icons;
pub mod input;
pub mod live;
pub mod living;
pub mod look;
pub mod menu;
pub mod peek;
pub mod quick;
pub mod sheet;
pub mod shots;
pub mod song;
pub mod stage;
pub mod start;
pub mod switch;

pub use icons::icon;
pub use sheet::{close, start_key, toggle};

// The programs in `app` draw with the same things.
pub use gpui::prelude::*;
pub use gpui::*;
use std::sync::Arc;
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Brightness of text: what matters, what explains, what waits.
pub const TEXT: f32 = 0.95;
pub const SOFT: f32 = 0.64;
pub const FAINT: f32 = 0.46;
/// Corners of a panel and of a card in it.
pub const ROUND: f32 = 20.0;
pub const CORNER: f32 = 12.0;
/// From the edge of a panel to what is in it.
pub const PAD: f32 = 18.0;

/// How large text is, in hundredths.
pub static TEXT_SIZE: AtomicU32 = AtomicU32::new(110);

/// A size of text, as large as its reader wants it.
pub fn pt(size: f32) -> gpui::Pixels {
    grown(size * TEXT_SIZE.load(Relaxed) as f32 / 100.)
}

thread_local! {
    static ZOOM: Cell<f32> = const { Cell::new(1.) };
}

/// While this lives, everything made with `grown` and the shared pieces below is larger.
/// A panel holds it while it renders.
pub struct Zoom(f32);

pub fn zoom(by: f32) -> Zoom {
    Zoom(ZOOM.replace(by))
}

impl Drop for Zoom {
    fn drop(&mut self) {
        ZOOM.set(self.0);
    }
}

/// Points, as large as the panel that asks. Panels use it in place of `px`.
pub fn grown(size: f32) -> gpui::Pixels {
    px(size * ZOOM.get())
}

pub fn ink(a: f32) -> Hsla {
    white().opacity(a)
}

/// The one colour, blue unless its owner chose another.
static ACCENT: AtomicU32 = AtomicU32::new(crate::looks::BLUE);

/// The colour of the dust.
pub fn blue() -> Hsla {
    rgb(accent()).into()
}

pub fn accent() -> u32 {
    ACCENT.load(Relaxed)
}

/// Takes a colour for everything that was blue. One that is too dark for the ground, or for
/// the dark text on it, becomes lighter.
pub fn paint_all(colour: u32) {
    ACCENT.store(bright(colour), Relaxed);
}

fn bright(colour: u32) -> u32 {
    let c = [16, 8, 0].map(|s| (colour >> s & 255) as f32 / 255.);
    let light = |c: [f32; 3]| 0.2126 * c[0].powf(2.2) + 0.7152 * c[1].powf(2.2) + 0.0722 * c[2].powf(2.2);
    let paler = |k: f32| c.map(|v| v + (1. - v) * k);
    let k = (0..=20).map(|i| i as f32 / 20.).find(|k| light(paler(*k)) >= 0.24).unwrap_or(1.);
    paler(k).iter().fold(0, |all, v| all << 8 | (v * 255.).round() as u32)
}

/// The ground of the bar and its panels: black, but softer.
pub fn ground() -> Hsla {
    rgb(0x0E1014).into()
}

/// A finished picture. Its size comes from the styles given to it.
pub fn picture(p: Arc<RenderImage>, round: f32) -> Canvas<()> {
    let round = grown(round);
    canvas(|_, _, _| (), move |b, _, window, _| _ = window.paint_image(b, b, Corners::all(round), p, 0, false))
}

/// A quiet area for things that belong together.
pub fn card() -> Div {
    div().rounded(grown(CORNER)).bg(ink(0.045))
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(SOFT)).child(text.into())
}

pub fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(pt(12.)).text_color(ink(SOFT)).child(text.into())
}

/// A round button with nothing but a symbol.
pub fn button(id: impl Into<ElementId>, symbol: &str, size: f32) -> Stateful<Div> {
    div().id(id).size(grown(size)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().hover(|s| s.bg(ink(0.10))).active(|s| s.bg(ink(0.16))).child(icon(symbol, size * 0.56, ink(0.86)))
}

/// A small button with words. `on` fills it with blue.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let (back, over) = if on { (blue(), blue().opacity(0.86)) } else { (ink(0.08), ink(0.14)) };
    div().id(id).h(grown(30.)).px(grown(12.)).flex().flex_none().items_center().justify_center().gap(grown(6.)).rounded_full().bg(back).cursor_pointer().hover(move |s| s.bg(over)).text_size(pt(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(if on { rgb(0x061022).into() } else { ink(TEXT) }).child(label.into())
}

#[cfg(test)]
mod tests {
    use super::{bright, grown, zoom};

    #[test]
    fn good_colours_stay_and_dark_ones_become_lighter() {
        for c in super::look::COLOURS {
            assert_eq!(bright(c.1), c.1, "{}", c.0);
        }
        assert!(bright(0) == 0x8C8C8C || bright(0) > 0x707070);
        assert!(bright(0x100060) & 255 > 0x60 && bright(0xFFFFFF) == 0xFFFFFF);
    }

    #[test]
    fn a_panel_grows_only_while_it_renders() {
        {
            let _z = zoom(1.5);
            assert_eq!(f32::from(grown(10.)), 15.);
        }
        assert_eq!(f32::from(grown(10.)), 10.);
    }
}
