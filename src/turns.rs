//! The rules of Alt+Tab, without any window: which keys belong to it, in which order the
//! windows stand, and how they are laid out.

use std::ops::Range;

/// What the keys mean for the switcher.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// To the next window, or back. `again` comes from a key that is held down.
    Step { back: bool, again: bool },
    /// By so many places to the side and rows down.
    Move(i32, i32),
    /// Opens the chosen window.
    Take,
    /// Leaves everything as it was.
    Drop,
    /// Closes the chosen window and goes on.
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Tab,
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
    Delete,
    Alt,
    /// Shift, Ctrl, the Windows key, volume and the like, which nobody takes from anyone.
    Free,
    Other,
}

/// The other keys that are down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub alt: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub win: bool,
}

/// Whether the switcher has the keyboard. Lives beside the hook and has to decide at once.
#[derive(Default)]
pub struct Grip {
    pub on: bool,
    tab: bool,
    /// This key ended it and is still down. It must not reach the window that was opened.
    mute: Option<Key>,
}

impl Grip {
    /// Whether Windows should not hear of the key, and what it means. `may` is false when the
    /// switcher of Windows is to do it.
    pub fn press(&mut self, key: Key, up: bool, held: Held, may: bool) -> (bool, Option<Turn>) {
        if self.mute == Some(key) {
            if up {
                self.mute = None;
            }
            return (true, None);
        }
        if key == Key::Tab && up {
            return (std::mem::take(&mut self.tab), None);
        }
        if !self.on {
            if key != Key::Tab || !held.alt || held.ctrl || held.win || !may {
                return (false, None);
            }
            (self.on, self.tab) = (true, true);
            return (true, Some(Turn::Step { back: held.shift, again: false }));
        }
        let turn = match (key, up) {
            (Key::Alt, true) => {
                self.on = false;
                return (false, Some(Turn::Take));
            }
            (Key::Alt | Key::Free, _) => return (false, None),
            (_, true) => return (true, None),
            (Key::Tab, _) => Turn::Step { back: held.shift, again: std::mem::replace(&mut self.tab, true) },
            (Key::Left, _) => Turn::Move(-1, 0),
            (Key::Right, _) => Turn::Move(1, 0),
            (Key::Up, _) => Turn::Move(0, -1),
            (Key::Down, _) => Turn::Move(0, 1),
            (Key::Delete, _) => Turn::Close,
            (Key::Enter | Key::Escape, _) => {
                self.on = false;
                self.mute = Some(key);
                if key == Key::Enter { Turn::Take } else { Turn::Drop }
            }
            (Key::Other, _) => return (true, None),
        };
        (true, Some(turn))
    }
}

/// The windows in the order in which they were used, the latest first. Those nobody used yet
/// follow as they lie on top of each other.
pub fn order(windows: &[isize], used: &[isize], stack: &[isize]) -> Vec<isize> {
    let mut out: Vec<isize> = vec![];
    for h in used.iter().chain(stack).chain(windows) {
        if windows.contains(h) && !out.contains(h) {
            out.push(*h);
        }
    }
    out
}

/// The windows on offer, and the chosen one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deal {
    pub all: Vec<isize>,
    pub at: usize,
}

impl Deal {
    /// `front` is the window in use. The first step leads away from it, and if none is in use,
    /// to the one that was used last.
    pub fn new(all: Vec<isize>, front: isize, back: bool) -> Self {
        let at = if back { all.len().saturating_sub(1) } else { usize::from(all.len() > 1 && all[0] == front) };
        Self { all, at }
    }

    pub fn chosen(&self) -> Option<isize> {
        self.all.get(self.at).copied()
    }

    /// Goes round. A key that is held down stops at the end.
    pub fn step(&mut self, back: bool, again: bool) {
        let n = self.all.len();
        if n == 0 || again && self.at == if back { 0 } else { n - 1 } {
            return;
        }
        self.at = (self.at + if back { n - 1 } else { 1 }) % n;
    }

    /// Goes to the side as `step` does, or to the closest one in the row above or below.
    pub fn go(&mut self, x: i32, y: i32, lay: &Lay) {
        if y == 0 {
            return self.step(x < 0, false);
        }
        let Some(row) = lay.rows.iter().position(|r| r.contains(&self.at)) else { return };
        let to = (row as i32 + y).rem_euclid(lay.rows.len() as i32) as usize;
        let mid = |i: usize| lay.middle(i);
        let here = mid(self.at);
        if to != row {
            self.at = lay.rows[to].clone().min_by(|a, b| (mid(*a) - here).abs().total_cmp(&(mid(*b) - here).abs())).unwrap_or(self.at);
        }
    }

    /// Windows that are gone leave. The choice stays with its window, or goes to the next one.
    pub fn keep(&mut self, there: impl Fn(isize) -> bool) {
        let before = self.all[..self.at.min(self.all.len())].iter().filter(|h| there(**h)).count();
        self.all.retain(|h| there(*h));
        self.at = before.min(self.all.len().saturating_sub(1));
    }
}

/// Where the cards stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lay {
    /// Height of a picture.
    pub high: f32,
    /// Width of every card.
    pub wide: Vec<f32>,
    pub rows: Vec<Range<usize>>,
    /// Rows that can be seen at the same time.
    pub fits: usize,
    /// Width and height of all of it.
    pub size: (f32, f32),
}

impl Lay {
    pub const GAP: f32 = 8.0;
    /// Around a picture in its card, and the line with the title above it.
    pub const PAD: f32 = 9.0;
    pub const HEAD: f32 = 34.0;
    const HIGH: [f32; 6] = [168.0, 146.0, 126.0, 108.0, 92.0, 78.0];

    /// The largest pictures with which everything fits into `room`. `shapes` are widths for
    /// one of height.
    pub fn new(shapes: &[f32], room: (f32, f32)) -> Self {
        let mut out = Self::default();
        for high in Self::HIGH {
            out = Self::with(shapes, room.0, high);
            let row = out.row();
            out.fits = (((room.1 + Self::GAP) / (row + Self::GAP)) as usize).clamp(1, out.rows.len().max(1));
            out.size.1 = out.fits as f32 * (row + Self::GAP) - Self::GAP;
            if out.fits >= out.rows.len() {
                break;
            }
        }
        out
    }

    fn with(shapes: &[f32], room: f32, high: f32) -> Self {
        let wide: Vec<f32> = shapes.iter().map(|s| ((s * high).clamp(high * 0.95, high * 2.1).max(136.0) + 2.0 * Self::PAD).min(room).round()).collect();
        // Rows of about the same length look better than a full one and a rest.
        let whole: f32 = wide.iter().map(|w| w + Self::GAP).sum();
        let (mut many, mut x) = (1usize, 0.0);
        for w in &wide {
            if x > 0.0 && x + w > room {
                (many, x) = (many + 1, 0.0);
            }
            x += w + Self::GAP;
        }
        let mut goal = whole / many as f32;
        loop {
            let (mut rows, mut from, mut x) = (vec![], 0, 0.0);
            for (i, w) in wide.iter().enumerate() {
                if i > from && (x + w > room || x + w * 0.5 > goal && rows.len() + 1 < many) {
                    rows.push(from..i);
                    (from, x) = (i, 0.0);
                }
                x += w + Self::GAP;
            }
            if from < wide.len() {
                rows.push(from..wide.len());
            }
            // The first try can leave too much for the last row.
            if rows.len() <= many || goal >= room {
                let long = rows.iter().map(|r| Self::length(&wide[r.clone()])).fold(0.0, f32::max);
                return Self { high, wide, rows, fits: 1, size: (long, 0.0) };
            }
            goal = (goal * 1.06).min(room);
        }
    }

    fn length(wide: &[f32]) -> f32 {
        wide.iter().map(|w| w + Self::GAP).sum::<f32>() - Self::GAP
    }

    /// Height of a card.
    pub fn row(&self) -> f32 {
        self.high + Self::HEAD + Self::PAD
    }

    /// The middle of a card, measured from the middle of its row.
    fn middle(&self, i: usize) -> f32 {
        let Some(row) = self.rows.iter().find(|r| r.contains(&i)) else { return 0.0 };
        Self::length(&self.wide[row.start..=i]) - self.wide[i] / 2.0 - Self::length(&self.wide[row.clone()]) / 2.0
    }

    /// The first row to show, so that the chosen one is seen and as little as possible moves.
    pub fn first(&self, at: usize, before: usize) -> usize {
        let row = self.rows.iter().position(|r| r.contains(&at)).unwrap_or(0);
        before.clamp((row + 1).saturating_sub(self.fits), row).min(self.rows.len().saturating_sub(self.fits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT: Held = Held { alt: true, shift: false, ctrl: false, win: false };
    const NONE: Held = Held { alt: false, shift: false, ctrl: false, win: false };

    #[test]
    fn a_quick_tap_takes_the_next_window() {
        let mut g = Grip::default();
        assert_eq!(g.press(Key::Alt, false, ALT, true), (false, None));
        assert_eq!(g.press(Key::Tab, false, ALT, true), (true, Some(Turn::Step { back: false, again: false })));
        assert_eq!(g.press(Key::Tab, true, ALT, true), (true, None));
        // Windows has to hear that Alt is up, or it stays down for everyone.
        assert_eq!(g.press(Key::Alt, true, NONE, true), (false, Some(Turn::Take)));
        assert!(!g.on);
        // Alt may be up before Tab is.
        g.press(Key::Tab, false, ALT, true);
        g.press(Key::Alt, true, NONE, true);
        assert_eq!(g.press(Key::Tab, true, NONE, true), (true, None));
        assert_eq!(g.press(Key::Tab, false, NONE, true), (false, None));
        assert_eq!(g.press(Key::Tab, true, NONE, true), (false, None));
    }

    #[test]
    fn what_is_not_ours_goes_to_windows() {
        let mut g = Grip::default();
        for (held, may) in [(ALT, false), (NONE, true), (Held { ctrl: true, ..ALT }, true), (Held { win: true, ..ALT }, true)] {
            assert_eq!(g.press(Key::Tab, false, held, may), (false, None));
            assert_eq!(g.press(Key::Tab, true, held, may), (false, None));
        }
        for key in [Key::Enter, Key::Escape, Key::Left, Key::Other, Key::Alt, Key::Free] {
            assert_eq!(g.press(key, false, ALT, true), (false, None));
            assert_eq!(g.press(key, true, ALT, true), (false, None));
        }
    }

    #[test]
    fn keys_while_it_is_open() {
        let mut g = Grip::default();
        g.press(Key::Tab, false, ALT, true);
        assert_eq!(g.press(Key::Tab, false, ALT, true).1, Some(Turn::Step { back: false, again: true }));
        g.press(Key::Tab, true, ALT, true);
        // Once it is open it goes on, whatever comes to the front.
        assert_eq!(g.press(Key::Tab, false, Held { shift: true, ..ALT }, false).1, Some(Turn::Step { back: true, again: false }));
        assert_eq!(g.press(Key::Down, false, ALT, true), (true, Some(Turn::Move(0, 1))));
        assert_eq!(g.press(Key::Other, false, ALT, true), (true, None));
        assert_eq!(g.press(Key::Free, false, ALT, true), (false, None));
        assert_eq!(g.press(Key::Delete, false, ALT, true), (true, Some(Turn::Close)));
        assert!(g.on);
        // Enter that is still down must not make the opened window go full screen.
        assert_eq!(g.press(Key::Enter, false, ALT, true), (true, Some(Turn::Take)));
        assert_eq!(g.press(Key::Enter, false, ALT, true), (true, None));
        assert_eq!(g.press(Key::Enter, true, ALT, true), (true, None));
        assert_eq!(g.press(Key::Enter, false, ALT, true), (false, None));
        g.press(Key::Tab, false, ALT, true);
        assert_eq!(g.press(Key::Escape, false, ALT, true), (true, Some(Turn::Drop)));
        assert_eq!(g.press(Key::Alt, true, NONE, true), (false, None));
    }

    #[test]
    fn the_latest_comes_first() {
        assert_eq!(order(&[1, 2, 3, 4, 5], &[3, 9, 1, 3], &[5, 1, 2, 3]), [3, 1, 5, 2, 4]);
        assert!(order(&[], &[1], &[1]).is_empty());
    }

    #[test]
    fn the_first_step_leads_away_from_the_window_in_use() {
        let all = vec![7, 8, 9];
        assert_eq!(Deal::new(all.clone(), 7, false).chosen(), Some(8));
        assert_eq!(Deal::new(all.clone(), 7, true).chosen(), Some(9));
        // On the empty desktop it leads back to the last one.
        assert_eq!(Deal::new(all, 0, false).chosen(), Some(7));
        assert_eq!(Deal::new(vec![7], 7, false).chosen(), Some(7));
        assert_eq!(Deal::new(vec![], 7, true).chosen(), None);
    }

    #[test]
    fn it_goes_round_and_a_held_key_stops() {
        let mut d = Deal { all: vec![1, 2, 3], at: 2 };
        d.step(false, true);
        assert_eq!(d.at, 2);
        d.step(false, false);
        assert_eq!(d.at, 0);
        d.step(true, true);
        assert_eq!(d.at, 0);
        d.step(true, false);
        assert_eq!(d.at, 2);
        Deal::default().step(false, false);
    }

    #[test]
    fn closed_windows_leave() {
        let mut d = Deal { all: vec![1, 2, 3, 4], at: 2 };
        d.keep(|h| h != 1);
        assert_eq!(d.chosen(), Some(3));
        d.keep(|h| h != 3);
        assert_eq!(d.chosen(), Some(4));
        d.keep(|h| h != 4);
        assert_eq!(d.chosen(), Some(2));
        d.keep(|_| false);
        assert_eq!(d.chosen(), None);
    }

    #[test]
    fn everything_fits_and_nobody_is_left_out() {
        for room in [(1600.0, 800.0), (1100.0, 560.0), (600.0, 900.0), (300.0, 300.0)] {
            for n in 0..60usize {
                let shapes: Vec<f32> = (0..n).map(|i| [1.78, 0.6, 1.3, 3.5, 0.05][i % 5]).collect();
                let l = Lay::new(&shapes, room);
                assert!(l.size.0 <= room.0 && (l.size.1 <= room.1 || l.fits == 1), "{n} in {room:?}: {l:?}");
                assert_eq!(l.rows.iter().flat_map(|r| r.clone()).collect::<Vec<_>>(), (0..n).collect::<Vec<_>>());
                for at in 0..n {
                    let first = l.first(at, 0);
                    assert!(l.rows[first..(first + l.fits).min(l.rows.len())].iter().any(|r| r.contains(&at)));
                }
            }
        }
        // A few windows get the largest pictures, in one row.
        let few = Lay::new(&[1.78; 4], (1600.0, 800.0));
        assert!(few.high == Lay::HIGH[0] && few.rows.len() == 1);
        // Several rows are about even.
        assert_eq!(Lay::new(&[1.78; 9], (1600.0, 800.0)).rows, [0..3, 3..6, 6..9]);
        assert_eq!(Lay::new(&[1.78; 5], (1600.0, 800.0)).rows, [0..3, 3..5]);
    }

    #[test]
    fn up_and_down_go_to_the_closest() {
        // A row of three above a row of two.
        let l = Lay::new(&[1.78; 5], (1600.0, 800.0));
        let mut d = Deal { all: (1..=5).collect(), at: 0 };
        d.go(0, 1, &l);
        assert_eq!(d.at, 3);
        d.go(1, 0, &l);
        d.go(0, 1, &l);
        assert!(d.at == 1 || d.at == 2);
        d.go(1, 0, &l);
        d.go(0, -1, &l);
        assert!(d.at >= 3);
    }
}
