//! The threads behind Tasks. One looks at the processes once a second, the others answer
//! single questions. While the window is minimised all of them sleep.

use crate::sys::icons::{Sizes, load};
use crate::sys::load::{Load, Meter};
use crate::sys::procs::{self, About, Finder, Key, Manner, Proc, Sampler};
use crate::sys::{boot, com_shell, thread};
use crate::ui::RenderImage;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

pub struct Tick {
    pub procs: Vec<Proc>,
    pub windows: HashMap<u32, Vec<isize>>,
    /// Only about those that are new.
    pub about: Vec<About>,
    pub load: Load,
    /// Time went by that nobody watched.
    pub afresh: bool,
}

pub enum News {
    Tick(Box<Tick>),
    Icon(String, Option<Arc<RenderImage>>),
    Processor(String),
    Starts(Vec<boot::Entry>, bool),
    Said(String, bool),
    Manner(Key, Option<Manner>),
}

#[derive(Default)]
struct Door {
    paused: bool,
    closed: bool,
    now: bool,
}

#[derive(Clone)]
pub struct Feed {
    door: Arc<(Mutex<Door>, Condvar)>,
    tell: async_channel::Sender<News>,
    icons: mpsc::Sender<String>,
}

const TICK: Duration = Duration::from_secs(1);

impl Feed {
    /// Without `real` nobody looks at the processes.
    pub fn start(real: bool) -> (Self, async_channel::Receiver<News>) {
        let (tell, news) = async_channel::unbounded();
        let (icons, asked) = mpsc::channel::<String>();
        let f = Self { door: Arc::default(), tell, icons };
        if real {
            let (door, tell) = (f.door.clone(), f.tell.clone());
            thread("processes", move || watch(&door, &tell));
        }
        let tell = f.tell.clone();
        thread("icons", move || {
            com_shell();
            for path in asked {
                // Drawn at 20, and sharp on screens of twice the size.
                let picture = load(&path, Sizes(40, 40)).map(|i| crate::dust::picture(i.small.w, i.small.h, i.small.bgra.to_vec()));
                if tell.send_blocking(News::Icon(path, picture)).is_err() {
                    return;
                }
            }
        });
        (f, news)
    }

    fn door(&self, f: impl FnOnce(&mut Door)) {
        f(&mut self.door.0.lock().unwrap_or_else(PoisonError::into_inner));
        self.door.1.notify_all();
    }

    pub fn pause(&self, on: bool) {
        self.door(|d| d.paused = on);
    }

    pub fn close(&self) {
        self.door(|d| d.closed = true);
    }

    /// Looks again at once, because something was changed.
    pub fn again(&self) {
        self.door(|d| d.now = true);
    }

    pub fn icon(&self, path: &str) {
        _ = self.icons.send(path.into());
    }

    /// Does something that may take a while, and says what became of it.
    pub fn ask(&self, name: &str, f: impl FnOnce() -> Option<News> + Send + 'static) {
        let me = self.clone();
        thread(name, move || {
            if let Some(n) = f() {
                _ = me.tell.send_blocking(n);
                me.again();
            }
        });
    }

    pub fn starts(&self) {
        self.ask("start-up", || Some(News::Starts(boot::list(), boot::admin())));
    }
}

fn watch(door: &(Mutex<Door>, Condvar), tell: &async_channel::Sender<News>) {
    let (mut sampler, mut finder) = (Sampler::new(), Finder::new());
    sampler.look(&HashMap::new());
    // This takes a moment, which is the first span to measure.
    let mut meter = Meter::new();
    _ = tell.send_blocking(News::Processor(crate::sys::load::processor()));
    let (mut known, mut services, mut afresh) = (HashSet::<Key>::new(), HashMap::new(), true);
    loop {
        let begun = Instant::now();
        let windows = procs::windows();
        let mut procs = sampler.look(&windows);
        let (load, gpu) = meter.look();
        procs.iter_mut().for_each(|p| p.gpu = gpu.get(&p.key.pid).copied().unwrap_or(0.));
        if procs.iter().any(|p| !known.contains(&p.key) && p.name.eq_ignore_ascii_case("svchost.exe")) {
            services = procs::services();
        }
        let about = procs.iter().filter(|p| !known.contains(&p.key)).map(|p| finder.about(p, &services)).collect();
        known.clear();
        known.extend(procs.iter().map(|p| p.key));
        if tell.send_blocking(News::Tick(Box::new(Tick { procs, windows, about, load, afresh }))).is_err() {
            return;
        }
        afresh = false;
        let mut d = door.0.lock().unwrap_or_else(PoisonError::into_inner);
        while !d.closed && !d.paused && !d.now && begun.elapsed() < TICK {
            d = door.1.wait_timeout(d, TICK.saturating_sub(begun.elapsed())).unwrap_or_else(PoisonError::into_inner).0;
        }
        // Someone who just did something wants to see it, but two looks need some time between them.
        if std::mem::take(&mut d.now) {
            drop(d);
            std::thread::sleep(Duration::from_millis(150));
            d = door.0.lock().unwrap_or_else(PoisonError::into_inner);
        }
        if d.paused {
            while d.paused && !d.closed {
                d = door.1.wait(d).unwrap_or_else(PoisonError::into_inner);
            }
            afresh = true;
        }
        let closed = d.closed;
        drop(d);
        if closed {
            return;
        }
        if afresh {
            sampler.forget();
            sampler.look(&HashMap::new());
            meter.look();
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// How many seconds the curves show.
pub const LONG: usize = 60;

/// The last minute of one number.
#[derive(Default, Clone)]
pub struct Line(VecDeque<f32>);

impl Line {
    pub fn add(&mut self, v: f32) {
        if self.0.len() > LONG {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    pub fn values(&self) -> Vec<f32> {
        self.0.iter().copied().collect()
    }

    pub fn most(&self) -> f32 {
        self.0.iter().copied().fold(0., f32::max)
    }
}

/// The last minute of everything.
#[derive(Default)]
pub struct Past {
    pub cpu: Line,
    pub cores: Vec<Line>,
    pub memory: Line,
    pub gpu: Line,
    pub down: Line,
    pub up: Line,
    /// By the name of the disk.
    pub disks: HashMap<String, Line>,
}

impl Past {
    pub fn add(&mut self, l: &Load) {
        self.cpu.add(l.cpu);
        self.cores.resize(l.cores.len(), Line::default());
        self.cores.iter_mut().zip(&l.cores).for_each(|(c, v)| c.add(*v));
        self.memory.add(l.memory as f32 / l.memory_all.max(1) as f32);
        self.gpu.add(l.gpu.map_or(0., |g| g.0));
        let (down, up) = l.net.as_ref().map_or((0., 0.), |n| (n.1, n.2));
        self.down.add(down);
        self.up.add(up);
        self.disks.retain(|n, _| l.disks.iter().any(|d| d.name == *n));
        for d in &l.disks {
            self.disks.entry(d.name.clone()).or_default().add(d.busy);
        }
    }
}
