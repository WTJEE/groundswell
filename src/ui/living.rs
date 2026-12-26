//! Dust that moves by itself while it can be seen.

use crate::dust;
use gpui::prelude::*;
use gpui::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// The marble head.
    Head,
    /// Slow hills for the foot of a panel.
    Hills,
}

pub struct Living {
    kind: Kind,
    size: (f32, f32),
    born: Instant,
    /// The picture and the scale it was made for.
    shown: Option<(Arc<RenderImage>, f32)>,
}

impl Living {
    pub fn new(kind: Kind, w: f32, h: f32, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let Ok((t, scale)) = this.read_with(cx, |this, _| (this.born.elapsed().as_secs_f32(), this.shown.as_ref().map_or(1.0, |s| s.1))) else { return };
                let next = cx.background_executor().spawn(async move { draw(kind, w, h, scale, t) }).await;
                let done = this.update(cx, |this, cx| {
                    if let Some(old) = this.shown.replace((next, scale)) {
                        cx.drop_image(old.0, None);
                    }
                    cx.notify();
                });
                if done.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(old) = this.shown.take() {
                cx.drop_image(old.0, None);
            }
        })
        .detach();
        Self { kind, size: (w, h), born: Instant::now(), shown: None }
    }
}

fn draw(kind: Kind, w: f32, h: f32, scale: f32, t: f32) -> Arc<RenderImage> {
    match kind {
        Kind::Head => dust::head(w, h, scale, t),
        Kind::Hills => dust::hills(w, h, scale, t),
    }
}

impl Render for Living {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let (w, h) = self.size;
        let shown = self.shown.get_or_insert_with(|| (draw(self.kind, w, h, scale, 0.0), scale));
        shown.1 = scale;
        let picture = shown.0.clone();
        super::picture(picture, 0.).w(px(w)).h(px(h))
    }
}
