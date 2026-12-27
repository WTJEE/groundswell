//! Everything the bar and its panels know, and everything they can do.

use crate::day;
use crate::dust::{self, Tide};
use crate::keep::{Keep, Look, Pin, Plan};
use crate::looks::{Element, Knob, Steps};
use crate::sea;
use crate::sys::{self, Event, Pixels, Tx, apps, audio, desk, files, icons, keys, media, stats, tray};
use crate::ui::shots::Shelf;
use gpui::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// What can open above the bar. Only one of them is open at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum Panel {
    Start,
    Quick,
    Day,
    /// Right click on a program, or on the bar itself.
    Menu(Option<String>),
    /// The windows of a program, below the pointer.
    Peek(String),
    /// How the bar looks.
    Look,
    /// The last pictures of the screen.
    Shots,
    /// The song that is playing, below the pointer.
    Song,
}

/// A program on the bar with its open windows.
#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub open: Option<String>,
    pub pinned: bool,
    pub windows: Vec<apps::Win>,
    /// One of its windows is in front.
    pub front: bool,
}

pub struct Timer {
    pub label: String,
    pub ends: Instant,
    pub length: Duration,
}

impl Timer {
    pub fn left(&self) -> f64 {
        self.ends.saturating_duration_since(Instant::now()).as_secs_f64()
    }
}

/// Small and big picture of a program.
pub type Pair = (Arc<RenderImage>, Arc<RenderImage>);

/// An open panel: what, on which screen, and around which place (pixels of the screen).
#[derive(Clone)]
pub struct Open {
    pub panel: Panel,
    pub monitor: isize,
    pub x: f32,
    pub window: Option<AnyWindowHandle>,
}

pub struct Hub {
    /// Everything is made up, and nothing reaches Windows. For pictures and tests.
    pub demo: bool,
    tx: Tx,
    pub keep: Keep,
    pub tide: Entity<Tide>,
    /// The waves have a layer of their own, as far as is known.
    layered: bool,

    pub desktop: apps::Desktop,
    /// Programs in the order they appeared, so that nothing jumps.
    order: Vec<String>,
    pub apps: Vec<apps::App>,
    icons: HashMap<String, Pair>,
    asked: RefCell<HashSet<String>>,
    pub recent: Vec<files::Hit>,
    /// Which question the files answer, and the files.
    pub files: (u64, Vec<files::Hit>),

    pub sound: audio::Sound,
    pub media: Option<media::Media>,
    pub cover: Option<Arc<RenderImage>>,
    pub stats: stats::Stats,
    /// Processor load, the latest last, 0..1.
    pub load: VecDeque<f32>,
    pub settings: desk::Settings,
    /// Programs in the background, and their pictures.
    pub tray: Vec<(tray::Item, Arc<RenderImage>)>,
    pub awake: bool,
    pub starts_with_windows: bool,
    /// What was copied, the latest first, and when. In memory only.
    pub clips: Vec<(String, Instant)>,
    /// Pictures of the screen.
    pub shots: Shelf,
    /// Year, month, day, hour, minute, second.
    pub clock: [u32; 6],
    pub timer: Option<Timer>,
    /// Icon and text of a short message on the bar.
    pub notice: Option<(&'static str, String, Instant)>,
    /// While a colour is being picked.
    pub colour: Option<[u8; 3]>,

    pub open: Option<Open>,
    /// Width and height of the screen it is on, in points.
    pub screen: (f32, f32),
    /// What the editor shows, and what the pointer is over while it is open.
    pub picked: Element,
    pub pointed: Option<Element>,
    /// What the bar leaves out because it is full.
    pub crowded: Vec<Element>,
    pub steps: Steps,
    /// When the look was last changed by hand, and who waits for that hand to rest.
    shaped: Instant,
    resting: Option<Task<()>>,
    held: bool,
    /// What the icons were made for.
    made: icons::Sizes,
    /// The Windows taskbar is shown for a moment, and the bar is not.
    pub revealed: bool,

    pub audio: mpsc::Sender<audio::Do>,
    pub desk: mpsc::Sender<desk::Do>,
    pub player: mpsc::Sender<media::Do>,
    pub finder: mpsc::Sender<(u64, String)>,
    painter: mpsc::Sender<icons::Want>,
    /// How many pixels a point has on the main screen.
    scale: f32,
}

/// The two sizes in which programs show their icon.
fn sizes(look: &Look, scale: f32) -> icons::Sizes {
    // Lifted by the pointer, an icon of the bar takes the big one.
    icons::Sizes((look.icon() * scale).round() as u32, ((look.icon() * 1.17).max(48.0) * scale).round() as u32)
}

fn paint(p: &Pixels) -> Arc<RenderImage> {
    dust::picture(p.w, p.h, p.bgra.to_vec())
}

impl Hub {
    /// Starts everything that watches Windows.
    pub fn new(demo: bool, scale: f32, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let keep = if demo { Keep::default() } else { Keep::load() };
        let mut hub = Self {
            demo,
            tide: cx.new(|_| Tide::default()),
            layered: false,
            desktop: Default::default(),
            order: vec![],
            apps: vec![],
            icons: HashMap::new(),
            asked: Default::default(),
            recent: vec![],
            files: (0, vec![]),
            sound: Default::default(),
            media: None,
            cover: None,
            stats: Default::default(),
            load: VecDeque::new(),
            settings: Default::default(),
            tray: vec![],
            awake: false,
            starts_with_windows: !demo && desk::starts_with_windows(),
            clips: vec![],
            shots: Shelf::new(if demo { sys::shots::Ask::deaf() } else { sys::shots::start(tx.clone(), keep.shots, scale) }),
            clock: stats::clock(),
            timer: None,
            notice: None,
            colour: None,
            open: None,
            screen: (1920.0, 1080.0),
            picked: Element::Bar,
            pointed: None,
            crowded: vec![],
            steps: Steps::default(),
            shaped: Instant::now(),
            resting: None,
            held: false,
            made: sizes(&keep.look, scale),
            revealed: false,
            // Nobody listens in the demo, so its buttons cannot change anything.
            audio: if demo { mpsc::channel().0 } else { audio::start(tx.clone()) },
            desk: if demo { mpsc::channel().0 } else { desk::start(tx.clone()) },
            player: if demo { mpsc::channel().0 } else { media::start(tx.clone()) },
            finder: if demo { mpsc::channel().0 } else { files::start(tx.clone()) },
            painter: icons::start(tx.clone(), sizes(&keep.look, scale)),
            scale,
            tx: tx.clone(),
            keep,
        };
        desk::HIGH.store(hub.keep.look.high() as u32, std::sync::atomic::Ordering::SeqCst);
        hub.apply_look(cx);
        if demo {
            crate::demo::fill(&mut hub, cx);
        } else {
            if hub.keep.pins.is_none() {
                hub.keep.pins = Some(apps::pinned().into_iter().map(Pin::from).collect());
                hub.save();
            }
            keys::WIN_KEY.store(hub.keep.win_key, std::sync::atomic::Ordering::Relaxed);
            keys::WIN_E.store(hub.keep.win_e, std::sync::atomic::Ordering::Relaxed);
            keys::WIN_T.store(hub.keep.win_t, std::sync::atomic::Ordering::Relaxed);
            sys::tab::ALT_TAB.store(hub.keep.alt_tab, std::sync::atomic::Ordering::SeqCst);
            sys::doors::set(hub.keep.win_e);
            if !desk::looking_only() {
                sys::find::tend();
            }
            apps::watch(tx.clone());
            apps::list(tx.clone());
            stats::start(tx.clone());
            sys::clip::start(tx.clone(), hub.shots.ask.clone());
            if !desk::TRIAL.load(std::sync::atomic::Ordering::SeqCst) || std::env::var_os("GROUNDSWELL_TRAY").is_some() {
                tray::start(tx);
            }
            _ = hub.desk.send(desk::Do::Look);
        }
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                // What piled up in the meantime needs one new picture only.
                let mut all = vec![first];
                while let Ok(e) = rx.try_recv() {
                    all.push(e);
                }
                if this.update(cx, |this, cx| all.into_iter().for_each(|e| this.hear(e, cx))).is_err() {
                    return;
                }
            }
        })
        .detach();
        // The sea never lies quite still, unless nobody is there to see it.
        cx.spawn(async move |this, cx| {
            let mut pause = 50;
            loop {
                cx.background_executor().timer(Duration::from_millis(pause)).await;
                let Ok(next) = this.update(cx, |this, cx| this.drift(cx)) else { return };
                pause = next;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                // Right after the clock moved on, so that no second is left out.
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                cx.background_executor().timer(Duration::from_millis(1010 - now.subsec_millis() as u64)).await;
                if this.update(cx, |this, cx| this.second(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        hub
    }

    /// Moves the waves while nothing can be heard. Returns how long to wait, in milliseconds.
    fn drift(&mut self, cx: &mut Context<Self>) -> u64 {
        let saving = self.stats.battery.is_some_and(|b| !b.1) && self.settings.mode == desk::Mode::Saving;
        let (full, calm) = (!self.desktop.full.is_empty(), saving || !self.demo && desk::idle() > 60);
        if !self.demo && sea::there() {
            // They have a layer and a thread of their own, which only has to know this much.
            sea::mood(self.keep.look.waves, calm, full);
            self.layered = true;
            return 700;
        }
        if std::mem::take(&mut self.layered) {
            // The layer broke, so the bar draws them from now on.
            self.tide.update(cx, |_, cx| cx.notify());
        }
        if self.keep.look.waves < 2 || calm || full {
            return 700;
        }
        self.tide.update(cx, |t, cx| {
            if t.drift() {
                cx.notify();
            }
        });
        Tide::DRIFT.as_millis() as u64
    }

    /// Puts what changed where everyone can see it. Cheap enough for every step of a hand.
    fn apply_look(&mut self, cx: &mut Context<Self>) {
        let l = self.keep.look;
        crate::ui::TEXT_SIZE.store((l.text() * 100.0).round() as u32, std::sync::atomic::Ordering::Relaxed);
        crate::ui::paint_all(l.colour);
        if !self.demo {
            sea::look(crate::ui::accent(), l.sea());
            self.drift(cx);
        }
        self.tide.update(cx, |t, cx| {
            t.shape(l.sea().0, l.sea().1);
            cx.notify();
        });
    }

    /// Changes the look for good, without a way back. For what is no matter of taste.
    pub fn set_look(&mut self, f: impl FnOnce(&mut Look), cx: &mut Context<Self>) {
        f(&mut self.keep.look);
        self.apply_look(cx);
        self.settle(cx);
        cx.notify();
    }

    /// Changes the look under someone's hand. It shows at once, and everything slow waits
    /// until the hand rests.
    pub fn shape(&mut self, f: impl FnOnce(&mut Look), cx: &mut Context<Self>) {
        let before = self.keep.look;
        f(&mut self.keep.look);
        if self.keep.look == before {
            return;
        }
        self.steps.change(before);
        self.apply_look(cx);
        self.shaped = Instant::now();
        if self.resting.is_none() {
            self.resting = Some(cx.spawn(async move |this, cx| {
                let mut left = Self::REST;
                loop {
                    cx.background_executor().timer(left).await;
                    let next = this.update(cx, |this, cx| {
                        let left = Self::REST.saturating_sub(this.shaped.elapsed());
                        if left.is_zero() {
                            this.settle(cx);
                            this.resting = None;
                            cx.notify();
                        }
                        left
                    });
                    match next {
                        Ok(l) if !l.is_zero() => left = l,
                        _ => return,
                    }
                }
            }));
        }
        cx.notify();
    }

    /// How long a hand has to rest until the slow things follow.
    const REST: Duration = Duration::from_millis(200);

    /// One size, by hand.
    pub fn turn(&mut self, k: Knob, v: f32, cx: &mut Context<Self>) {
        self.shape(|l| l.set(k, v), cx);
    }

    /// One size, a few steps up or down.
    pub fn nudge(&mut self, k: Knob, steps: f32, cx: &mut Context<Self>) {
        let (now, step) = (self.keep.look.get(k), k.about().step);
        // To the next whole step, wherever a slider left it.
        let next = if steps > 0.0 { (now / step + 0.01).floor() + steps } else { (now / step - 0.01).ceil() + steps };
        self.turn(k, next * step, cx);
    }

    /// Everything at once. Measured from where the hand began, so that nothing drifts.
    pub fn resize_all(&mut self, whole: f32, cx: &mut Context<Self>) {
        let base = self.steps.base().unwrap_or(self.keep.look);
        self.shape(|l| *l = base.resized(whole), cx);
    }

    /// A hand took a slider, or let it go.
    pub fn hold(&mut self, on: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.held, on) != on {
            // Whatever was done before is a step of its own.
            self.steps.rest(&self.keep.look);
            if !on {
                self.resting = None;
                self.settle(cx);
                cx.notify();
            }
        }
    }

    /// The last change is taken back, or done again.
    pub fn step_back(&mut self, back: bool, cx: &mut Context<Self>) {
        let now = self.keep.look;
        if let Some(l) = if back { self.steps.undo(&now) } else { self.steps.redo(&now) } {
            self.resting = None;
            self.set_look(|to| *to = l, cx);
        }
    }

    /// The slow part of a new look: room on the screen, sharp icons and the file.
    fn settle(&mut self, cx: &mut Context<Self>) {
        if !self.held {
            self.steps.rest(&self.keep.look);
        }
        desk::HIGH.store(self.keep.look.high() as u32, std::sync::atomic::Ordering::SeqCst);
        // A picture that was stretched while the bar grew is drawn once more.
        self.tide.update(cx, |t, cx| {
            t.step += 1;
            cx.notify();
        });
        self.save();
        self.sharpen(cx);
    }

    /// The main screen has another scaling now.
    pub fn rescale(&mut self, scale: f32, cx: &mut Context<Self>) {
        self.scale = scale;
        self.sharpen(cx);
        cx.notify();
    }

    /// Lets go of the icons of files that were found once. They are looked up again when needed.
    fn forget_files(&mut self, cx: &mut Context<Self>) {
        let stay: HashSet<String> = self.groups().into_iter().map(|g| g.id).chain(self.apps.iter().map(|a| a.id.clone())).chain(self.recent.iter().map(|r| r.path.clone())).collect();
        self.asked.borrow_mut().retain(|id| stay.contains(id));
        let old: Vec<String> = self.icons.keys().filter(|k| !stay.contains(*k)).cloned().collect();
        for (a, b) in old.iter().filter_map(|k| self.icons.remove(k)) {
            cx.drop_image(a, None);
            cx.drop_image(b, None);
        }
    }

    /// Makes the icons anew if they are drawn at another size than before.
    fn sharpen(&mut self, cx: &mut Context<Self>) {
        let made = sizes(&self.keep.look, self.scale);
        if std::mem::replace(&mut self.made, made) != made {
            // Sharp only at the size they were made for.
            self.painter = icons::start(self.tx.clone(), made);
            self.asked.borrow_mut().clear();
            let known: Vec<_> = self.groups().into_iter().map(|g| (g.id, g.open)).collect();
            for (id, open) in known {
                self.ask(&id, open.as_deref());
            }
            // The others are looked up again when they are needed.
            let bar = self.asked.borrow().clone();
            let old: Vec<String> = self.icons.keys().filter(|k| !bar.contains(*k)).cloned().collect();
            for (a, b) in old.iter().filter_map(|k| self.icons.remove(k)) {
                cx.drop_image(a, None);
                cx.drop_image(b, None);
            }
        }
    }

    /// The pointer is over an element, on the bar or in the list of the editor.
    pub fn point(&mut self, e: Element, on: bool, cx: &mut Context<Self>) {
        let next = if on { Some(e) } else { self.pointed.filter(|p| *p != e) };
        if std::mem::replace(&mut self.pointed, next) != next {
            cx.notify();
        }
    }

    pub fn pick(&mut self, e: Element, cx: &mut Context<Self>) {
        self.picked = e;
        cx.notify();
    }

    /// Whether the bar is being shaped, so that a click on it chooses instead of starting something.
    pub fn editing(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.panel == Panel::Look)
    }

    /// Width and height that a panel can take above the bar.
    fn room(&self) -> (f32, f32) {
        (self.screen.0 - 20., self.screen.1 - self.keep.look.high().max(48.) - 20.)
    }

    /// Width and height of the start menu, as far as the screen allows.
    pub fn menu(&self) -> (f32, f32) {
        let (l, room) = (&self.keep.look, self.room());
        (l.get(Knob::MenuWide).min(room.0), l.get(Knob::MenuHigh).min(room.1))
    }

    /// How much larger the contents of a panel are than normal, as far as the screen allows.
    pub fn zoom(&self, panel: &Panel) -> f32 {
        let (k, size) = match panel {
            Panel::Start => (Knob::Menu, (530., 0.1)),
            Panel::Day => (Knob::Day, crate::ui::day::SIZE),
            Panel::Song => (Knob::Day, crate::ui::song::SIZE),
            Panel::Quick => (Knob::Quick, crate::ui::quick::SIZE),
            _ => return 1.,
        };
        let k = self.keep.look.get(k) / 100.;
        if *panel == Panel::Start {
            return k.min(self.menu().0 / size.0);
        }
        let room = self.room();
        k.min((room.0 / size.0).min(room.1 / size.1).max(1.))
    }

    fn hear(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::Level(v) => {
                // A game is loud all the time, and has the screen to itself.
                if self.keep.look.waves == 0 || !self.desktop.full.is_empty() {
                    return;
                }
                // The waves are drawn without the rest.
                self.tide.update(cx, |t, cx| {
                    t.hear(v);
                    cx.notify();
                });
                return;
            }
            Event::Windows(d) => {
                self.order.retain(|id| d.windows.iter().any(|w| w.id == *id));
                for w in &d.windows {
                    if !self.order.contains(&w.id) {
                        self.order.push(w.id.clone());
                    }
                }
                let same = self.desktop.looks_like(&d);
                self.desktop = d;
                // Some programs count in their title. Only a preview or a menu shows that.
                if same && !matches!(self.open.as_ref().map(|o| &o.panel), Some(Panel::Peek(_) | Panel::Menu(_))) {
                    return;
                }
            }
            Event::Apps(mut a) => {
                a.extend(crate::app::all());
                a.sort_by_cached_key(|a| a.name.to_lowercase());
                self.apps = a;
            }
            // One that was asked for before the size changed comes too late.
            Event::Icon(_, made, _) if made != self.made => {}
            Event::Icon(id, _, i) => {
                if self.icons.len() > self.apps.len() + 400 {
                    self.forget_files(cx);
                }
                if let Some(old) = self.icons.insert(id, (paint(&i.small), paint(&i.big))) {
                    cx.drop_image(old.0, None);
                    cx.drop_image(old.1, None);
                }
            }
            Event::Sound(s) => self.sound = s,
            Event::Media(m) => {
                let new = m.as_ref().and_then(|m| m.cover.as_ref());
                let old = self.media.as_ref().and_then(|m| m.cover.as_ref());
                if new.map(|c| Arc::as_ptr(&c.bgra)) != old.map(|c| Arc::as_ptr(&c.bgra)) {
                    if let Some(old) = std::mem::replace(&mut self.cover, new.map(paint)) {
                        cx.drop_image(old, None);
                    }
                }
                self.media = m;
            }
            Event::Stats(s) => {
                self.load.push_back(s.cpu);
                if self.load.len() > 30 {
                    self.load.pop_front();
                }
                self.stats = s;
            }
            Event::Settings(s) => self.settings = s,
            Event::Tray(items) => {
                let mut old = std::mem::take(&mut self.tray);
                for i in items {
                    let Some(p) = &i.picture else { continue };
                    let same = |o: &(tray::Item, Arc<RenderImage>)| o.0.picture.as_ref().is_some_and(|q| Arc::ptr_eq(&q.bgra, &p.bgra));
                    let picture = match old.iter().position(same) {
                        Some(at) => old.swap_remove(at).1,
                        None => paint(p),
                    };
                    self.tray.push((i, picture));
                }
                old.into_iter().for_each(|o| cx.drop_image(o.1, None));
            }
            Event::Copied(text) => {
                self.clips.retain(|c| c.0 != text);
                self.clips.insert(0, (text, Instant::now()));
                self.clips.truncate(30);
            }
            Event::Shots(n) => {
                if let Some((icon, text)) = self.shots.hear(n, &self.keep.shots, cx) {
                    self.say(icon, text, cx);
                }
            }
            Event::Files(n, f) => self.files = (n, f),
            Event::Start => {
                let hub = cx.entity();
                cx.defer(move |cx| crate::ui::start_key(&hub, cx));
            }
            Event::Turn(n, turn, when) => {
                let hub = cx.entity();
                cx.defer(move |cx| crate::ui::switch::hear(&hub, n, turn, when, cx));
                return;
            }
            Event::Explore => self.launch("groundswell:--files --front", false),
            Event::Tasks => self.launch("groundswell:--tasks --front", false),
            Event::Colour(c) => {
                self.colour = c.filter(|c| !c.1).map(|c| c.0);
                if let Some((c, true)) = c {
                    let text = format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    self.say("copy", format!("{text} copied"), cx);
                }
            }
        }
        cx.notify();
    }

    fn second(&mut self, cx: &mut Context<Self>) {
        let before = self.clock;
        if !self.demo {
            self.clock = stats::clock();
        }
        // Seconds only matter to those who asked for them.
        let shown = if self.keep.look.seconds { 6 } else { 5 };
        let mut news = before[..shown] != self.clock[..shown];
        if let Some(t) = &self.timer {
            news = true;
            if t.left() <= 0.0 {
                let label = t.label.clone();
                self.timer = None;
                self.ring("clock", format!("{label} is over"), cx);
            }
        }
        if self.notice.as_ref().is_some_and(|n| n.2 < Instant::now()) {
            self.notice = None;
            news = true;
        }
        news |= self.shots.second(cx);
        news |= self.media.as_ref().is_some_and(|m| m.playing);
        if news && !self.demo {
            let (today, now) = (self.today(), self.clock[3] * 60 + self.clock[4]);
            let due = self.keep.plans.iter_mut().find(|p| !p.told && p.day == today && p.at.is_some_and(|a| a <= now && now < a + 5));
            if let Some(text) = due.map(|p| {
                p.told = true;
                p.text.clone()
            }) {
                self.save();
                self.ring("calendar", text, cx);
            }
        }
        if news {
            cx.notify();
        }
    }

    fn ring(&mut self, icon: &'static str, text: String, cx: &mut Context<Self>) {
        if !self.demo {
            desk::chime();
        }
        self.notice = Some((icon, text, Instant::now() + Duration::from_secs(20)));
        cx.notify();
    }

    /// Shows a short message on the bar.
    pub fn say(&mut self, icon: &'static str, text: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some((icon, text.into(), Instant::now() + Duration::from_secs(4)));
        cx.notify();
    }

    pub fn save(&self) {
        if !self.demo {
            self.keep.save();
        }
    }

    /// Days since 1970.
    pub fn today(&self) -> i64 {
        day::days(self.clock[0] as i32, self.clock[1], self.clock[2])
    }

    /// The picture of a program. Asks for it the first time, and shows it once it is there.
    pub fn icon(&self, id: &str, open: Option<&str>) -> Option<Pair> {
        // Our own are drawn.
        if crate::app::symbol(id).is_some() {
            return None;
        }
        if let Some(i) = self.icons.get(id) {
            return Some(i.clone());
        }
        self.ask(id, open);
        None
    }

    fn ask(&self, id: &str, open: Option<&str>) {
        if self.asked.borrow_mut().insert(id.to_string()) {
            let mut places = vec![format!("shell:AppsFolder\\{id}")];
            places.extend(open.map(str::to_string));
            _ = self.painter.send((id.to_string(), places));
        }
    }

    /// What stands on the bar: pinned programs first, then the others that are open.
    pub fn groups(&self) -> Vec<Group> {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        // Ours stand in for some of Windows, and then their windows belong to those pins.
        let name = |p: &Pin| crate::app::instead(&p.id).and_then(|i| i.strip_prefix("Groundswell.")).map_or(p.name.clone(), str::to_string);
        let mut out: Vec<Group> = self.keep.pins.iter().flatten().map(|p| Group { id: p.id.clone(), name: name(p), open: Some(p.open.clone()), pinned: true, windows: vec![], front: false }).collect();
        for id in &self.order {
            if !out.iter().any(|g| same(&g.id, id) || g.pinned && crate::app::instead(&g.id) == Some(id.as_str())) {
                let app = self.apps.iter().find(|a| same(&a.id, id));
                let exe = self.desktop.windows.iter().find(|w| w.id == *id).map(|w| w.exe.clone()).unwrap_or_default();
                let stem = exe.rsplit('\\').next().unwrap_or_default().trim_end_matches(".exe").to_string();
                out.push(Group { id: id.clone(), name: app.map_or(stem, |a| a.name.clone()), open: app.map(|a| a.open.clone()).or(Some(exe)), pinned: false, windows: vec![], front: false });
            }
        }
        for w in &self.desktop.windows {
            let at = out.iter().position(|g| same(&g.id, &w.id)).or_else(|| out.iter().position(|g| g.pinned && crate::app::instead(&g.id) == Some(w.id.as_str())));
            if let Some(g) = at.map(|i| &mut out[i]) {
                g.front |= w.hwnd == self.desktop.front;
                g.windows.push(w.clone());
            }
        }
        out
    }

    pub fn group(&self, id: &str) -> Option<Group> {
        // An icon of the tray has a name and nothing else.
        if let Some((t, _)) = self.tray.iter().find(|t| t.0.key == id) {
            return Some(Group { id: id.into(), name: t.tip.lines().next().unwrap_or_default().into(), open: None, pinned: false, windows: vec![], front: false });
        }
        self.groups().into_iter().find(|g| g.id.eq_ignore_ascii_case(id))
    }

    /// Opens a program, a file, a page or a place in the settings of Windows ("ms-settings:…").
    pub fn launch(&self, what: &str, elevated: bool) {
        if !self.demo {
            apps::open(what, elevated);
        }
    }

    pub fn show_window(&self, hwnd: isize) {
        if !self.demo {
            apps::show(hwnd);
        }
    }

    pub fn minimize_window(&self, hwnd: isize) {
        if !self.demo {
            apps::minimize(hwnd);
        }
    }

    pub fn close_window(&self, hwnd: isize) {
        if !self.demo {
            apps::close(hwnd);
        }
    }

    /// Presses the Windows key and a letter, for what only Windows can open.
    pub fn windows_shortcut(&self, letter: u8) {
        if !self.demo {
            keys::with_win(letter);
        }
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.keep.pins.iter().flatten().any(|p| p.id.eq_ignore_ascii_case(id))
    }

    pub fn pin(&mut self, pin: Pin, cx: &mut Context<Self>) {
        if !self.is_pinned(&pin.id) {
            self.keep.pins.get_or_insert_default().push(pin);
            self.save();
            cx.notify();
        }
    }

    pub fn unpin(&mut self, id: &str, cx: &mut Context<Self>) {
        self.keep.pins.iter_mut().for_each(|p| p.retain(|p| !p.id.eq_ignore_ascii_case(id)));
        self.save();
        cx.notify();
    }

    pub fn copy(&mut self, text: &str, cx: &mut Context<Self>) {
        if desk::looking_only() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
        self.say("copy", "Copied", cx);
    }

    pub fn start_timer(&mut self, label: &str, seconds: u32, cx: &mut Context<Self>) {
        let length = Duration::from_secs(seconds as u64);
        self.timer = Some(Timer { label: label.into(), ends: Instant::now() + length, length });
        cx.notify();
    }

    pub fn stop_timer(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        cx.notify();
    }

    pub fn stay_awake(&mut self, on: bool, cx: &mut Context<Self>) {
        self.awake = on;
        if !self.demo {
            desk::stay_awake(on);
        }
        cx.notify();
    }

    pub fn pick_colour(&self) {
        if !self.demo {
            keys::pick_colour(self.tx.clone());
        }
    }

    pub fn leave(&self, how: desk::Leave) {
        if !self.demo {
            desk::leave(how);
        }
    }

    pub fn start_with_windows(&mut self, on: bool, cx: &mut Context<Self>) {
        self.starts_with_windows = on;
        if !self.demo {
            desk::start_with_windows(on);
        }
        cx.notify();
    }

    pub fn use_win_key(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep.win_key = on;
        keys::WIN_KEY.store(on, std::sync::atomic::Ordering::Relaxed);
        self.save();
        cx.notify();
    }

    pub fn use_win_e(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep.win_e = on;
        keys::WIN_E.store(on, std::sync::atomic::Ordering::Relaxed);
        if !self.demo {
            sys::doors::set(on);
        }
        self.save();
        cx.notify();
    }

    pub fn use_win_t(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep.win_t = on;
        keys::WIN_T.store(on, std::sync::atomic::Ordering::Relaxed);
        self.save();
        cx.notify();
    }

    pub fn use_alt_tab(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep.alt_tab = on;
        sys::tab::ALT_TAB.store(on, std::sync::atomic::Ordering::SeqCst);
        self.save();
        cx.notify();
    }

    /// Adds an appointment and keeps the list in order.
    pub fn plan(&mut self, day: i64, at: Option<u32>, text: String, cx: &mut Context<Self>) {
        self.keep.plans.push(Plan { day, at, text, told: false });
        self.keep.plans.sort_by_key(|p| (p.day, p.at));
        self.save();
        cx.notify();
    }

    /// For threads that are started later.
    pub fn sender(&self) -> Tx {
        self.tx.clone()
    }

    /// For the demo.
    pub fn set_desktop(&mut self, d: apps::Desktop) {
        self.order = d.windows.iter().map(|w| w.id.clone()).collect();
        self.order.dedup();
        self.desktop = d;
    }
}
