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

/// Hills along the foot of a window. They move while somebody works with it, and take the
/// width the window has.
pub struct Shore {
    born: Instant,
    /// How long it has moved, without the pauses.
    time: f32,
    high: f32,
    /// The picture, and the width and scale it was made for.
    shown: Option<(Arc<RenderImage>, f32, f32)>,
}

impl Shore {
    const PAUSE: Duration = Duration::from_millis(66);

    pub fn new(high: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Self::PAUSE).await;
                let next = this.update_in(cx, |this, window, _| {
                    // Nobody looks at a window behind others for its waves.
                    if !window.is_window_active() && !crate::app::away() || crate::sys::desk::idle() > 60 && !crate::app::away() {
                        return None;
                    }
                    this.time += Self::PAUSE.as_secs_f32();
                    let (_, w, scale) = this.shown.as_ref()?;
                    Some((*w, *scale, this.time, this.high))
                });
                let (w, scale, t, h) = match next {
                    Ok(Some(n)) => n,
                    Ok(None) => {
                        cx.background_executor().timer(Duration::from_millis(400)).await;
                        continue;
                    }
                    Err(_) => return,
                };
                let next = cx.background_executor().spawn(async move { dust::hills(w, h, scale, t) }).await;
                let done = this.update(cx, |this, cx| {
                    // The window may be wider by now.
                    if this.shown.as_ref().is_some_and(|s| s.1 == w && s.2 == scale) {
                        this.put((next, w, scale), cx);
                        cx.notify();
                    }
                });
                if done.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { born: Instant::now(), time: 0., high, shown: None }
    }

    fn put(&mut self, new: (Arc<RenderImage>, f32, f32), cx: &mut App) {
        if let Some(old) = self.shown.replace(new) {
            cx.drop_image(old.0, None);
        }
    }
}

impl Render for Shore {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, scale) = (f32::from(window.viewport_size().width), window.scale_factor());
        if !self.shown.as_ref().is_some_and(|s| s.1 == w && s.2 == scale) {
            // In a new window they rise, and in one that changes its size they are there.
            let t = if self.born.elapsed().as_secs_f32() < 1. { self.time } else { self.time.max(1.) };
            let new = dust::hills(w, self.high, scale, t);
            self.put((new, w, scale), cx);
        }
        div().size_full().children(self.shown.as_ref().map(|s| super::picture(s.0.clone(), 0.).size_full()))
    }
}
