//! The song that is playing: its picture, where it is, and the buttons for it. Part of the
//! day, and a card of its own above the song on the bar.

use super::quick::grip;
use super::grown as px;
use super::*;
use crate::day::short;
use crate::dust;
use crate::hub::{Hub, Panel};
use crate::sys::media;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// What the song on the bar is called among the things the pointer can rest on.
pub const KEY: &str = "song";
pub const SIZE: (f32, f32) = (400., 132.);
const EDGE: f32 = 14.;

pub struct Player {
    hub: Entity<Hub>,
    /// Side of the picture.
    side: f32,
    /// Stands alone above the bar.
    alone: bool,
    /// A record of dust, for music without a picture.
    record: Option<Arc<RenderImage>>,
    /// Where the song is dragged to.
    seek: Option<f32>,
    held: Rc<Cell<bool>>,
}

impl Player {
    pub fn new(hub: Entity<Hub>, alone: bool, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |this: &mut Self, hub, cx| {
            if this.alone && hub.read(cx).media.is_none() && sheet::is_open(&hub, &Panel::Song, cx) {
                close(&this.hub, cx);
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(r) = this.record.take() {
                cx.drop_image(r, None);
            }
        })
        .detach();
        Self { hub, side: if alone { SIZE.1 - EDGE * 2. } else { 68. }, alone, record: None, seek: None, held: Rc::default() }
    }

    fn drag(&mut self, at: f32, done: bool, cx: &mut Context<Self>) {
        self.seek = (!done).then_some(at);
        if done {
            self.hub.update(cx, |hub, cx| {
                if let Some(m) = &mut hub.media {
                    // The player answers a moment later.
                    (m.position, m.at) = (at as f64 * m.length, Instant::now());
                    _ = hub.player.send(media::Do::Seek(m.position));
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    fn player(&mut self, scale: f32, cx: &mut Context<Self>) -> Option<Div> {
        let side = self.side;
        let hub = self.hub.read(cx);
        let k = hub.zoom(&if self.alone { Panel::Song } else { Panel::Day });
        let m = hub.media.as_ref()?;
        let (title, artist, playing, length) = (m.title.clone(), m.artist.clone(), m.playing, m.length);
        let at = self.seek.map_or(m.now(), |s| s as f64 * length);
        let picture = match hub.cover.clone() {
            Some(c) => c,
            None => self.record.get_or_insert_with(|| dust::record(side, scale * k, 0.)).clone(),
        };
        let part = if length > 0. { (at / length) as f32 } else { 0. };
        let send = |id: &'static str, symbol: &str, size: f32, order: fn() -> media::Do| {
            let hub = self.hub.clone();
            button(id, symbol, size).on_click(move |_, _, cx| {
                hub.update(cx, |hub, cx| {
                    _ = hub.player.send(order());
                    if hub.demo && matches!(order(), media::Do::Toggle)
                        && let Some(m) = &mut hub.media
                    {
                        (m.position, m.at, m.playing) = (m.now(), Instant::now(), !m.playing);
                        cx.notify();
                    }
                });
            })
        };
        let line = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(pt(11.))
            .text_color(ink(SOFT))
            .child(div().w(px(32.)).flex_none().whitespace_nowrap().child(short(at)))
            .child(
                div()
                    .id("seek")
                    .relative()
                    .flex_1()
                    .h(px(16.))
                    .cursor_pointer()
                    .child(div().absolute().left_0().right_0().top(px(6.)).h(px(4.)).rounded_full().bg(ink(0.14)))
                    .child(div().absolute().left_0().top(px(6.)).h(px(4.)).w(relative(part)).rounded_full().bg(blue()))
                    .child(div().absolute().left(relative(part)).ml(px(-5.)).top(px(3.)).size(px(10.)).rounded_full().bg(white()))
                    .child(grip(&self.held, &cx.entity(), Self::drag)),
            )
            .child(div().w(px(32.)).flex_none().whitespace_nowrap().text_right().child(short(length)));
        Some(
            div()
                .h(px(side))
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(13.))
                .child(img(picture).size(px(side)).flex_none().rounded(px(9.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .h_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().text_size(pt(14.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).truncate().child(title))
                                        .child(note(artist).truncate()),
                                )
                                .child(send("back", "prev", 30., || media::Do::Back))
                                .child(send("toggle", if playing { "pause" } else { "play" }, 36., || media::Do::Toggle))
                                .child(send("next", "next", 30., || media::Do::Next)),
                        )
                        // A live stream has no end to jump to.
                        .children((length > 0.).then_some(line)),
                ),
        )
    }
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _zoom = zoom(self.hub.read(cx).zoom(&if self.alone { Panel::Song } else { Panel::Day }));
        let edge = if self.alone { EDGE } else { 12. };
        let player = self.player(window.scale_factor(), cx);
        div().w_full().p(px(edge)).text_color(ink(TEXT)).children(player)
    }
}
