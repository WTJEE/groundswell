//! Files: folders in tabs, quick to open however much is in them.
//!
//! The interface never touches a disk. Each tab has a reader (`sys::folder`) that sends the
//! folder and its order; pictures, searches and changes of files come in the same way, as a
//! `Word` through one channel.

mod about;
mod acts;
mod demo;
mod gallery;
pub mod kinds;
mod list;
mod look;
mod menu;
mod picked;
mod side;
mod store;
mod top;

use crate::sys::act::{Done, Job};
use crate::sys::folder::{self, By, DIR, Folder, How, News, Reader, Rows, Trouble, fold};
use crate::sys::pictures::{Picture, Whose};
use crate::sys::places::{self, Drive, Place};
use crate::sys::{ask, find, inside, mail, paste, thread, weigh};
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::*;
use acts::{Act, of_key};
use gallery::Gallery;
use picked::Picked;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use store::{Keeper, Store};

/// How large the window was.
pub fn size() -> Size<Pixels> {
    let (w, h) = if super::demo() { Store::default().window } else { Store::load().window };
    gpui::size(px(w), px(h))
}

/// What the threads tell the window.
pub enum Word {
    /// The number of the tab, and of the folder in it.
    News(u64, u64, News),
    /// Finds of a search so far, and whether that is all.
    Found(u64, u64, Arc<Folder>, Rows, folder::Sort, bool),
    Rows(u64, Arc<Folder>, How, Rows),
    Places(Vec<Place>),
    Drives(Vec<Drive>),
    Picture(Whose, Picture),
    Done((u64, u64), Job, Done, Option<usize>),
    /// Somebody opened this folder somewhere else.
    Open(PathBuf),
    /// Drives whose names are still being collected.
    Missing(u64, u64, Vec<String>),
    /// A search went on without finding more.
    Going,
    /// Finds of a search after files were changed.
    Mended(u64, u64, Arc<Folder>, Rows),
    /// The pinned folders that were written, and those that all windows have together.
    Pinned(Vec<PathBuf>, Vec<PathBuf>),
    Trouble(String),
    /// What was cut and the number of the clipboard then, what to say, and whether it is bad.
    Copied(Option<(HashSet<PathBuf>, u32)>, String, bool),
    Paste(u64, paste::Files, u32, PathBuf),
    Look(u64, look::Part),
    About(u64, about::Facts),
    /// Folders weigh something else now, and whether that is all of it.
    Weighed(bool),
    /// What other programs offer in the menu with this number.
    Extras(u64, Vec<ask::Extra>),
}

/// Where someone was in a folder.
struct Step {
    path: PathBuf,
    top: Pixels,
    cursor: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Reading,
    /// There is more to come.
    Part,
    Ready,
    Trouble(Trouble),
}

/// So many finds everywhere are shown while somebody types.
pub const FIRST: usize = 2_000;

struct Find {
    input: Entity<TextInput>,
    /// On all drives, and not only below this folder.
    everywhere: bool,
    /// In what is written in files, and not in their names.
    inside: bool,
    /// What a search inside of files has seen so far.
    seen: Arc<inside::Seen>,
    /// The word itself, to show where it is in a line.
    needle: Option<Arc<inside::Needle>>,
    /// Waits for the next letter before it reads files.
    soon: Task<()>,
    /// The best finds stand first, until somebody wants another order.
    best: bool,
    /// Drives that nobody has read yet.
    missing: Vec<String>,
    /// Set while the folders below are or were searched.
    deep: Option<Arc<AtomicBool>>,
    going: bool,
    /// What the finds have in common.
    typed: String,
    /// What was moved while the search was going on.
    late: Vec<(PathBuf, PathBuf)>,
    _heard: Subscription,
}

impl Drop for Find {
    fn drop(&mut self) {
        if let Some(stop) = &self.deep {
            stop.store(true, Relaxed);
        }
    }
}

/// What to select once it is there. It is forgotten as soon as somebody selects something.
struct Wish {
    paths: Vec<PathBuf>,
    /// To be named then.
    name: bool,
    /// The folder may not know of new files yet, but it hears of them before this.
    until: Option<Instant>,
}

/// What can be taken back.
struct Undo {
    id: u64,
    /// None if nothing of it can.
    job: Option<Job>,
    /// How many files were replaced. What was in them is gone.
    replaced: usize,
}

pub struct Tab {
    id: u64,
    path: PathBuf,
    /// Counts what was shown, so that late words about something else are dropped.
    turn: u64,
    reader: Option<Reader>,
    folder: Arc<Folder>,
    rows: Rows,
    /// The order `rows` is in, if any.
    sorted: Option<folder::Sort>,
    typed: String,
    state: State,
    /// Nothing of the new folder has arrived yet; what is shown is still the old one.
    fresh: bool,
    picked: Picked,
    cursor: Option<u32>,
    anchor: Option<u32>,
    scroll: UniformListScrollHandle,
    back: Vec<Step>,
    forward: Vec<Step>,
    /// Where to be once the folder is there.
    top: Option<Pixels>,
    wait: Option<Wish>,
    /// Counts the selections, so that work that began before the last one leaves it alone.
    picks: u64,
    find: Option<Find>,
}

impl Tab {
    fn deep(&self) -> bool {
        self.find.as_ref().is_some_and(|f| f.deep.is_some())
    }

    /// Whether the rows are lines out of files.
    fn inside(&self) -> bool {
        !self.folder.lines.is_empty() || self.find.as_ref().is_some_and(|f| f.inside && f.deep.is_some())
    }

    fn label(&self) -> SharedString {
        plain(&self.path).into()
    }

    fn row_of(&self, item: u32) -> Option<usize> {
        self.rows.shown.iter().position(|i| *i == item)
    }

    fn step(&self) -> Step {
        Step { path: self.path.clone(), top: self.scroll.0.borrow().base_handle.offset().y, cursor: self.cursor.filter(|i| (*i as usize) < self.folder.items.len()).map(|i| self.folder.path(i as usize)) }
    }

    /// Somebody selects something, so nothing else is to be selected any more.
    fn chosen(&mut self) {
        self.wait = None;
        self.picks += 1;
    }

    fn pick_none(&mut self) {
        self.chosen();
        self.picked.clear();
    }

    /// Selects one row and nothing else.
    fn pick_one(&mut self, item: u32) {
        self.pick_none();
        self.picked.set(&self.folder, item, true);
        (self.cursor, self.anchor) = (Some(item), Some(item));
    }

    /// Selects from where the selection began to this row.
    fn pick_to(&mut self, row: usize, add: bool) {
        let from = self.anchor.and_then(|a| self.row_of(a)).unwrap_or(row);
        self.chosen();
        if !add {
            self.picked.clear();
        }
        let shown = self.rows.shown.clone();
        shown[from.min(row)..=from.max(row)].iter().for_each(|i| self.picked.set(&self.folder, *i, true));
        self.cursor = shown.get(row).copied();
        self.anchor = shown.get(from).copied();
    }

    /// Shows these rows. What nobody can see any more is not selected either, so that nothing
    /// happens to it.
    fn show(&mut self, rows: Rows) {
        self.rows = rows;
        if self.rows.shown.len() == self.folder.items.len() {
            return;
        }
        self.picked = self.picked.among(&self.folder, &self.rows.shown);
        self.cursor = self.cursor.filter(|c| self.row_of(*c).is_some());
        self.anchor = self.anchor.filter(|a| self.row_of(*a).is_some());
    }

    /// The item with this path.
    fn at(&self, path: &Path) -> Option<u32> {
        let is = |i: &u32| self.folder.path(*i as usize) == path;
        self.cursor.filter(|c| (*c as usize) < self.folder.items.len() && is(c)).or_else(|| (0..self.folder.items.len() as u32).find(is))
    }
}

struct Rename {
    tab: u64,
    path: PathBuf,
    item: u32,
    input: Entity<TextInput>,
    trouble: Option<&'static str>,
    _heard: [Subscription; 2],
}

/// Waits for a yes before files are deleted for good.
struct Ask {
    paths: Vec<PathBuf>,
}

struct Note {
    text: SharedString,
    bad: bool,
    /// What the word beside it takes back.
    undo: Option<u64>,
}

/// What the pressed mouse button moves.
enum Hold {
    /// A frame around items: where it began and is, in the list as if it were not scrolled,
    /// and what was selected before.
    Band { from: Point<Pixels>, to: Point<Pixels>, before: Picked },
    /// The scroll bar, and how far from its top it was gripped.
    Bar(Pixels),
    /// A column or, as number 3, the places beside the list: where, and how wide it was.
    Edge(usize, Pixels, f32),
}

pub struct Files {
    store: Store,
    keeper: Arc<Keeper>,
    focus: FocusHandle,
    window: isize,
    tx: async_channel::Sender<Word>,
    tabs: Vec<Tab>,
    now: usize,
    next: u64,
    places: Vec<Place>,
    drives: Vec<Drive>,
    gallery: Gallery,
    /// The path as text.
    typing: Option<(Entity<TextInput>, [Subscription; 2])>,
    rename: Option<Rename>,
    menu: Option<menu::Open>,
    ask: Option<Ask>,
    /// Pictures that other programs put into the menu.
    signs: Vec<Arc<RenderImage>>,
    look: Option<look::Look>,
    about: Option<about::About>,
    weigher: weigh::Weigher,
    note: Option<Note>,
    note_goes: Task<()>,
    saving: Task<()>,
    undo: Vec<Undo>,
    undos: u64,
    cut: Option<(HashSet<PathBuf>, u32)>,
    /// Letters typed to jump to a name.
    jump: (String, Instant),
    hold: Option<Hold>,
    /// The mouse went down on a name, which is not the beginning of a frame.
    on_name: bool,
    /// Pressed with Ctrl although it was selected already. Only a click takes it out, because
    /// it may be dragged away with the others.
    off: Option<u32>,
    dragged: Arc<Vec<PathBuf>>,
    /// How many items stand side by side.
    columns: usize,
    cell_width: f32,
    first: bool,
}

/// How a folder is called: its name, or the drive.
pub fn plain(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().trim_end_matches('\\').to_string(), |n| n.to_string_lossy().into())
}

/// What someone typed as a place, seen from the folder they are in.
fn place(typed: &str, here: &Path) -> Option<PathBuf> {
    let typed = typed.trim().trim_matches('"').replace('/', "\\");
    if typed.is_empty() {
        return None;
    }
    // Every second part stands between percent signs.
    let parts: Vec<&str> = typed.split('%').collect();
    let mut text = String::new();
    for (i, part) in parts.iter().enumerate() {
        match std::env::var(part) {
            Ok(v) if i % 2 == 1 && i + 1 < parts.len() => text.push_str(&v),
            _ if i % 2 == 1 => text.push_str(&format!("%{part}{}", if i + 1 < parts.len() { "%" } else { "" })),
            _ => text.push_str(part),
        }
    }
    if text == "~" || text.starts_with("~\\") {
        text = std::env::var("USERPROFILE").ok()? + &text[1..];
    }
    // "C:" alone means the place where some program was last on that drive.
    if text.len() == 2 && text.ends_with(':') {
        text.push('\\');
    }
    let mut out = PathBuf::new();
    for c in here.join(text).components() {
        match c {
            Component::ParentDir => _ = out.pop(),
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// Lets a window that is open already show what these arguments ask for.
pub fn hand_over(args: &[String]) -> bool {
    let here = std::env::current_dir().unwrap_or_default();
    let home = || std::env::var_os("USERPROFILE").map(PathBuf::from);
    args.iter().find(|a| !a.starts_with("--")).and_then(|a| place(a, &here)).or_else(home).is_some_and(|p| mail::give(&p))
}

/// With GROUNDSWELL_TIMES set, says how long after the start of the program something was.
fn time(what: impl FnOnce() -> String) {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    if std::env::var_os("GROUNDSWELL_TIMES").is_none() {
        return;
    }
    let (mut from, mut a, mut b, mut c) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    let number = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    unsafe { _ = GetProcessTimes(GetCurrentProcess(), &mut from, &mut a, &mut b, &mut c) };
    let now = unsafe { GetSystemTimePreciseAsFileTime() };
    eprintln!("{:8.1} ms  {}", (number(now) - number(from)) as f64 / 10_000., what());
}

impl Files {
    /// `find` is what to look for at once: on all drives, or with true inside of files.
    pub fn new(folder: Option<String>, find: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let demo = super::demo();
        let mut store = if demo { Store { pinned: demo::pinned(), ..Default::default() } } else { Store::load() };
        if demo && std::env::args().any(|a| a == "--grid") {
            store.grid = true;
        }
        TEXT_SIZE.store(store.text, Relaxed);
        let (tx, rx) = async_channel::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(word) = rx.recv().await {
                // Everything that is there already goes into one picture of the window.
                let heard = this.update_in(cx, |this, window, cx| {
                    let mut next = Some(word);
                    while let Some(w) = next {
                        this.hear(w, window, cx);
                        next = rx.try_recv().ok();
                    }
                    cx.notify();
                });
                if heard.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            let s = window.viewport_size();
            if !window.is_maximized() && !window.is_fullscreen() {
                this.store.window = (f32::from(s.width), f32::from(s.height));
                this.keep(cx);
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let gallery = Gallery::new(window.scale_factor(), cx.svg_renderer(), tx.clone());
        let weighed = tx.clone();
        let weigher = weigh::Weigher::start(move |end| _ = weighed.send_blocking(Word::Weighed(end)));
        let mut me = Self {
            keeper: Arc::new(Keeper::new(&store)),
            store,
            focus,
            window: sheet::hwnd(window).map_or(0, |h| h.0 as isize),
            tx,
            tabs: vec![],
            now: 0,
            next: 0,
            places: vec![],
            drives: vec![],
            gallery,
            typing: None,
            rename: None,
            menu: None,
            ask: None,
            signs: vec![],
            look: None,
            about: None,
            weigher,
            note: None,
            note_goes: Task::ready(()),
            saving: Task::ready(()),
            undo: vec![],
            undos: 0,
            cut: None,
            jump: (String::new(), Instant::now()),
            hold: None,
            on_name: false,
            off: None,
            dragged: Arc::default(),
            columns: 1,
            cell_width: 100.,
            first: true,
        };
        let home = || std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from("C:\\"), PathBuf::from);
        cx.on_release(|this, _| if !super::demo() { _ = this.keeper.save(&this.store) }).detach();
        let start = if demo {
            (me.places, me.drives) = (demo::usual(), demo::drives());
            folder.and_then(|f| place(&f, &me.places[0].path)).unwrap_or_else(|| me.places[0].path.clone())
        } else {
            let tx = me.tx.clone();
            thread("places", move || {
                _ = tx.send_blocking(Word::Places(places::usual()));
            });
            let tx = me.tx.clone();
            places::watch(move |d| _ = tx.send_blocking(Word::Drives(d)));
            let here = std::env::current_dir().unwrap_or_default();
            folder.and_then(|f| place(&f, &here)).unwrap_or_else(home)
        };
        if !demo {
            let tx = me.tx.clone();
            mail::listen(me.window, move |path| _ = tx.send_blocking(Word::Open(path)));
        }
        me.new_tab(start, true, window, cx);
        if let Some((typed, inside)) = find {
            me.find(!inside, inside, window, cx);
            if let Some(f) = &me.tab().find {
                f.input.clone().update(cx, |i, cx| i.set_text(&typed, cx));
            }
            me.search(cx);
        }
        me
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.now]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.now]
    }

    /// Whether pictures stand side by side. Lines out of files are always a list.
    fn grid(&self) -> bool {
        self.store.grid && !self.tab().inside()
    }

    /// How the contents of a tab are arranged now.
    fn how(&self, t: &Tab) -> How {
        // Finds were chosen while they were searched.
        if t.deep() { How { sort: self.sort_of(t), hidden: true, typed: String::new() } } else { How { sort: self.store.sort, hidden: self.store.hidden, typed: t.typed.clone() } }
    }

    fn sort_of(&self, t: &Tab) -> folder::Sort {
        if t.find.as_ref().is_some_and(|f| f.best && f.deep.is_some()) { folder::Sort { by: By::Best, down: false } } else { self.store.sort }
    }

    /// Remembers the settings, a moment later, because most changes come in rows.
    fn keep(&mut self, cx: &mut Context<Self>) {
        if super::demo() {
            return;
        }
        let (store, keeper, tx) = (self.store.clone(), self.keeper.clone(), self.tx.clone());
        let moment = cx.background_executor().timer(Duration::from_millis(400));
        // Dropped and begun again with each change.
        self.saving = cx.background_spawn(async move {
            moment.await;
            let all = keeper.save(&store);
            if all != store.pinned {
                _ = tx.send(Word::Pinned(store.pinned, all)).await;
            }
        });
    }

    fn say(&mut self, text: String, bad: bool, cx: &mut Context<Self>) {
        self.note = Some(Note { text: text.into(), bad, undo: None });
        self.note_goes(cx);
        cx.notify();
    }

    fn note_goes(&mut self, cx: &mut Context<Self>) {
        self.note_goes = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(7)).await;
            _ = this.update(cx, |this, cx| {
                this.note = None;
                cx.notify();
            });
        });
    }

    fn new_tab(&mut self, path: PathBuf, front: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.next += 1;
        let tab = Tab {
            id: self.next,
            path,
            turn: 0,
            reader: None,
            folder: Arc::default(),
            rows: Rows::default(),
            sorted: None,
            typed: String::new(),
            state: State::Reading,
            fresh: true,
            picked: Picked::default(),
            cursor: None,
            anchor: None,
            scroll: UniformListScrollHandle::new(),
            back: vec![],
            forward: vec![],
            top: None,
            wait: None,
            picks: 0,
            find: None,
        };
        let at = (self.now + 1).min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.load(at, None, cx);
        if front || self.tabs.len() == 1 {
            self.show_tab(at, window, cx);
        }
        cx.notify();
    }

    fn show_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.now = at.min(self.tabs.len() - 1);
        self.quiet(window, cx);
        window.set_window_title(&format!("{} - Files", self.tab().label()));
        self.weigh(false);
        cx.notify();
    }

    fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 {
            return window.remove_window();
        }
        self.tabs.remove(at);
        let now = if at < self.now { self.now - 1 } else { self.now };
        self.show_tab(now, window, cx);
    }

    /// Puts away everything that belongs to one moment only, and gives the keyboard to the list.
    fn quiet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = None;
        self.rename = None;
        self.menu = None;
        self.hold = None;
        self.about = None;
        self.shut_look(cx);
        window.focus(&self.focus, cx);
    }

    /// Goes to another folder in this tab, and selects something there.
    fn go(&mut self, path: PathBuf, pick: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now;
        let t = self.tab_mut();
        if t.path != path {
            let step = t.step();
            t.back.push(step);
            t.forward.clear();
        }
        t.path = path;
        t.top = None;
        self.load(now, pick, cx);
        self.show_tab(now, window, cx);
    }

    fn travel(&mut self, ahead: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now;
        let t = self.tab_mut();
        let Some(to) = (if ahead { t.forward.pop() } else { t.back.pop() }) else { return };
        let step = t.step();
        if ahead { t.back.push(step) } else { t.forward.push(step) }
        t.path = to.path;
        t.top = Some(to.top);
        self.load(now, to.cursor, cx);
        self.show_tab(now, window, cx);
    }

    /// Reads the folder of a tab from the beginning.
    fn load(&mut self, at: usize, pick: Option<PathBuf>, cx: &mut Context<Self>) {
        let sort = self.store.sort;
        let hidden = self.store.hidden;
        let tx = self.tx.clone();
        let t = &mut self.tabs[at];
        t.turn += 1;
        t.reader = None;
        t.find = None;
        t.typed.clear();
        t.state = State::Reading;
        t.fresh = true;
        t.wait = pick.map(|p| Wish { paths: vec![p], name: false, until: None });
        let (id, turn, path, how) = (t.id, t.turn, t.path.clone(), How { sort, hidden, typed: String::new() });
        if super::demo() {
            let news = match demo::read(&path) {
                Ok(f) => {
                    let rows = folder::arrange(&f, &how);
                    News::Read(Arc::new(f), rows, how, true)
                }
                Err(t) => News::Trouble(t),
            };
            _ = tx.try_send(Word::News(id, turn, news));
            return;
        }
        t.reader = Reader::start(path, how, move |news| tx.send_blocking(Word::News(id, turn, news)).is_ok());
        // What was there before may stay for a moment, so that nothing flickers, but no longer.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            _ = this.update(cx, |this, cx| {
                if let Some(t) = this.tabs.iter_mut().find(|t| t.id == id && t.turn == turn && t.fresh) {
                    (t.folder, t.rows) = (Arc::new(Folder::new(t.path.clone())), Rows::default());
                    t.picked.clear();
                    (t.cursor, t.anchor) = (None, None);
                    this.end_band(id);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hear(&mut self, word: Word, window: &mut Window, cx: &mut Context<Self>) {
        match word {
            Word::News(id, turn, news) => {
                let Some(at) = self.tabs.iter().position(|t| t.id == id && t.turn == turn) else { return };
                match news {
                    News::Read(folder, rows, how, end) => {
                        time(|| format!("{} items read and sorted{}", folder.items.len(), if end { ", all" } else { "" }));
                        self.shows(at, folder, rows, cx);
                        self.tabs[at].sorted = Some(how.sort);
                        self.tabs[at].state = if end { State::Ready } else { State::Part };
                        if how != self.how(&self.tabs[at]) {
                            self.rearrange(at, cx);
                        }
                        self.settle(at, window, cx);
                        if at == self.now && end {
                            self.weigh(false);
                        }
                    }
                    // Somebody typed or dropped the path of a file.
                    News::Trouble(Trouble::File) if self.tabs[at].path.parent().is_some() => {
                        let t = &mut self.tabs[at];
                        let file = t.path.clone();
                        t.path.pop();
                        self.load(at, Some(file), cx);
                    }
                    News::Trouble(why) => {
                        let t = &mut self.tabs[at];
                        (t.folder, t.rows) = (Arc::new(Folder::new(t.path.clone())), Rows::default());
                        t.picked.clear();
                        (t.cursor, t.anchor, t.fresh) = (None, None, false);
                        t.state = State::Trouble(why);
                        t.wait = None;
                        self.end_band(id);
                    }
                }
            }
            Word::Found(id, turn, folder, rows, sort, end) => {
                let Some(at) = self.tabs.iter().position(|t| t.id == id && t.turn == turn) else { return };
                self.shows(at, folder, rows, cx);
                let t = &mut self.tabs[at];
                t.state = if end { State::Ready } else { State::Part };
                t.sorted = None;
                if let Some(f) = &mut t.find {
                    f.going = !end;
                    // Folder by folder nobody knows yet which is the best.
                    f.best &= sort.by == By::Best;
                    if end {
                        let late = std::mem::take(&mut f.late);
                        self.mend(at, late);
                    }
                }
                // Another order was chosen in the meantime.
                if end && self.sort_of(&self.tabs[at]) != sort {
                    self.rearrange(at, cx);
                }
            }
            Word::Open(path) => match self.tabs.iter().position(|t| fold(&t.path) == fold(&path) && !t.deep()) {
                Some(at) => self.show_tab(at, window, cx),
                None => self.new_tab(path, true, window, cx),
            },
            Word::Missing(id, turn, drives) => {
                if let Some(f) = self.tabs.iter_mut().find(|t| t.id == id && t.turn == turn).and_then(|t| t.find.as_mut()) {
                    f.missing = drives;
                }
            }
            // The window is drawn anew after each word.
            Word::Going => {}
            Word::Mended(id, turn, folder, rows) => {
                let Some(at) = self.tabs.iter().position(|t| t.id == id && t.turn == turn) else { return };
                self.shows(at, folder, rows, cx);
            }
            Word::Rows(id, folder, how, rows) => {
                let Some(at) = self.tabs.iter().position(|t| t.id == id && Arc::ptr_eq(&t.folder, &folder)) else { return };
                if how == self.how(&self.tabs[at]) {
                    self.tabs[at].show(rows);
                    self.tabs[at].sorted = Some(how.sort);
                    self.settle(at, window, cx);
                }
            }
            Word::Places(p) => self.places = p,
            Word::Drives(d) => self.drives = d,
            Word::Picture(whose, p) => {
                self.gallery.put(whose, p);
                self.gallery.tidy(cx);
            }
            Word::Done(id, job, done, undoing) => self.done(id, job, done, undoing, window, cx),
            Word::Copied(cut, text, bad) => {
                if !bad {
                    self.cut = cut;
                }
                self.say(text, bad, cx);
            }
            Word::Paste(id, files, number, to) => {
                if self.tabs.iter().any(|t| t.id == id) {
                    let whole = Modifiers { control: !files.cut, shift: files.cut, ..Default::default() };
                    let begun = match acts::dropped(&files.paths, &to, whole, false) {
                        Some(job) => self.work(job, cx),
                        None => {
                            self.say("It is there already".into(), false, cx);
                            false
                        }
                    };
                    if files.cut && begun {
                        // Nobody else may move them a second time.
                        self.cut = None;
                        thread("clipboard", move || {
                            if paste::number() == number {
                                paste::clear();
                            }
                        });
                    }
                }
            }
            Word::Look(turn, part) => self.look_part(turn, part, cx),
            Word::About(turn, facts) => self.about_facts(turn, facts),
            Word::Weighed(end) => {
                // Only once all is known, so that nothing runs away below the pointer.
                if end && self.sort_of(self.tab()).by == By::Size {
                    self.tab_mut().sorted = None;
                    self.rearrange(self.now, cx);
                }
            }
            Word::Extras(turn, all) => self.others(turn, all, cx),
            Word::Pinned(mine, all) => {
                // Unless it was changed again, which is written in a moment.
                if self.store.pinned == mine {
                    self.keeper.pinned(&all);
                    self.store.pinned = all;
                }
            }
            Word::Trouble(why) => self.say(why, true, cx),
        }
    }

    /// Shows a folder in a tab. If it is the same one with changes, the selection stays.
    fn shows(&mut self, at: usize, folder: Arc<Folder>, rows: Rows, cx: &mut Context<Self>) {
        let t = &mut self.tabs[at];
        if std::mem::take(&mut t.fresh) {
            t.picked.clear();
            (t.cursor, t.anchor) = (None, None);
            t.scroll.0.borrow_mut().deferred_scroll_to_item = None;
            t.scroll.0.borrow().base_handle.set_offset(point(px(0.), t.top.unwrap_or_default()));
            let id = t.id;
            self.end_band(id);
        } else {
            let old = t.folder.clone();
            t.picked = t.picked.moved(&old, &folder);
            if let Some(Hold::Band { before, .. }) = self.hold.as_mut().filter(|_| at == self.now) {
                *before = before.moved(&old, &folder);
            }
            self.off = None;
            let same = |i: Option<u32>| {
                let i = i.filter(|i| (*i as usize) < old.items.len())? as usize;
                let same = |n: &usize| folder.whose(*n) == old.whose(i);
                // More finds stand behind the ones before.
                Some(i).filter(|i| *i < folder.items.len()).filter(same).or_else(|| (0..folder.items.len()).find(same)).map(|n| n as u32)
            };
            // Where something was deleted, the arrow keys go on from its place.
            let near = || Some(*rows.shown.get(t.row_of(t.cursor?)?.min(rows.shown.len().checked_sub(1)?))?);
            (t.cursor, t.anchor) = (same(t.cursor).or_else(near), same(t.anchor));
            if let Some(r) = self.rename.as_mut().filter(|r| r.tab == t.id) {
                match (0..folder.items.len()).find(|i| folder.path(*i) == r.path) {
                    Some(i) => r.item = i as u32,
                    None => self.rename = None,
                }
            }
        }
        let t = &mut self.tabs[at];
        t.folder = folder;
        t.show(rows);
        cx.notify();
    }

    /// The frame around items ends when they are others now.
    fn end_band(&mut self, tab: u64) {
        if self.tab().id == tab && matches!(self.hold, Some(Hold::Band { .. })) {
            self.hold = None;
        }
    }

    /// Brings the finds of a search up to date, on another thread.
    fn mend(&mut self, at: usize, moved: Vec<(PathBuf, PathBuf)>) {
        let sort = self.sort_of(&self.tabs[at]);
        let t = &mut self.tabs[at];
        let Some(f) = t.find.as_mut().filter(|f| f.deep.is_some() && !moved.is_empty()) else { return };
        if f.going {
            return f.late.extend(moved);
        }
        let (id, turn, folder, typed, tx) = (t.id, t.turn, t.folder.clone(), f.typed.clone(), self.tx.clone());
        rayon::spawn(move || {
            let new = folder::mend(&folder, &typed, &moved);
            let rows = folder::arrange(&new, &How { sort, hidden: true, typed: String::new() });
            _ = tx.send_blocking(Word::Mended(id, turn, Arc::new(new), rows));
        });
    }

    /// Selects what a tab waits for, if it is there by now.
    fn settle(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let front = at == self.now;
        let t = &mut self.tabs[at];
        let ready = t.state == State::Ready;
        // The place to be may only exist once everything is there.
        if let Some(top) = t.top {
            t.scroll.0.borrow().base_handle.set_offset(point(px(0.), top));
            if ready {
                t.top = None;
            }
        }
        if t.fresh {
            return;
        }
        let Some(wish) = &t.wait else { return };
        let here = fold(&t.folder.path);
        let names: HashSet<&std::ffi::OsStr> = wish.paths.iter().filter(|p| p.parent().is_some_and(|p| fold(p) == here)).filter_map(|p| p.file_name()).collect();
        let found: Vec<u32> = if names.len() == 1 {
            names.iter().filter_map(|n| t.folder.find(n)).map(|i| i as u32).collect()
        } else {
            (0..t.folder.items.len()).filter(|i| t.folder.path(*i).file_name().is_some_and(|n| names.contains(n))).map(|i| i as u32).collect()
        };
        let all = found.len() == names.len();
        if !all && !(ready && wish.until.is_none_or(|u| Instant::now() > u)) {
            return;
        }
        // It is over now, whatever was found, so that it never replaces a later selection.
        let name = wish.name;
        t.wait = None;
        let shown: HashSet<u32> = t.rows.shown.iter().copied().collect();
        let found: Vec<u32> = found.into_iter().filter(|i| shown.contains(i)).collect();
        let Some(first) = found.first().copied() else { return };
        t.pick_one(first);
        found.iter().for_each(|i| t.picked.set(&t.folder, *i, true));
        if t.top.is_none()
            && let Some(row) = t.row_of(first)
        {
            self.reveal_in(at, row, ScrollStrategy::Nearest);
        }
        if name && front {
            self.rename(first, window, cx);
        }
    }

    /// Sorts and filters what is there anew, on another thread.
    fn rearrange(&mut self, at: usize, _: &mut Context<Self>) {
        let t = &self.tabs[at];
        let (id, folder, how, tx) = (t.id, t.folder.clone(), self.how(t), self.tx.clone());
        if let Some(r) = &t.reader {
            *r.how.lock().unwrap_or_else(|e| e.into_inner()) = how.clone();
        }
        // The order of the whole folder stays when only the filter changes.
        let known = (t.sorted == Some(how.sort)).then(|| t.rows.all.clone());
        rayon::spawn(move || {
            let rows = match known {
                Some(all) => folder::again(&folder, &how, all),
                None => folder::arrange(&folder, &how),
            };
            _ = tx.send_blocking(Word::Rows(id, folder, how, rows));
        });
    }

    fn rearrange_all(&mut self, cx: &mut Context<Self>) {
        (0..self.tabs.len()).for_each(|i| self.rearrange(i, cx));
    }

    /// Brings an item into sight.
    fn reveal(&self, item: u32) {
        if let Some(row) = self.tab().row_of(item) {
            self.reveal_row(row, ScrollStrategy::Nearest);
        }
    }

    fn reveal_row(&self, row: usize, how: ScrollStrategy) {
        self.reveal_in(self.now, row, how);
    }

    fn reveal_in(&self, tab: usize, row: usize, how: ScrollStrategy) {
        let columns = if self.grid() { self.columns.max(1) } else { 1 };
        self.tabs[tab].scroll.scroll_to_item(row / columns, how);
    }

    fn type_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut i = TextInput::new("Type a path", false, cx);
            i.set_text(&self.tab().path.to_string_lossy(), cx);
            i.select(0..i.text().len(), cx);
            i
        });
        let focus = input.read(cx).focus.clone();
        let heard = cx.subscribe_in(&input, window, |this, input, e: &InputEvent, window, cx| match e {
            InputEvent::Enter => match place(input.read(cx).text(), &this.tab().path) {
                Some(to) => this.go(to, None, window, cx),
                None => this.quiet(window, cx),
            },
            InputEvent::Escape => this.quiet(window, cx),
            InputEvent::Changed => {}
        });
        let left = cx.on_blur(&focus, window, |this, _, cx| {
            this.typing = None;
            cx.notify();
        });
        window.focus(&focus, cx);
        self.typing = Some((input, [heard, left]));
        cx.notify();
    }

    fn rename(&mut self, item: u32, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.tab();
        let Some(it) = t.folder.items.get(item as usize) else { return };
        let (tab, path, name) = (t.id, t.folder.path(item as usize), t.folder.name(item as usize).to_string());
        // The ending stays, unless someone wants to change it.
        let stem = if it.is(DIR) { name.len() } else { name.rfind('.').filter(|i| *i > 0).unwrap_or(name.len()) };
        let input = cx.new(|cx| {
            let mut i = TextInput::new("Name", false, cx);
            i.set_text(&name, cx);
            i.select(0..stem, cx);
            i
        });
        let focus = input.read(cx).focus.clone();
        let heard = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::Enter => this.name_it(window, cx),
            InputEvent::Escape => {
                this.rename = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }
            InputEvent::Changed => {
                if let Some(r) = &mut this.rename {
                    r.trouble = None;
                    cx.notify();
                }
            }
        });
        let left = cx.on_blur(&focus, window, |this, window, cx| this.name_it(window, cx));
        window.focus(&focus, cx);
        self.reveal(item);
        self.rename = Some(Rename { tab, path, item, input, trouble: None, _heard: [heard, left] });
        cx.notify();
    }

    /// Takes the new name, unless it cannot be one.
    fn name_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.rename else { return };
        let name = r.input.read(cx).text().trim_start().to_string();
        let left = !r.input.read(cx).focus.is_focused(window);
        let changed = r.path.file_name().is_none_or(|n| *n != *name);
        if let Some(why) = crate::sys::act::bad_name(&name).filter(|_| changed && !left) {
            r.trouble = Some(why);
            return cx.notify();
        }
        let path = r.path.clone();
        self.rename = None;
        if changed && crate::sys::act::bad_name(&name).is_none() {
            self.work(Job::Rename(path, name), cx);
        }
        if !left {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn find(&mut self, everywhere: bool, inside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let label = if inside { "Find in files" } else { "Find files" };
        if let Some(f) = &mut self.tab_mut().find {
            let other = (f.everywhere, f.inside) != (everywhere, inside);
            (f.everywhere, f.inside) = (everywhere, inside);
            let input = f.input.clone();
            input.update(cx, |i, _| i.placeholder(label));
            window.focus(&input.read(cx).focus.clone(), cx);
            if other {
                self.asked(window, cx);
            }
            return;
        }
        let input = cx.new(|cx| TextInput::new(label, false, cx));
        window.focus(&input.read(cx).focus.clone(), cx);
        let heard = cx.subscribe_in(&input, window, |this, input, e: &InputEvent, window, cx| match e {
            InputEvent::Changed => this.asked(window, cx),
            InputEvent::Enter => {
                if input.read(cx).text().trim().is_empty() {
                    this.shut_find(window, cx);
                } else {
                    this.search(cx);
                }
            }
            InputEvent::Escape => this.shut_find(window, cx),
        });
        self.tab_mut().find = Some(Find { input, everywhere, inside, seen: Arc::default(), needle: None, soon: Task::ready(()), best: false, missing: vec![], deep: None, going: false, typed: String::new(), late: vec![], _heard: heard });
        cx.notify();
    }

    /// Something else was typed, or it is to be looked for elsewhere.
    fn asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now;
        let Some(f) = &self.tab().find else { return };
        let (text, everywhere, inside) = (f.input.read(cx).text().trim().to_string(), f.everywhere, f.inside);
        if inside {
            // What was looked for is over with the first other letter.
            if let Some(stop) = &f.deep {
                stop.store(true, Relaxed);
            }
            self.tab_mut().turn += 1;
            if inside::wanted(&text).0.is_some_and(|n| n.len() > 1) {
                let soon = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(110)).await;
                    _ = this.update(cx, |this, cx| if this.now == now && this.tab().find.as_ref().is_some_and(|f| f.inside) { this.search(cx) });
                });
                if let Some(f) = &mut self.tab_mut().find {
                    f.soon = soon;
                }
                return cx.notify();
            }
        }
        if let Some(f) = &mut self.tab_mut().find {
            f.soon = Task::ready(());
        }
        if everywhere && !text.is_empty() {
            // The names of all drives are at hand, so every letter gets its answer.
            return self.search(cx);
        }
        if self.tab().deep() {
            // Back to the folder itself.
            let find = self.tab_mut().find.take();
            self.load(now, None, cx);
            if let Some(mut f) = find {
                if let Some(stop) = f.deep.take() {
                    stop.store(true, Relaxed);
                }
                (f.going, f.best) = (false, false);
                window.focus(&f.input.read(cx).focus.clone(), cx);
                self.tab_mut().find = Some(f);
            }
        }
        self.tab_mut().typed = if inside { String::new() } else { text };
        self.rearrange(now, cx);
        cx.notify();
    }

    fn shut_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.iter().filter(|t| t.find.is_some()).count() == 1 {
            find::forget();
        }
        let now = self.now;
        window.focus(&self.focus, cx);
        let keep = self.tab().picked.iter().next().map(|i| self.tab().folder.path(i as usize));
        if self.tab().deep() {
            // A find is shown where it really is.
            return match keep.as_ref().and_then(|k| k.parent()).filter(|p| *p != self.tab().path) {
                Some(p) => self.go(p.into(), keep, window, cx),
                None => self.load(now, keep, cx),
            };
        }
        let t = self.tab_mut();
        t.find = None;
        t.wait = keep.map(|k| Wish { paths: vec![k], name: false, until: None });
        if !std::mem::take(&mut t.typed).is_empty() {
            self.rearrange(now, cx);
        }
        cx.notify();
    }

    /// Looks through all folders below this one, or everywhere.
    fn search(&mut self, cx: &mut Context<Self>) {
        let hidden = self.store.hidden;
        let own = self.store.sort;
        let tx = self.tx.clone();
        let t = &mut self.tabs[self.now];
        let Some(f) = &mut t.find else { return };
        let typed = f.input.read(cx).text().trim().to_string();
        let again = f.deep.is_some();
        if let Some(old) = f.deep.take() {
            old.store(true, Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        f.deep = Some(stop.clone());
        f.going = true;
        let (everywhere, inside) = (f.everywhere, f.inside);
        f.soon = Task::ready(());
        f.seen = Arc::default();
        f.needle = if inside { inside::wanted(&typed).0.map(Arc::new) } else { None };
        let seen = f.seen.clone();
        // Enter once more asks for all there are.
        let most = if everywhere && f.typed != typed { FIRST } else { folder::MOST };
        // Whoever chose an order for these finds keeps it while typing.
        let best = f.best || !again;
        f.best = best;
        t.turn += 1;
        t.reader = None;
        f.typed = typed.clone();
        f.late.clear();
        t.typed.clear();
        t.wait = None;
        t.state = State::Part;
        t.top = None;
        if (everywhere || inside) && again {
            // The old finds stay for the blink until the new ones are there.
            t.fresh = true;
        } else {
            (t.folder, t.rows, t.sorted) = (Arc::new(Folder::new(t.path.clone())), Rows::default(), None);
            t.picked.clear();
            (t.cursor, t.anchor) = (None, None);
        }
        let (id, turn, root) = (t.id, t.turn, t.path.clone());
        self.end_band(id);
        thread("search", move || {
            let begun = Instant::now();
            let sorted = |found: Arc<Folder>, end: bool, sort: folder::Sort| {
                // While more comes, nothing moves away from where it is.
                let rows = if end || sort.by == By::Best {
                    folder::arrange(&found, &How { sort, hidden: true, typed: String::new() })
                } else {
                    let all = Arc::new((0..found.items.len() as u32).collect::<Vec<_>>());
                    Rows { all: all.clone(), shown: all }
                };
                if end {
                    time(|| format!("{} found in {:?}", found.items.len(), begun.elapsed()));
                }
                _ = tx.send_blocking(Word::Found(id, turn, found, rows, sort, end));
            };
            let first = if best { folder::Sort { by: By::Best, down: false } } else { own };
            if inside {
                let tell = |f: Option<Arc<Folder>>, end| match f {
                    Some(f) => sorted(f, end, first),
                    None => _ = tx.send_blocking(Word::Going),
                };
                return if super::demo() { demo::inside(&root, &typed, &seen, tell) } else { inside::search(&root, &typed, hidden, &stop, &seen, tell) };
            }
            let wanted = folder::Wanted::new(&typed);
            let filter = &wanted.filter;
            // Sizes and dates are not among the names, so more of these have to be looked at.
            let most = if filter.facts() { folder::MOST } else { most };
            // Only by size or date: that is known where the folders themselves are read.
            let nameless = wanted.text.is_empty() && filter.exts.is_empty();
            if super::demo() {
                return demo::search(&root, &typed, |f, end| sorted(f, end, first));
            }
            let mut asked = false;
            loop {
                let mut names = find::OPEN.lock().unwrap_or_else(|e| e.into_inner());
                if stop.load(Relaxed) && everywhere {
                    return;
                }
                if names.as_ref().is_none_or(|f| !f.whole()) {
                    *names = find::Finder::open();
                }
                let below = (!everywhere).then_some(&*root);
                if let Some(f) = names.as_mut() {
                    // What was known before is there at once. What is new follows.
                    if everywhere && !asked && !filter.facts() {
                        sorted(Arc::new(f.find(&typed, below, hidden, most, &stop)), false, first);
                    }
                    f.refresh();
                    if everywhere || f.knows(&root) && !nameless {
                        let found = f.find(&typed, below, hidden, most, &stop);
                        drop(names);
                        if found.items.len() > FIRST && !filter.facts() {
                            sorted(Arc::new(found.clone()), false, first);
                        }
                        let found = folder::facts(&found, filter, &stop, |so_far| if filter.facts() { sorted(Arc::new(so_far.clone()), false, first) });
                        if everywhere && stop.load(Relaxed) {
                            return;
                        }
                        sorted(Arc::new(found), true, first);
                    } else {
                        drop(names);
                    }
                } else {
                    drop(names);
                }
                if !everywhere {
                    break;
                }
                let missing = find::Finder::missing();
                let done = missing.is_empty();
                _ = tx.send_blocking(Word::Missing(id, turn, missing));
                if done {
                    return;
                }
                if !std::mem::replace(&mut asked, true) {
                    find::start(true);
                }
                let before = find::Finder::missing().len();
                while find::Finder::missing().len() == before {
                    std::thread::sleep(Duration::from_millis(500));
                    if stop.load(Relaxed) {
                        return;
                    }
                }
            }
            // Where nobody tells what changes, all folders are looked through.
            let known = !nameless && find::OPEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|f| f.knows(&root));
            if !known {
                folder::search(&root, &typed, hidden, &stop, |f, end| sorted(f, end, own));
            }
        });
        cx.notify();
    }

    fn stop_search(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.tab().find.as_ref().and_then(|f| f.deep.as_ref()) {
            stop.store(true, Relaxed);
        }
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.ask.take().is_some() || self.hold.take().is_some() {
        } else if self.about.is_some() {
            self.shut_about(cx);
        } else if self.look.is_some() {
            self.shut_look(cx);
        } else if self.tab().find.is_some() {
            self.shut_find(window, cx);
        } else {
            self.tab_mut().pick_none();
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        if self.menu.is_some() && self.menu_key(key, window, cx) {
            return cx.stop_propagation();
        }
        if let Some(a) = &self.ask {
            match key {
                "enter" => {
                    let paths = a.paths.clone();
                    self.ask = None;
                    self.work(Job::Erase(paths), cx);
                }
                "escape" => self.ask = None,
                _ => {}
            }
            cx.notify();
            return cx.stop_propagation();
        }
        if self.about.is_some() {
            if matches!(key, "escape" | "enter" | "space") {
                self.shut_about(cx);
            }
            return cx.stop_propagation();
        }
        let typing = !self.focus.is_focused(window);
        if typing && !matches!(key, "down" | "up") && of_key(key, m, true).is_none() {
            return;
        }
        // From the search into what it found.
        if typing && matches!(key, "down" | "up") && self.rename.is_none() && self.typing.is_none() && !m.modified() {
            window.focus(&self.focus, cx);
        }
        cx.stop_propagation();
        if let Some(act) = of_key(key, m, typing) {
            return self.act(act, window, cx);
        }
        self.walk(e, window, cx);
    }

    /// Keys that move the selection or look for a name.
    fn walk(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let (grid, columns, page) = (self.grid(), if self.grid() { self.columns as isize } else { 1 }, self.page() as isize);
        let by = match e.keystroke.key.as_str() {
            "down" => columns,
            "up" => -columns,
            "left" if grid => -1,
            "right" if grid => 1,
            "pagedown" => page * columns,
            "pageup" => -page * columns,
            "home" => isize::MIN,
            "end" => isize::MAX,
            "escape" => return self.escape(window, cx),
            "space" if self.jump.0.is_empty() || self.jump.1.elapsed() > PAUSE => return self.toggle_look(window, cx),
            _ => {
                if let Some(c) = e.keystroke.key_char.as_deref().filter(|c| !m.control && !m.alt && !c.chars().any(char::is_control)) {
                    self.jump_to(c, cx);
                }
                return;
            }
        };
        let t = self.tab_mut();
        let last = t.rows.shown.len() as isize - 1;
        if last < 0 {
            return;
        }
        let now = t.cursor.and_then(|c| t.row_of(c)).map(|r| r as isize);
        let next = match now {
            None if by == isize::MAX => last,
            None => 0,
            // One more row down from the row before the last goes to the end of the last one.
            Some(n) if by == columns && n + by > last && columns > 1 => if n / columns < last / columns { last } else { n },
            Some(n) if by == -columns && n < columns && columns > 1 => n,
            Some(n) => n.saturating_add(by).clamp(0, last),
        } as usize;
        let item = t.rows.shown[next];
        if m.shift {
            t.pick_to(next, false);
        } else if m.control {
            t.cursor = Some(item);
            t.chosen();
        } else {
            t.pick_one(item);
        }
        self.reveal_row(next, ScrollStrategy::Nearest);
        self.look_moved(cx);
        cx.notify();
    }

    /// Goes to the next name that begins with what is typed.
    fn jump_to(&mut self, c: &str, cx: &mut Context<Self>) {
        let c = c.to_lowercase();
        if self.jump.1.elapsed() > PAUSE {
            self.jump.0.clear();
        }
        self.jump.1 = Instant::now();
        // The same letter again goes on to the next name with it.
        let more = self.jump.0.is_empty() || self.jump.0 == c;
        if !more || self.jump.0.is_empty() {
            self.jump.0.push_str(&c);
        }
        let wanted = folder::Wanted::words(&self.jump.0);
        let t = self.tab_mut();
        let n = t.rows.shown.len();
        let from = t.cursor.and_then(|c| t.row_of(c)).map_or(0, |r| r + more as usize);
        let mut small = vec![];
        let hit = (0..n).map(|i| (from + i) % n).find(|r| t.folder.begins(t.rows.shown[*r] as usize, &wanted, &mut small));
        if let Some(row) = hit {
            t.pick_one(t.rows.shown[row]);
            self.reveal_row(row, ScrollStrategy::Nearest);
            self.look_moved(cx);
        }
        cx.notify();
    }
}

/// After this long, typing begins a new name.
const PAUSE: Duration = Duration::from_millis(900);

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.first) {
            time(|| "first picture is being drawn".into());
            window.on_next_frame(|_, _| time(|| "first picture is on the screen".into()));
        }
        self.gallery.begin();
        let list = self.list(window, cx).into_any_element();
        let over = self.overlay(window, cx);
        div()
            .id("files")
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, _, window, cx| this.act(Act::Back, window, cx)))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), cx.listener(|this, _, window, cx| this.act(Act::Forward, window, cx)))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .on_drag_move(cx.listener(Self::leaving))
            .child(self.side(window, cx))
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(self.top(window, cx)).child(div().flex_1().min_h_0().relative().child(list)).child(self.foot(cx)))
            .children(over)
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, place, plain};

    #[test]
    fn places_as_people_type_them() {
        let here = Path::new(r"C:\a\b");
        let p = |s| place(s, here).map(|p| p.to_string_lossy().to_string());
        assert_eq!(p("c:"), Some(r"c:\".into()));
        assert_eq!(p(r#" "C:/x/y" "#), Some(r"C:\x\y".into()));
        assert_eq!(p(r"..\c"), Some(r"C:\a\c".into()));
        assert_eq!(p(r"\\server\share"), Some(r"\\server\share\".into()));
        assert_eq!(p(r"100% sure"), Some(r"C:\a\b\100% sure".into()));
        assert_eq!(p(r"%nothing here%\x"), Some(r"C:\a\b\%nothing here%\x".into()));
        assert_eq!(p("  "), None);
        unsafe { std::env::set_var("GROUNDSWELL_TEST_PLACE", r"D:\z") };
        assert_eq!(p(r"%GROUNDSWELL_TEST_PLACE%\q"), Some(r"D:\z\q".into()));
        assert_eq!((plain(Path::new(r"C:\")), plain(&PathBuf::from(r"C:\a b"))), ("C:".into(), "a b".into()));
    }
}
