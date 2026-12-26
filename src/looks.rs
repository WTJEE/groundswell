//! How everything looks: every size with its limits, what is shown, the colour, and the
//! way back from a change.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Every size that can be changed on its own. Those on the bar are in parts of what fits
/// its height, so that they grow with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Bar,
    Round,
    Start,
    Load,
    LoadText,
    Icons,
    Space,
    Shot,
    Cover,
    Song,
    Title,
    Tray,
    Status,
    Clock,
    Date,
    WaveHigh,
    WaveLight,
    MenuWide,
    MenuHigh,
    Menu,
    Day,
    Quick,
    Text,
}

pub struct About {
    /// In the file.
    key: &'static str,
    pub name: &'static str,
    pub least: f32,
    pub most: f32,
    pub step: f32,
    pub normal: f32,
    /// In points. The others are in percent.
    pub points: bool,
}

pub const COUNT: usize = 23;

const fn part(key: &'static str, name: &'static str, least: f32, most: f32) -> About {
    About { key, name, least, most, step: 5., normal: 100., points: false }
}

const fn points(key: &'static str, name: &'static str, least: f32, most: f32, step: f32, normal: f32) -> About {
    About { key, name, least, most, step, normal, points: true }
}

/// In the order of `Knob`.
static ABOUT: [About; COUNT] = [
    points("bar", "Height", 36., 96., 1., 48.),
    part("round", "Roundness", 0., 100.),
    part("start", "Symbol", 60., 150.),
    part("load", "Symbols", 60., 160.),
    part("load_text", "Text", 60., 170.),
    part("icons", "Icons", 50., 150.),
    part("space", "Space between", 25., 350.),
    part("shot", "Size", 50., 120.),
    part("cover", "Picture", 50., 120.),
    part("song", "Text", 60., 170.),
    part("title", "Longest title", 40., 400.),
    part("tray", "Icons", 60., 170.),
    part("status", "Symbols", 60., 170.),
    part("clock", "Time", 60., 190.),
    part("date", "Date", 60., 190.),
    part("wave_high", "Height", 30., 200.),
    part("wave_light", "Strength", 20., 200.),
    points("menu_wide", "Width", 420., 1200., 20., 640.),
    points("menu_high", "Height", 360., 1000., 20., 620.),
    part("menu", "Contents", 75., 200.),
    part("day", "Size", 75., 200.),
    part("quick", "Size", 75., 200.),
    part("text", "Size", 80., 112.),
];

impl Knob {
    pub fn about(self) -> &'static About {
        &ABOUT[self as usize]
    }

    /// The value as its owner reads it.
    pub fn say(self, v: f32) -> String {
        format!("{} {}", v.round(), if self.about().points { "px" } else { "%" })
    }

    /// By its name in the file.
    pub fn named(key: &str) -> Option<Self> {
        Element::BAR.iter().chain(&Element::PANELS).flat_map(|e| e.about().2).copied().find(|k| k.about().key == key)
    }
}

/// What can be chosen in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Bar,
    Start,
    Load,
    Programs,
    Shot,
    Song,
    Tray,
    Status,
    Clock,
    Waves,
    Colour,
    Menu,
    Day,
    Quick,
    Text,
}

impl Element {
    pub const BAR: [Self; 11] = [Self::Bar, Self::Start, Self::Load, Self::Programs, Self::Shot, Self::Song, Self::Tray, Self::Status, Self::Clock, Self::Waves, Self::Colour];
    pub const PANELS: [Self; 4] = [Self::Menu, Self::Day, Self::Quick, Self::Text];

    /// Name, symbol, and its sizes. The first one follows the wheel.
    pub fn about(self) -> (&'static str, &'static str, &'static [Knob]) {
        match self {
            Self::Bar => ("Whole bar", "bar", &[Knob::Bar, Knob::Round]),
            Self::Start => ("Start button", "wave", &[Knob::Start]),
            Self::Load => ("Processor and memory", "chip", &[Knob::Load, Knob::LoadText]),
            Self::Programs => ("Programs", "windows", &[Knob::Icons, Knob::Space]),
            Self::Shot => ("Screenshot", "screenshot", &[Knob::Shot]),
            Self::Song => ("Song", "songs", &[Knob::Song, Knob::Cover, Knob::Title]),
            Self::Tray => ("Background icons", "dots", &[Knob::Tray]),
            Self::Status => ("Network and volume", "wifi", &[Knob::Status]),
            Self::Clock => ("Clock", "clock", &[Knob::Clock, Knob::Date]),
            Self::Waves => ("Waves", "sound", &[Knob::WaveHigh, Knob::WaveLight]),
            Self::Colour => ("Colour", "picker", &[]),
            Self::Menu => ("Start menu", "list", &[Knob::MenuWide, Knob::MenuHigh, Knob::Menu]),
            Self::Day => ("Day panel", "calendar", &[Knob::Day]),
            Self::Quick => ("Quick settings", "sliders", &[Knob::Quick]),
            Self::Text => ("Text in panels", "text", &[Knob::Text]),
        }
    }

    pub fn name(self) -> &'static str {
        self.about().0
    }
}

pub const BLUE: u32 = 0x4C9DFF;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub struct Look {
    size: [f32; COUNT],
    /// Never, with music, or always.
    pub waves: u8,
    /// Programs beside the start button instead of in the middle.
    pub left: bool,
    /// Processor and memory.
    pub load: bool,
    /// The newest picture of the screen.
    pub shot: bool,
    pub song: bool,
    pub date: bool,
    pub seconds: bool,
    /// How full the battery is, in words.
    pub battery: bool,
    /// The arrow that folds the small icons.
    pub arrow: bool,
    /// The small icons of programs in the background are unfolded.
    pub tray: bool,
    /// The colour of the dust, as it was chosen.
    pub colour: u32,
}

impl Default for Look {
    fn default() -> Self {
        Self { size: std::array::from_fn(|i| ABOUT[i].normal), waves: 2, left: false, load: true, shot: true, song: true, date: true, seconds: false, battery: true, arrow: true, tray: false, colour: BLUE }
    }
}

/// Reads "#4C9DFF", with or without its sign.
pub fn colour(text: &str) -> Option<u32> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    (t.len() == 6 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(t, 16).ok())?
}

impl Look {
    pub fn get(&self, k: Knob) -> f32 {
        self.size[k as usize]
    }

    /// Whole numbers within the limits, whatever is asked for.
    pub fn set(&mut self, k: Knob, v: f32) {
        let a = k.about();
        self.size[k as usize] = if v.is_finite() { v.round().clamp(a.least, a.most) } else { a.normal };
    }

    fn k(&self, k: Knob) -> f32 {
        self.get(k) / 100.
    }

    /// Height of the bar in points.
    pub fn high(&self) -> f32 {
        self.get(Knob::Bar)
    }

    /// How much larger the bar is than the normal one.
    pub fn unit(&self) -> f32 {
        self.high() / 48.
    }

    /// Height of what stands on the bar.
    pub fn inner(&self) -> f32 {
        self.high() - ((self.high() - 40.) / 4. + 6.).clamp(6., 8.)
    }

    /// The corner of something this high.
    pub fn corner(&self, high: f32) -> f32 {
        high / 2. * self.k(Knob::Round)
    }

    /// Symbols fill about a third of the bar.
    fn symbol(&self, k: Knob) -> f32 {
        (self.high() * 0.36 * self.k(k)).min(self.inner() - 12.).round()
    }

    /// Text on the bar, never higher than what it stands on.
    fn words(&self, k: Knob) -> f32 {
        (13.75 * self.unit() * self.k(k)).min(self.inner() * 0.62)
    }

    pub fn icon(&self) -> f32 {
        (self.high() * 0.54 * self.k(Knob::Icons)).min(self.inner() - 6.).round()
    }

    /// Between the icons of two programs, at best and at least.
    pub fn space(&self) -> (f32, f32) {
        let best = 17. * self.unit() * self.k(Knob::Space);
        (best, best.min(6. * self.unit()))
    }

    pub fn start(&self) -> f32 {
        ((self.high() * 0.36 + 4. * self.unit()) * self.k(Knob::Start)).min(self.inner() - 10.).round()
    }

    pub fn load(&self) -> f32 {
        self.symbol(Knob::Load)
    }

    pub fn load_text(&self) -> f32 {
        self.words(Knob::LoadText)
    }

    fn picture(&self, k: Knob) -> f32 {
        let inner = self.inner();
        ((inner - 10. * self.unit()) * self.k(k)).min(inner - 6.).round()
    }

    pub fn cover(&self) -> f32 {
        self.picture(Knob::Cover)
    }

    /// Height of the newest screenshot.
    pub fn shot(&self) -> f32 {
        self.picture(Knob::Shot)
    }

    pub fn song_text(&self) -> f32 {
        self.words(Knob::Song)
    }

    /// As far as a title may get. Larger letters need more room for the same words.
    pub fn title(&self) -> f32 {
        150. / 13.75 * self.song_text() * self.k(Knob::Title)
    }

    pub fn small(&self) -> f32 {
        self.symbol(Knob::Tray)
    }

    pub fn status(&self) -> f32 {
        self.symbol(Knob::Status)
    }

    pub fn status_text(&self) -> f32 {
        self.words(Knob::Status)
    }

    pub fn clock(&self) -> f32 {
        self.words(Knob::Clock)
    }

    pub fn date_text(&self) -> f32 {
        self.words(Knob::Date)
    }

    /// Height and light of the waves, 1 as they always were.
    pub fn sea(&self) -> (f32, f32) {
        (self.k(Knob::WaveHigh), self.k(Knob::WaveLight))
    }

    /// Text in panels.
    pub fn text(&self) -> f32 {
        1.1 * self.k(Knob::Text)
    }

    /// Everything at once, in percent.
    pub fn whole(&self) -> f32 {
        self.unit() * 100.
    }

    /// The same look, larger or smaller as a whole. What stands on the bar follows its height.
    pub fn resized(&self, whole: f32) -> Self {
        let mut to = *self;
        let bar = Knob::Bar.about();
        let whole = whole.clamp(bar.least / 0.48, bar.most / 0.48);
        for k in [Knob::Bar, Knob::MenuWide, Knob::MenuHigh, Knob::Menu, Knob::Day, Knob::Quick] {
            to.set(k, self.get(k) * whole / self.whole());
        }
        to
    }

    /// Everything as it normally is.
    pub fn fresh(&self) -> Self {
        Self { tray: self.tray, ..Self::default() }
    }

    /// One element as it normally is.
    pub fn reset(&self, e: Element) -> Self {
        let (mut to, normal) = (*self, Self::default());
        e.about().2.iter().for_each(|k| to.set(*k, k.about().normal));
        match e {
            Element::Load => to.load = normal.load,
            Element::Programs => to.left = normal.left,
            Element::Shot => to.shot = normal.shot,
            Element::Song => to.song = normal.song,
            Element::Tray => to.arrow = normal.arrow,
            Element::Status => to.battery = normal.battery,
            Element::Clock => (to.date, to.seconds) = (normal.date, normal.seconds),
            Element::Waves => to.waves = normal.waves,
            Element::Colour => to.colour = normal.colour,
            _ => {}
        }
        to
    }

    /// Names and looks to start from. Only sizes, everything else stays as it was chosen.
    pub fn presets(&self) -> [(&'static str, Self); 4] {
        let normal = Self { size: Self::default().size, ..*self };
        [("Compact", normal.resized(80.)), ("Standard", normal), ("Large", normal.resized(125.)), ("Huge", normal.resized(170.))]
    }

    /// Goes a part of the way to another look. Says whether there is more to go.
    pub fn follow(&mut self, to: &Self, dt: f32) -> bool {
        let from = self.size;
        *self = *to;
        let mut more = false;
        for (i, from) in from.into_iter().enumerate() {
            let left = (from - to.size[i]) * (-dt * 24.).exp();
            if left.abs() > 0.4 {
                self.size[i] += left;
                more = true;
            }
        }
        more
    }

    /// Files from before had three sizes for the bar, its icons and all text.
    fn old(m: &Map<String, Value>) -> Self {
        let n = |key: &str| m.get(key).and_then(Value::as_f64).filter(|n| *n >= 0.).map_or(1, |n| n.min(2.) as usize);
        let (bar, text) = ([40., 48., 56.][n("bar")], [1., 1.1, 1.22][n("text")]);
        let mut l = Self::default();
        l.set(Knob::Bar, bar);
        l.set(Knob::Icons, [85., 100., 119.][n("icons")]);
        l.set(Knob::Text, text / 1.1 * 100.);
        // Text and the space between programs did not grow with the bar.
        for (k, was) in [(Knob::Clock, text / 1.1), (Knob::Date, text / 1.1), (Knob::Song, text / 1.1), (Knob::LoadText, text / 1.1), (Knob::Space, 1.)] {
            l.set(k, was * 48. / bar * 100.);
        }
        l.set(Knob::Title, 110. / text);
        l
    }
}

impl From<Value> for Look {
    /// Takes what makes sense and leaves the rest as it normally is.
    fn from(v: Value) -> Self {
        let Value::Object(m) = v else { return Self::default() };
        let mut l = match m.get("size") {
            None => Self::old(&m),
            Some(size) => {
                let mut l = Self::default();
                for (i, a) in ABOUT.iter().enumerate() {
                    if let Some(v) = size.get(a.key).and_then(Value::as_f64) {
                        l.size[i] = (v.round() as f32).clamp(a.least, a.most);
                    }
                }
                l
            }
        };
        let flag = |to: &mut bool, key: &str| *to = m.get(key).and_then(Value::as_bool).unwrap_or(*to);
        flag(&mut l.left, "left");
        flag(&mut l.load, "load");
        flag(&mut l.shot, "shot");
        flag(&mut l.song, "song");
        flag(&mut l.date, "date");
        flag(&mut l.seconds, "seconds");
        flag(&mut l.battery, "battery");
        flag(&mut l.arrow, "arrow");
        flag(&mut l.tray, "tray");
        l.waves = m.get("waves").and_then(Value::as_u64).map_or(l.waves, |w| w.min(2) as u8);
        l.colour = m.get("colour").and_then(Value::as_str).and_then(colour).unwrap_or(l.colour);
        l
    }
}

impl From<Look> for Value {
    fn from(l: Look) -> Self {
        let size: Map<_, _> = ABOUT.iter().zip(l.size).map(|(a, v)| (a.key.to_string(), json!(v as i64))).collect();
        json!({
            "size": size, "waves": l.waves, "left": l.left, "load": l.load, "shot": l.shot, "song": l.song, "date": l.date, "seconds": l.seconds,
            "battery": l.battery, "arrow": l.arrow, "tray": l.tray, "colour": format!("#{:06X}", l.colour),
        })
    }
}

/// The way back. All that one hand does in one go is one step.
#[derive(Default)]
pub struct Steps {
    back: Vec<Look>,
    ahead: Vec<Look>,
    moving: bool,
}

impl Steps {
    const MOST: usize = 100;

    /// Something changes. `before` is how it looked until now.
    pub fn change(&mut self, before: Look) {
        if !std::mem::replace(&mut self.moving, true) {
            if self.back.len() == Self::MOST {
                self.back.remove(0);
            }
            self.back.push(before);
            self.ahead.clear();
        }
    }

    /// The hand rests.
    pub fn rest(&mut self, now: &Look) {
        if std::mem::take(&mut self.moving) && self.back.last().is_some_and(|l| same(l, now)) {
            self.back.pop();
        }
    }

    /// How it looked when the hand began to move.
    pub fn base(&self) -> Option<Look> {
        self.back.last().copied().filter(|_| self.moving)
    }

    pub fn undo(&mut self, now: &Look) -> Option<Look> {
        self.rest(now);
        let to = self.back.pop()?;
        self.ahead.push(*now);
        Some(Look { tray: now.tray, ..to })
    }

    pub fn redo(&mut self, now: &Look) -> Option<Look> {
        self.rest(now);
        let to = self.ahead.pop()?;
        self.back.push(*now);
        Some(Look { tray: now.tray, ..to })
    }

    /// Whether there is something to undo, and to do again.
    pub fn any(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.ahead.is_empty())
    }
}

/// Folding the small icons is no change of the look.
fn same(a: &Look, b: &Look) -> bool {
    *a == Look { tray: a.tray, ..*b }
}

#[cfg(test)]
mod tests {
    use super::{ABOUT, BLUE, COUNT, Knob, Look, Steps, colour};

    fn read(text: &str) -> Look {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn every_size_has_its_place() {
        for a in &ABOUT {
            assert!(std::ptr::eq(Knob::named(a.key).unwrap().about(), a), "{}", a.key);
            assert!(a.least < a.normal && a.normal <= a.most);
        }
    }

    #[test]
    fn old_files_look_as_before() {
        for (b, high) in [40.0f32, 48., 56.].into_iter().enumerate() {
            for (i, icon) in [0.46, 0.54, 0.64].into_iter().enumerate() {
                for (t, text) in [1.0f32, 1.1, 1.22].into_iter().enumerate() {
                    let l = read(&format!(r#"{{"bar":{b},"icons":{i},"text":{t},"waves":1,"left":true,"load":false,"song":false,"tray":true}}"#));
                    assert_eq!((l.high(), l.icon()), (high, (high * icon).round()), "{b} {i} {t}");
                    assert_eq!(l.inner(), high - if high >= 46. { 8. } else { 6. });
                    assert_eq!(l.status(), (high * 0.36).round());
                    assert!((l.text() - text).abs() < 0.006);
                    for size in [l.clock(), l.date_text(), l.song_text(), l.load_text()] {
                        assert!((size - 12.5 * text).abs() < 0.1, "{size} for {b} {t}");
                    }
                    assert!((l.space().0 - 17.).abs() < 0.2 && (l.title() - 150.).abs() < 2.);
                    assert!(l.waves == 1 && l.left && l.tray && !l.load && !l.song);
                }
            }
        }
        assert_eq!(read(r#"{"bar":1,"icons":1,"text":1,"waves":2}"#), Look::default());
        assert_eq!(read("{}"), Look::default());
    }

    #[test]
    fn nonsense_stays_within_the_limits() {
        assert_eq!(read(r#"{"bar":250,"icons":-3,"text":"big","waves":99}"#), Look { waves: 2, ..read(r#"{"bar":2}"#) });
        let l = read(r##"{"size":{"bar":9999,"icons":-5,"clock":"x","load":1e30,"space":null,"other":3},"waves":-1,"left":"yes","colour":"#12345"}"##);
        assert_eq!((l.high(), l.get(Knob::Icons), l.get(Knob::Clock), l.get(Knob::Load), l.get(Knob::Space)), (96., 50., 100., 160., 100.));
        assert!(l.waves == 2 && !l.left && l.colour == BLUE);
        let mut l = Look::default();
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            l.set(Knob::Bar, v);
            assert_eq!(l.high(), 48.);
        }
    }

    #[test]
    fn what_is_written_is_read_again() {
        let mut l = Look { left: true, seconds: true, battery: false, arrow: false, colour: 0xF277B6, ..Default::default() };
        ABOUT.iter().enumerate().for_each(|(i, a)| l.size[i] = a.least + i as f32);
        assert_eq!(read(&serde_json::to_string(&l).unwrap()), l);
        assert!(serde_json::to_string(&l).unwrap().contains(r##""colour":"#F277B6""##));
    }

    #[test]
    fn everything_fits_the_bar_at_every_size() {
        for high in 36..=96 {
            for part in [0f32, 100., 1000.] {
                let mut l = Look::default();
                (1..COUNT).for_each(|i| l.size[i] = part.clamp(ABOUT[i].least, ABOUT[i].most));
                l.set(Knob::Bar, high as f32);
                let inner = l.inner();
                for s in [l.icon(), l.start(), l.cover(), l.load(), l.small(), l.status()] {
                    assert!(s >= 7. && s <= inner - 5.5, "{s} in {inner}");
                }
                for t in [l.clock(), l.date_text(), l.load_text(), l.song_text(), l.status_text()] {
                    assert!((6. ..=inner * 0.62).contains(&t), "{t} in {inner}");
                }
            }
        }
    }

    #[test]
    fn everything_grows_together() {
        let l = Look::default();
        let big = l.resized(200.);
        assert_eq!((big.high(), big.get(Knob::Day), big.get(Knob::MenuHigh), big.get(Knob::Icons)), (96., 200., 1000., 100.));
        assert_eq!(l.resized(5000.), big);
        assert_eq!(l.resized(0.).high(), 36.);
        assert_eq!(l.presets().map(|p| p.1.high()), [38., 48., 60., 82.]);
        assert_eq!(l.resized(l.whole()), l);
    }

    #[test]
    fn a_look_is_reached_and_then_rests() {
        let (mut l, to) = (Look::default(), Look::default().resized(170.));
        let frames = (0..200).take_while(|_| l.follow(&to, 0.016)).count();
        assert!(l == to && (5..25).contains(&frames), "{frames}");
        assert!(!l.follow(&to, 0.016));
    }

    #[test]
    fn one_hand_is_one_step_back() {
        let (mut s, mut l) = (Steps::default(), Look::default());
        let turn = |s: &mut Steps, l: &mut Look, k, v| {
            s.change(*l);
            l.set(k, v);
        };
        (49..70).for_each(|v| turn(&mut s, &mut l, Knob::Bar, v as f32));
        assert_eq!(s.base(), Some(Look::default()));
        s.rest(&l);
        assert_eq!(s.base(), None);
        turn(&mut s, &mut l, Knob::Clock, 130.);
        l.tray = true;
        let latest = l;
        l = s.undo(&l).unwrap();
        assert_eq!((l.high(), l.get(Knob::Clock), l.tray), (69., 100., true));
        l = s.undo(&l).unwrap();
        assert_eq!(l, Look { tray: true, ..Default::default() });
        assert!(s.undo(&l).is_none() && s.any() == (false, true));
        l = s.redo(&l).unwrap();
        l = s.redo(&l).unwrap();
        assert!(l == latest && s.redo(&l).is_none());
        // Something new ends the way ahead.
        l = s.undo(&l).unwrap();
        turn(&mut s, &mut l, Knob::Round, 0.);
        s.rest(&l);
        assert_eq!(s.any(), (true, false));
        // Back to where it began is no step at all.
        let before = s.back.len();
        turn(&mut s, &mut l, Knob::Round, 50.);
        turn(&mut s, &mut l, Knob::Round, 0.);
        s.rest(&l);
        assert_eq!(s.back.len(), before);
        for i in 0..300 {
            turn(&mut s, &mut l, Knob::Round, (i % 90) as f32 + 1.);
            s.rest(&l);
        }
        assert_eq!(s.back.len(), Steps::MOST);
    }

    #[test]
    fn colours_are_read() {
        assert_eq!((colour("#4c9dff"), colour(" F277B6 "), colour("#fff"), colour("+12345"), colour("ł1234")), (Some(BLUE), Some(0xF277B6), None, None, None));
    }
}
