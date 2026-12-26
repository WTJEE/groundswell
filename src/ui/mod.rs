//! Everything that is drawn. This file holds what all parts share.

pub mod bar;
pub mod day;
pub mod flow;
pub mod icons;
pub mod input;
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

pub use icons::icon;
pub use sheet::{close, start_key, toggle};

// The programs in `app` draw with the same things.
pub use gpui::prelude::*;
pub use gpui::*;
use std::sync::Arc;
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
    px(size * TEXT_SIZE.load(Relaxed) as f32 / 100.)
}

pub fn ink(a: f32) -> Hsla {
    white().opacity(a)
}

/// The blue of the dust.
pub fn blue() -> Hsla {
    rgb(0x4C9DFF).into()
}

/// The ground of the bar and its panels: black, but softer.
pub fn ground() -> Hsla {
    rgb(0x0E1014).into()
}

/// A finished picture. Its size comes from the styles given to it.
pub fn picture(p: Arc<RenderImage>, round: f32) -> Canvas<()> {
    canvas(|_, _, _| (), move |b, _, window, _| _ = window.paint_image(b, b, Corners::all(px(round)), p, 0, false))
}

/// A quiet area for things that belong together.
pub fn card() -> Div {
    div().rounded(px(CORNER)).bg(ink(0.045))
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(SOFT)).child(text.into())
}

pub fn note(text: impl Into<SharedString>) -> Div {
    div().text_size(pt(12.)).text_color(ink(SOFT)).child(text.into())
}

/// A round button with nothing but a symbol.
pub fn button(id: impl Into<ElementId>, symbol: &str, size: f32) -> Stateful<Div> {
    div().id(id).size(px(size)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().hover(|s| s.bg(ink(0.10))).active(|s| s.bg(ink(0.16))).child(icon(symbol, size * 0.56, ink(0.86)))
}

/// A small button with words. `on` fills it with blue.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let (back, over) = if on { (blue(), blue().opacity(0.86)) } else { (ink(0.08), ink(0.14)) };
    div().id(id).h(px(30.)).px(px(12.)).flex().flex_none().items_center().justify_center().gap(px(6.)).rounded_full().bg(back).cursor_pointer().hover(move |s| s.bg(over)).text_size(pt(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(if on { rgb(0x061022).into() } else { ink(TEXT) }).child(label.into())
}
