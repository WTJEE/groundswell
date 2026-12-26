//! Small movements of the bar that are made of the same dust as its waves.

use super::*;
use std::time::Instant;

/// Icons that unfold beside the arrow. The dust of each rises from the sea and gathers
/// where the icon then appears.
pub struct Unfold {
    open: bool,
    since: Option<Instant>,
}

/// From 0 to 1 within `long` parts of the whole, beginning at `from`.
fn part(t: f32, from: f32, long: f32) -> f32 {
    ((t - from) / long).clamp(0.0, 1.0)
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

impl Unfold {
    const OPEN: f32 = 0.52;
    const CLOSE: f32 = 0.22;

    pub fn new(open: bool) -> Self {
        Self { open, since: None }
    }

    /// How far it is: 1 is unfolded. Says also whether it still moves.
    pub fn step(&mut self, open: bool) -> (f32, bool) {
        if std::mem::replace(&mut self.open, open) != open {
            self.since = Some(Instant::now());
        }
        let long = if open { Self::OPEN } else { Self::CLOSE };
        let t = self.since.map_or(1.0, |s| s.elapsed().as_secs_f32() / long);
        if t >= 1.0 {
            self.since = None;
        }
        let t = t.min(1.0);
        (if open { t } else { 1.0 - t }, self.since.is_some())
    }

    /// The room `full` points of icons take at `t`.
    pub fn width(t: f32, full: f32) -> f32 {
        full * ease(part(t, 0.0, 0.7))
    }

    /// How far icon `i` of `n` is there. The one beside the clock comes first.
    pub fn icon(t: f32, i: usize, n: usize) -> f32 {
        let late = (n - 1 - i.min(n - 1)) as f32 / n.max(1) as f32;
        ease(part(t, 0.12 + 0.38 * late, 0.5))
    }

    /// The dust at `t` for `n` icons that are `each` points wide.
    pub fn dust(t: f32, n: usize, each: f32) -> impl IntoElement {
        const GRAINS: usize = 14;
        canvas(|_, _, _| (), move |b, _, window, _| {
            // From the right, because that is where the icons stay while the room grows.
            for i in 0..n {
                let late = (n - 1 - i) as f32 / n as f32;
                let mid = b.right() - px(each * ((n - i) as f32 - 0.5));
                for g in 0..GRAINS {
                    let chance = |k: usize| (((i * 31 + g * 17 + k * 7) as f32 * 12.9898).sin() * 43758.547).fract().abs();
                    let way = part(t, 0.04 + 0.38 * late + 0.10 * chance(1), 0.46);
                    if way <= 0.0 || way >= 1.0 {
                        continue;
                    }
                    let near = 1.0 - ease(way);
                    let turn = chance(2) * std::f32::consts::TAU + way * 2.2;
                    let x = mid + px((chance(3) - 0.5) * each * 2.4 * near + turn.cos() * each * 0.22);
                    let y = b.center().y + px(f32::from(b.size.height) * 0.62 * near + turn.sin() * each * 0.22);
                    let side = px(1.3 + 1.1 * chance(4));
                    let light = (way * std::f32::consts::PI).sin() * (0.55 + 0.45 * chance(5));
                    window.paint_quad(fill(Bounds::new(point(x, y), size(side, side)), blue().opacity(light)).corner_radii(side / 2.0));
                }
            }
        })
        .absolute()
        .inset_0()
        .size_full()
    }
}

/// The two waves of the start button. They run on for a moment when someone comes near.
#[derive(Default)]
pub struct Mark {
    since: Option<Instant>,
}

impl Mark {
    const RUN: f32 = 0.9;

    pub fn stir(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    /// How far the waves have run, 0..1, and whether they still do.
    pub fn step(&mut self) -> (f32, bool) {
        let t = self.since.map_or(0.0, |s| s.elapsed().as_secs_f32() / Self::RUN);
        if t >= 1.0 {
            self.since = None;
        }
        (if t >= 1.0 { 0.0 } else { t }, self.since.is_some())
    }

    pub fn draw(run: f32, side: f32) -> impl IntoElement {
        canvas(|_, _, _| (), move |b, _, window, _| {
            // One whole wave further is the same picture again, so it ends as it began.
            let phase = (1.0 - (1.0 - run).powi(3)) * std::f32::consts::TAU;
            let high = 0.125 + 0.05 * (run * std::f32::consts::PI).sin();
            let s = f32::from(b.size.width);
            for row in [0.375, 0.646] {
                let mut line = PathBuilder::stroke(px(1.7 * s / 24.0));
                for i in 0..=24 {
                    let x = i as f32 / 24.0;
                    let y = row - high * (x * std::f32::consts::TAU - phase - (row - 0.375) * 1.6 * run * (1.0 - run) * 4.0).sin();
                    let at = point(b.left() + px(s * (0.125 + 0.75 * x)), b.top() + px(s * y));
                    if i == 0 { line.move_to(at) } else { line.line_to(at) }
                }
                if let Ok(p) = line.build() {
                    window.paint_path(p, blue());
                }
            }
        })
        .size(px(side))
    }
}

/// How far line `i` of a panel is on its way in, `t` seconds after the panel opened.
pub fn arrive(t: f32, i: usize) -> f32 {
    ease(part(t, 0.05 + 0.022 * i.min(9) as f32, 0.30))
}

#[cfg(test)]
mod tests {
    use super::{Mark, Unfold, arrive};

    #[test]
    fn everything_is_in_place_when_it_ends() {
        for n in 1..40 {
            for i in 0..n {
                assert_eq!(Unfold::icon(0.0, i, n), 0.0);
                assert!(Unfold::icon(1.0, i, n) > 0.999);
            }
        }
        assert_eq!((Unfold::width(0.0, 90.0), Unfold::width(1.0, 90.0)), (0.0, 90.0));
        assert!((0..50).all(|i| arrive(0.6, i) > 0.999));
    }

    #[test]
    fn nothing_moves_until_something_changes() {
        let mut u = Unfold::new(true);
        assert_eq!(u.step(true), (1.0, false));
        let (t, more) = u.step(false);
        assert!(t > 0.9 && more);
        assert_eq!(Mark::default().step(), (0.0, false));
    }
}
