//! What finds room on the bar, and what gives way first when it gets narrow: the title of
//! the song, the curve, the space between programs, most words of a message, then the song,
//! then processor and memory. After that programs get smaller, and small icons go.
//! The clock always stays.

/// What wants to stand on the bar, in points.
#[derive(Clone, Copy, Debug, Default)]
pub struct Want {
    /// From one edge of the bar to the other, and between two things on it.
    pub wide: f32,
    pub gap: f32,
    pub start: f32,
    /// Without its curve. Nothing if it is not shown.
    pub load: Option<f32>,
    pub curve: f32,
    /// How many programs, their icons, and the space between them at best and at least.
    pub programs: usize,
    pub icon: f32,
    pub space: (f32, f32),
    /// Around the programs, and between two of them in any case.
    pub edge: f32,
    pub seam: f32,
    /// Without its title.
    pub song: Option<f32>,
    /// The title at best and at least.
    pub title: (f32, f32),
    /// A message without its words, and the words.
    pub message: Option<(f32, f32)>,
    /// Small icons, and how much each of them takes.
    pub small: (usize, f32),
    /// Symbols and clock.
    pub right: f32,
    /// Programs stand in the middle, as long as they can.
    pub middle: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    pub load: bool,
    pub curve: bool,
    pub song: bool,
    pub title: f32,
    pub words: f32,
    pub icon: f32,
    pub space: f32,
    pub small: usize,
    /// The most all programs together may take.
    pub programs: f32,
}

/// The part of a message that is worth more than the song.
const SOME: f32 = 0.45;

impl Want {
    fn programs(&self, icon: f32, space: f32) -> f32 {
        self.edge + self.programs as f32 * (icon + space) + self.programs.saturating_sub(1) as f32 * self.seam
    }

    pub fn fit(&self) -> Fit {
        let (best, least) = (self.space.0, self.space.0.min(self.space.1));
        let n = self.programs.max(1) as f32;
        let with = |v: Option<f32>, on: bool| v.filter(|_| on).map_or(0., |v| v + self.gap);
        let words = self.message.map_or(0., |m| m.1);
        let mut fit = Fit { icon: self.icon, space: least, small: self.small.0, words, ..Default::default() };
        // What stands there in any case.
        let fixed = self.start + self.gap + self.message.map_or(0., |m| m.0 + self.gap) + self.gap + self.right;
        let small = self.small.0 as f32 * self.small.1;
        for (song, load) in [(true, true), (false, true), (false, false)] {
            let (song, load) = (song && self.song.is_some(), load && self.load.is_some());
            let title = if song { self.title } else { (0., 0.) };
            let least_title = title.0.min(title.1);
            let mut free = self.wide - fixed - small - words * SOME - with(self.song, song) - with(self.load, load) - least_title - self.programs(self.icon, least);
            if free < 0. {
                continue;
            }
            (fit.song, fit.load) = (song, load);
            let mut take = |want: f32| {
                let got = want.min(free);
                free -= got;
                got
            };
            fit.words = words * SOME + take(words * (1. - SOME));
            fit.space = least + take((best - least) * n) / n;
            fit.curve = load && free_for(&mut take, self.curve);
            fit.title = least_title + take(title.0 - least_title);
            fit.programs = self.programs(fit.icon, fit.space);
            if self.middle && song {
                // A shorter title is better than programs that leave the middle.
                let side = (self.wide - fit.programs) / 2. - self.gap;
                let rest = with(self.song, true) + small + fit.words + self.message.map_or(0., |m| m.0 + self.gap) + self.right;
                // Unless they have to leave it anyway.
                if side - rest >= least_title {
                    fit.title = fit.title.min(side - rest);
                }
            }
            return fit;
        }
        // Not even programs and clock fit side by side.
        let bare = self.wide - fixed;
        fit.words = words.min((bare - small - self.programs(self.icon, least)).max(0.));
        loop {
            // Half as large is enough to give way for small icons.
            let smallest = if fit.small > 0 { self.icon * 0.5 } else { 0. }.max(16.).min(self.icon);
            // Icons and the space between them shrink alike.
            let room = bare - fit.words - fit.small as f32 * self.small.1;
            let part = ((room - self.programs(0., 0.)) / (n * (self.icon + least))).min(1.);
            fit.icon = if part < 1. { (self.icon * part).floor().max(smallest) } else { self.icon };
            fit.space = least * fit.icon / self.icon;
            fit.programs = self.programs(fit.icon, fit.space).min(room.max(0.));
            if fit.small == 0 || self.programs(fit.icon, fit.space) <= room {
                return fit;
            }
            fit.small -= 1;
        }
    }
}

/// All or nothing.
fn free_for(take: &mut impl FnMut(f32) -> f32, want: f32) -> bool {
    let got = take(want);
    if got < want {
        take(-got);
    }
    got >= want
}

#[cfg(test)]
mod tests {
    use super::{Fit, Want};

    fn normal(wide: f32, unit: f32, programs: usize) -> Want {
        Want {
            wide: wide - 16.,
            gap: 8.,
            start: 40. * unit,
            load: Some(150. * unit),
            curve: 55. * unit,
            programs,
            icon: 26. * unit,
            space: (17. * unit, 6. * unit),
            edge: 12. * unit,
            seam: 2. * unit,
            song: Some(110. * unit),
            title: (150. * unit, 45. * unit),
            message: None,
            small: (0, 31. * unit),
            right: 210. * unit,
            middle: true,
        }
    }

    fn taken(w: &Want, f: &Fit) -> f32 {
        let mut all = w.start + w.gap + f.programs + w.gap + w.right + f.small as f32 * w.small.1;
        all += w.message.map_or(0., |m| m.0 + w.gap + f.words);
        all += if f.song { w.song.unwrap() + w.gap + f.title } else { 0. };
        all + if f.load { w.load.unwrap() + w.gap + if f.curve { w.curve } else { 0. } } else { 0. }
    }

    #[test]
    fn a_wide_bar_shows_everything_as_wanted() {
        let f = normal(1920., 1., 8).fit();
        assert_eq!(f, Fit { load: true, curve: true, song: true, title: 150., words: 0., icon: 26., space: 17., small: 0, programs: 12. + 8. * 43. + 14. });
    }

    #[test]
    fn nothing_ever_sticks_out() {
        for wide in (640..3000).step_by(37) {
            for unit in [0.75, 1., 1.3, 2.] {
                for programs in [0, 1, 7, 20, 60] {
                    for (small, message, middle) in [(0, None, true), (12, Some((40., 220.)), false), (30, Some((40., 100.)), true)] {
                        let w = Want { small: (small, 31. * unit), message, middle, ..normal(wide as f32, unit, programs) };
                        let f = w.fit();
                        let all = taken(&w, &f);
                        // Below this only start button and clock are left, and those are never cut.
                        let least = w.start + w.right + 2. * w.gap + message.map_or(0., |m| m.0 + w.gap);
                        assert!(all <= w.wide.max(least) + 0.1, "{all} of {} with {w:?} {f:?}", w.wide);
                        assert!(f.icon >= w.icon.min(16.) && f.icon <= w.icon && f.space <= w.space.0 + 0.01 && f.title <= w.title.0 + 0.01 && f.words <= 220.);
                    }
                }
            }
        }
    }

    #[test]
    fn things_give_way_in_their_order() {
        let rank = |f: &Fit, w: &Want| (f.title < w.title.0 - 0.1, !f.curve, f.space < w.space.0 - 0.01, !f.song, !f.load);
        let mut last = 0;
        let mut seen = vec![];
        for wide in (500..1500).rev() {
            let w = Want { middle: false, ..normal(wide as f32, 1., 8) };
            let r = rank(&w.fit(), &w);
            let now = if r.4 { 5 } else if r.3 { 4 } else if r.2 { 3 } else if r.1 { 2 } else { r.0 as i32 };
            assert!(now >= last || last >= 3, "{wide}: {r:?}");
            if now > last {
                seen.push(now);
                last = now;
            }
        }
        assert_eq!(seen, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_long_title_does_not_push_programs_aside() {
        let w = Want { title: (600., 45.), ..normal(1920., 1., 12) };
        let f = w.fit();
        let side = (w.wide - f.programs) / 2. - w.gap;
        assert!(f.title < 600. && f.title + 110. + 8. + 210. <= side + 0.1);
    }
}
