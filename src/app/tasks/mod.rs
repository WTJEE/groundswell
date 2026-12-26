//! What runs on this computer, how busy that keeps it, and what starts by itself.

mod demo;
mod feed;
mod list;
mod load;
mod starts;

use super::parts::*;
use crate::sys::procs::{self, About, Key, Proc, Right};
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::*;
use feed::{Feed, News, Past};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

type Cx<'a> = Context<'a, Tasks>;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Programs,
    Load,
    Starts,
}

const PAGES: [(&str, &str); 3] = [("list", "Programs"), ("gauge", "Performance"), ("power", "Start-up")];

/// What the lists can be ordered by.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum By {
    Name,
    Cpu,
    Memory,
    Disk,
    Gpu,
}

/// What is meant: a whole program or a single process of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct What {
    key: Key,
    all: bool,
}

/// How far the end of a program is.
enum Leaving {
    /// It has no window that could be asked, so its owner is.
    Sure(What),
    /// Its windows were asked to close. Its name is kept for when it is gone.
    Asked(What, Instant, String),
}

/// A menu that is open, and what its program is like.
struct Menu {
    what: What,
    at: Point<Pixels>,
    manner: Option<procs::Manner>,
    /// The priorities instead of the rest.
    deeper: bool,
}

pub struct Tasks {
    page: Page,
    search: Entity<TextInput>,
    feed: Feed,
    demo: bool,
    /// Nothing is shown before the first answer.
    ready: bool,

    procs: Vec<Proc>,
    /// Where each one is in `procs`.
    at: HashMap<Key, usize>,
    /// Everything a program and its helpers use together, and how many they are.
    sums: HashMap<Key, list::Sum>,
    windows: HashMap<u32, Vec<isize>>,
    about: HashMap<Key, About>,
    icons: HashMap<String, Option<Arc<RenderImage>>>,

    rows: Vec<list::Row>,
    by: By,
    down: bool,
    open: HashSet<Key>,
    /// When and which one was opened last, for its movement.
    opened: Option<(Key, Instant)>,
    /// The pointer is over the list, so its order stays.
    over: bool,
    /// How many wait to be shown until the pointer leaves.
    waiting: usize,
    chosen: Option<What>,
    leaving: Option<Leaving>,
    menu: Option<Menu>,
    /// What became of the last thing that was done, and whether it went wrong.
    said: Option<(String, bool)>,
    scroll: UniformListScrollHandle,
    held: Rc<Cell<Option<Pixels>>>,

    load: crate::sys::load::Load,
    past: Past,
    processor: String,
    load_scroll: ScrollHandle,

    starts: Option<Vec<crate::sys::boot::Entry>>,
    admin: bool,
    starts_scroll: ScrollHandle,
}

impl Tasks {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let demo = super::demo();
        let search = cx.new(|cx| TextInput::new("Search", false, cx));
        window.focus(&search.read(cx).focus.clone(), cx);
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Changed => {
                if this.page == Page::Load {
                    this.page = Page::Programs;
                }
                this.arrange(cx);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            InputEvent::Enter => this.fold(None, cx),
            InputEvent::Escape => this.back(cx),
        })
        .detach();
        let (feed, news) = Feed::start(!demo);
        cx.spawn(async move |this, cx| {
            while let Ok(n) = news.recv().await {
                if this.update(cx, |this, cx| this.hear(n, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        // Nothing is asked while nobody can see the answer.
        window
            .observe_window_visibility({
                let feed = feed.clone();
                move |v, _, _| feed.pause(!v.is_visible())
            })
            .detach();
        cx.on_release(|this, _| this.feed.close()).detach();
        let mut this = Self {
            page: Page::Programs,
            search,
            feed,
            demo,
            ready: false,
            procs: vec![],
            at: HashMap::new(),
            sums: HashMap::new(),
            windows: HashMap::new(),
            about: HashMap::new(),
            icons: HashMap::new(),
            rows: vec![],
            by: By::Cpu,
            down: true,
            open: HashSet::new(),
            opened: None,
            over: false,
            waiting: 0,
            chosen: None,
            leaving: None,
            menu: None,
            said: None,
            scroll: UniformListScrollHandle::new(),
            held: Rc::default(),
            load: Default::default(),
            past: Past::default(),
            processor: String::new(),
            load_scroll: ScrollHandle::new(),
            starts: None,
            admin: false,
            starts_scroll: ScrollHandle::new(),
        };
        if demo {
            demo::fill(&mut this);
            this.arrange(cx);
        }
        this
    }

    fn hear(&mut self, news: News, cx: &mut Cx) {
        match news {
            News::Tick(t) => {
                if t.afresh {
                    self.past = Past::default();
                }
                self.past.add(&t.load);
                self.load = t.load;
                self.procs = t.procs;
                self.windows = t.windows;
                self.ready = true;
                self.about.extend(t.about.into_iter().map(|a| (a.key, a)));
                self.count();
                let at = &self.at;
                self.about.retain(|k, _| at.contains_key(k));
                self.follow();
                if self.over { self.hold() } else { self.arrange(cx) }
                self.forget_icons(cx);
            }
            News::Icon(path, picture) => _ = self.icons.insert(path, picture),
            News::Processor(name) => self.processor = name,
            News::Starts(all, admin) => (self.starts, self.admin) = (Some(all), admin),
            News::Said(text, bad) => self.said = Some((text, bad)),
            News::Manner(key, manner) => {
                if let Some(m) = self.menu.as_mut().filter(|m| m.what.key == key) {
                    m.manner = manner;
                }
            }
        }
        cx.notify();
    }

    /// Pictures of files that nothing uses any more, once there are many.
    fn forget_icons(&mut self, cx: &mut Cx) {
        if self.icons.len() < 300 {
            return;
        }
        let used: HashSet<&str> = self.about.values().map(|a| a.path.as_str()).chain(self.starts.iter().flatten().map(|s| s.path.as_str())).collect();
        self.icons.retain(|path, picture| {
            let keep = used.contains(path.as_str());
            if !keep && let Some(p) = picture.take() {
                cx.drop_image(p, None);
            }
            keep
        });
    }

    /// The picture of a file. Asks for it the first time.
    fn picture(&mut self, path: &str) -> Option<Arc<RenderImage>> {
        if let Some(p) = self.icons.get(path) {
            return p.clone();
        }
        self.icons.insert(path.to_string(), None);
        self.feed.icon(path);
        None
    }

    /// Something open is closed first, then the search, then what is chosen.
    fn back(&mut self, cx: &mut Cx) {
        if self.menu.take().is_some() || self.leaving.take().is_some() {
        } else if !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |s, cx| s.set_text("", cx));
            self.arrange(cx);
        } else {
            self.chosen = None;
        }
        cx.notify();
    }

    fn show(&mut self, page: usize, window: &mut Window, cx: &mut Cx) {
        self.page = [Page::Programs, Page::Load, Page::Starts][page];
        self.menu = None;
        self.over = false;
        if self.page == Page::Starts && !self.demo {
            self.feed.starts();
        }
        window.focus(&self.search.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let (k, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        if m.control && let Some(i) = ["1", "2", "3"].iter().position(|n| *n == k) {
            self.show(i, window, cx);
            return cx.stop_propagation();
        }
        if self.page != Page::Programs {
            return;
        }
        let typed = !self.search.read(cx).text().is_empty();
        match k {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "pageup" => self.step(-12, cx),
            "pagedown" => self.step(12, cx),
            "left" if !typed => self.fold(Some(false), cx),
            "right" if !typed => self.fold(Some(true), cx),
            "delete" if !typed => {
                if let Some(what) = self.chosen {
                    self.leave(what, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn head(&self, cx: &mut Cx) -> Div {
        let now = self.page as usize;
        let field = card().w(px(250.)).h(px(38.)).px(px(12.)).flex().items_center().gap(px(9.)).child(icon("search", 16., ink(SOFT))).child(self.search.clone());
        div().flex_none().px(px(PAD)).pb(px(12.)).pt(px(4.)).flex().items_center().justify_between().gap(px(12.)).child(tabs("page", &PAGES, now, cx, Self::show)).when(self.page != Page::Load, |d| d.child(field))
    }

    fn right(&self, key: Key) -> Right {
        self.about.get(&key).map_or(Right::Yes, |a| a.right)
    }
}

impl Render for Tasks {
    fn render(&mut self, _: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let body = match self.page {
            Page::Programs => self.programs(cx).into_any_element(),
            Page::Load => self.performance(cx).into_any_element(),
            Page::Starts => self.starting(cx).into_any_element(),
        };
        let menu = self.popup(cx);
        div().size_full().relative().flex().flex_col().capture_key_down(cx.listener(Self::key)).child(self.head(cx)).child(body).children(menu)
    }
}
