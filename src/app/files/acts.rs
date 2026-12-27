//! Everything the window can do, and the keys for it.

use super::kinds::{self, items};
use super::store::{PICTURE, TEXT};
use super::{Ask, Files, Note, Tab, Undo, Wish, Word, plain};
use crate::app::{away, demo};
use crate::sys::act::{self, Before, Done, Job};
use crate::sys::folder::{By, DIR, LINK, fold};
use crate::sys::{ask, paste, thread};
use crate::ui::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open,
    OpenTab,
    OpenWith,
    Look,
    Copy,
    Cut,
    Paste,
    PasteInto(PathBuf),
    CopyPath,
    Rename,
    Delete,
    Erase,
    NewFolder,
    Undo,
    /// The one with this number.
    UndoThis(u64),
    SelectAll,
    Pin(PathBuf),
    Unpin(PathBuf),
    Terminal,
    Properties,
    /// Those of a place that is not in the list.
    About(PathBuf),
    More,
    Back,
    Forward,
    Up,
    Refresh,
    NewTab,
    CloseTab,
    NextTab(isize),
    Go(PathBuf),
    GoTab(PathBuf),
    Path,
    Find,
    /// On all drives.
    FindAll,
    /// In what is written in files.
    FindInside,
    /// The folder a find is in.
    Whereabouts,
    Grid(bool),
    Hidden,
    Sizes,
    Sort(By),
    /// Larger or smaller.
    Text(i32),
    Picture(i32),
}

impl Act {
    /// Whether it does something to the files that are selected.
    fn on_files(&self) -> bool {
        use Act::*;
        matches!(self, Open | OpenTab | OpenWith | Copy | Cut | CopyPath | Rename | Delete | Erase | Terminal | Properties | More)
    }
}

/// What a key does, wherever the window has the keyboard. `typing` is true while a text field
/// has it, which needs most keys for itself.
pub fn of_key(key: &str, m: Modifiers, typing: bool) -> Option<Act> {
    let only = |c: bool, a: bool, s: bool| m.control == c && m.alt == a && m.shift == s;
    if only(true, false, false) || m.control && key == "tab" {
        let act = match key {
            "t" => Act::NewTab,
            "w" => Act::CloseTab,
            "tab" => Act::NextTab(if m.shift { -1 } else { 1 }),
            "l" => Act::Path,
            "f" => Act::Find,
            "g" => Act::FindInside,
            "h" => Act::Hidden,
            "1" => Act::Grid(false),
            "2" => Act::Grid(true),
            "=" | "+" => Act::Text(5),
            "-" => Act::Text(-5),
            "enter" if !typing => Act::OpenTab,
            "c" if !typing => Act::Copy,
            "x" if !typing => Act::Cut,
            "v" if !typing => Act::Paste,
            "z" if !typing => Act::Undo,
            "a" if !typing => Act::SelectAll,
            _ => return None,
        };
        return Some(act);
    }
    if only(true, false, true) {
        return match key {
            "n" => Some(Act::NewFolder),
            "f" => Some(Act::FindAll),
            "c" if !typing => Some(Act::CopyPath),
            _ => None,
        };
    }
    if only(false, true, false) {
        return Some(match key {
            "left" => Act::Back,
            "right" => Act::Forward,
            "up" => Act::Up,
            "d" => Act::Path,
            "enter" if !typing => Act::Properties,
            _ => return None,
        });
    }
    if typing {
        return (key == "f5").then_some(Act::Refresh);
    }
    match key {
        "delete" if only(false, false, true) => Some(Act::Erase),
        _ if !only(false, false, false) => None,
        "enter" => Some(Act::Open),
        "backspace" => Some(Act::Back),
        "f2" => Some(Act::Rename),
        "f5" => Some(Act::Refresh),
        "f6" => Some(Act::Path),
        "f3" => Some(Act::Find),
        "delete" => Some(Act::Delete),
        _ => None,
    }
}

/// The same drive or the same share.
fn same_drive(a: &Path, b: &Path) -> bool {
    match (a.components().next(), b.components().next()) {
        (Some(a), Some(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
        _ => false,
    }
}

/// What dropping these into a folder does: like the Explorer it moves on the same drive and
/// copies to another one, unless Ctrl or Shift says otherwise. What comes from another program
/// is copied, too, because that is what the pointer says there.
pub fn dropped(paths: &[PathBuf], to: &Path, m: Modifiers, other: bool) -> Option<Job> {
    let first = paths.first()?;
    // Nothing fits into itself.
    if paths.iter().any(|p| Path::new(&fold(to)).starts_with(fold(p))) {
        return None;
    }
    let copy = m.control || !m.shift && (other || !same_drive(first, to));
    if !m.control && paths.iter().all(|p| p.parent().is_some_and(|p| fold(p) == fold(to))) {
        return None;
    }
    Some(if copy { Job::Copy(paths.to_vec(), to.into()) } else { Job::Move(paths.to_vec(), to.into()) })
}

/// What takes back what was done, but nothing that was there before.
fn back(job: &Job, done: &Done) -> Option<Job> {
    let brought = done.brought();
    let undo = match job {
        Job::Copy(..) | Job::NewFolder(_) => Job::Recycle(brought.iter().map(|c| c.to.clone()).collect()),
        Job::Move(..) | Job::Rename(..) => Job::PutBack(brought.iter().map(|c| (c.to.clone(), c.from.clone())).collect()),
        Job::Recycle(_) => Job::PutBack(brought.iter().filter(|c| c.bin).map(|c| (c.to.clone(), c.from.clone())).collect()),
        Job::PutBack(_) | Job::Erase(_) => return None,
    };
    let something = match &undo {
        Job::Recycle(l) => !l.is_empty(),
        Job::PutBack(l) => !l.is_empty(),
        _ => false,
    };
    something.then_some(undo)
}

/// What to say about it.
fn told(job: &Job, done: &Done, undoing: Option<usize>) -> Option<String> {
    let n = done.count(|_| true);
    if n == 0 {
        return undoing.map(|_| "Nothing was taken back".into());
    }
    Some(match job {
        _ if undoing == Some(0) => "Taken back".into(),
        _ if undoing.is_some() => format!("Taken back, except {} that replaced others", items(undoing?)),
        Job::Copy(..) => format!("Copied {}", items(n)),
        Job::Move(..) => format!("Moved {}", items(n)),
        Job::Recycle(_) => match (done.count(|c| c.bin), done.count(|c| !c.bin)) {
            (bin, 0) => format!("{} in the Recycle Bin", items(bin)),
            (0, gone) => format!("Deleted {}", items(gone)),
            (bin, gone) => format!("{} in the Recycle Bin, {} deleted for good", items(bin), kinds::count(gone)),
        },
        Job::Erase(_) => format!("Deleted {}", items(n)),
        _ => return None,
    })
}

impl Files {
    /// Where new things go: the folder that is shown.
    fn here(&self) -> PathBuf {
        self.tab().path.clone()
    }

    fn one(&self) -> Option<PathBuf> {
        let t = self.tab();
        match t.once()[..] {
            [i] => Some(t.folder.path(i as usize)),
            _ => None,
        }
    }

    /// While the preview is open, everything is about the file in it and no other. Says
    /// whether to go on.
    fn mind_look(&mut self, act: &Act, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.look.as_ref().filter(|_| act.on_files()).map(|l| l.path.clone()) else { return true };
        let t = self.tab_mut();
        let there = t.at(&path).filter(|i| t.row_of(*i).is_some());
        if let Some(i) = there {
            t.pick_one(i);
        }
        if there.is_none() || !matches!(act, Act::Copy | Act::Cut | Act::CopyPath) {
            self.shut_look(cx);
        }
        if there.is_none() {
            self.say(format!("“{}” is no longer here", plain(&path)), true, cx);
        }
        there.is_some()
    }

    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.menu.take();
        if !self.mind_look(&act, cx) {
            return;
        }
        // These hand the names to other programs, which would take another file.
        if matches!(act, Act::Copy | Act::Cut | Act::OpenWith | Act::Terminal | Act::More)
            && let Some(why) = act::refused(&self.tab().paths())
        {
            return self.say(why, true, cx);
        }
        let paths = || self.tab().paths();
        match act {
            Act::Open => self.open(false, window, cx),
            Act::OpenTab => self.open(true, window, cx),
            Act::Look => self.toggle_look(window, cx),
            Act::Copy | Act::Cut => {
                let files = paste::Files { paths: paths(), cut: act == Act::Cut };
                if files.paths.is_empty() || demo() {
                    return cx.notify();
                }
                let word = format!("{} {}", if files.cut { "Cut" } else { "Copied" }, items(files.paths.len()));
                let tx = self.tx.clone();
                thread("copy", move || {
                    let done = paste::set(&files);
                    let cut = (done && files.cut).then(|| (files.paths.into_iter().collect(), paste::number()));
                    _ = tx.send_blocking(Word::Copied(cut, if done { word } else { "Another program holds the clipboard".into() }, !done));
                });
            }
            Act::Paste => self.paste(self.here()),
            Act::PasteInto(to) => self.paste(to),
            Act::CopyPath => {
                let mut paths = paths();
                if paths.is_empty() {
                    paths.push(self.here());
                }
                let text = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\r\n");
                self.say(if paths.len() == 1 { "Copied the path".into() } else { format!("Copied {} paths", kinds::count(paths.len())) }, false, cx);
                thread("copy", move || _ = paste::set_text(&text));
            }
            Act::Rename => {
                let picked = &self.tab().picked;
                let one = if picked.len() == 1 { picked.iter().next() } else { None };
                if let Some(i) = one {
                    self.rename(i, window, cx);
                }
            }
            Act::Delete => {
                let paths = paths();
                if !paths.is_empty() {
                    _ = self.work(Job::Recycle(paths), cx);
                }
            }
            Act::Erase => {
                let paths = paths();
                if !paths.is_empty() {
                    self.ask = Some(Ask { paths });
                    window.focus(&self.focus, cx);
                }
            }
            Act::NewFolder => _ = self.work(Job::NewFolder(self.here()), cx),
            Act::Undo => {
                let last = self.undo.pop();
                self.take_back(last, cx);
            }
            Act::UndoThis(id) => {
                let at = self.undo.iter().position(|u| u.id == id);
                let this = at.map(|i| self.undo.remove(i));
                self.take_back(this, cx);
            }
            Act::SelectAll => {
                let t = self.tab_mut();
                let folder = t.folder.clone();
                t.chosen();
                t.rows.shown.clone().iter().for_each(|i| t.picked.set(&folder, *i, true));
            }
            Act::Pin(path) => {
                if !self.store.pinned.contains(&path) {
                    self.store.pinned.push(path);
                    self.keep(cx);
                }
            }
            Act::Unpin(path) => {
                self.store.pinned.retain(|p| *p != path);
                self.keep(cx);
            }
            Act::Terminal => {
                let one = self.one().filter(|_| self.tab().picked.iter().next().is_some_and(|i| self.tab().folder.items[i as usize].is(DIR)));
                let to = one.unwrap_or_else(|| self.here());
                self.outside("Terminal", cx, move |_, _| ask::terminal(to));
            }
            Act::OpenWith => {
                if let (Some(p), Some(menu)) = (self.one(), menu) {
                    self.ask_others(menu, Some(p), window);
                }
            }
            Act::Properties => {
                let t = self.tab();
                let picked: Vec<_> = t.once().into_iter().map(|i| i as usize).collect();
                match picked.is_empty() {
                    true => self.about(vec![(self.here(), true, false)], None, window, cx),
                    false => {
                        let all = picked.iter().map(|i| (t.folder.path(*i), t.folder.items[*i].is(DIR), t.folder.items[*i].is(LINK))).collect();
                        self.about(all, Some(picked[0]), window, cx);
                    }
                }
            }
            Act::More => {
                if let Some(menu) = menu {
                    self.ask_others(menu, None, window);
                }
            }
            Act::About(path) => self.about(vec![(path, true, false)], None, window, cx),
            Act::Back => self.travel(false, window, cx),
            Act::Forward => self.travel(true, window, cx),
            Act::Up => {
                if let Some(up) = self.tab().path.parent().map(PathBuf::from) {
                    let from = self.here();
                    self.go(up, Some(from), window, cx);
                }
            }
            Act::Refresh => {
                self.gallery.empty(cx);
                self.weigh(true);
                if self.tab().deep() {
                    self.search(cx);
                } else if let Some(r) = &self.tab().reader {
                    r.look_again();
                } else {
                    self.load(self.now, None, cx);
                }
            }
            Act::NewTab => {
                let here = self.here();
                self.new_tab(here, true, window, cx);
            }
            Act::CloseTab => self.close_tab(self.now, window, cx),
            Act::NextTab(by) => {
                let to = (self.now as isize + by).rem_euclid(self.tabs.len() as isize);
                self.show_tab(to as usize, window, cx);
            }
            Act::Go(path) => self.go(path, None, window, cx),
            Act::GoTab(path) => self.new_tab(path, false, window, cx),
            Act::Path => self.type_path(window, cx),
            Act::Find => self.find(false, false, window, cx),
            Act::FindAll => self.find(true, false, window, cx),
            Act::FindInside => self.find(false, true, window, cx),
            Act::Whereabouts => {
                if let Some(up) = self.one().as_ref().and_then(|p| p.parent()).map(PathBuf::from) {
                    let here = self.one();
                    self.go(up, here, window, cx);
                }
            }
            Act::Grid(on) => {
                let top = self.first_row();
                self.store.grid = on;
                self.keep(cx);
                self.reveal_row(top, ScrollStrategy::Top);
            }
            Act::Hidden => {
                self.store.hidden = !self.store.hidden;
                self.keep(cx);
                self.rearrange_all(cx);
            }
            Act::Sizes => {
                self.store.sizes = !self.store.sizes;
                self.keep(cx);
                self.weigh(false);
            }
            Act::Sort(by) => {
                // Finds leave the order in which they came.
                let came = self.sort_of(self.tab()).by == By::Best;
                if let Some(f) = &mut self.tab_mut().find {
                    f.best = false;
                }
                let s = &mut self.store.sort;
                // Dates and sizes are more useful from the top.
                *s = if s.by == by && came { *s } else if s.by == by { crate::sys::folder::Sort { by, down: !s.down } } else { crate::sys::folder::Sort { by, down: matches!(by, By::Date | By::Size) } };
                self.keep(cx);
                self.rearrange_all(cx);
            }
            Act::Text(by) => {
                self.store.text = (self.store.text as i32 + by).clamp(TEXT.0 as i32, TEXT.1 as i32) as u32;
                TEXT_SIZE.store(self.store.text, std::sync::atomic::Ordering::Relaxed);
                self.keep(cx);
            }
            Act::Picture(by) => {
                self.store.picture = (self.store.picture + by as f32).clamp(PICTURE.0, PICTURE.1);
                self.keep(cx);
            }
        }
        cx.notify();
    }

    /// Something that opens a window of another program. Tests only say so.
    pub fn outside(&mut self, what: &str, cx: &mut Context<Self>, f: impl FnOnce(isize, ask::Say)) {
        if away() || demo() {
            return self.say(format!("{what} would open now"), false, cx);
        }
        let tx = self.tx.clone();
        f(self.window, Box::new(move |why| _ = tx.send_blocking(Word::Trouble(why))));
    }

    fn paste(&mut self, to: PathBuf) {
        if demo() {
            return;
        }
        let (tx, id) = (self.tx.clone(), self.tab().id);
        thread("paste", move || {
            if let Some(files) = paste::get() {
                _ = tx.send_blocking(Word::Paste(id, files, paste::number(), to));
            }
        });
    }

    fn take_back(&mut self, undo: Option<Undo>, cx: &mut Context<Self>) {
        match undo {
            Some(Undo { job: Some(job), replaced, .. }) => _ = self.run(job, Some(replaced), cx),
            Some(_) => self.say("That replaced something, so it cannot be taken back".into(), true, cx),
            None => self.say("There is nothing to take back".into(), false, cx),
        }
    }

    /// Opens what is selected: folders in here or in tabs, files with their programs.
    fn open(&mut self, tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.tab();
        let (folders, files): (Vec<u32>, Vec<u32>) = t.once().into_iter().partition(|i| t.folder.items[*i as usize].is(DIR));
        let path = |i: &u32| t.folder.path(*i as usize);
        let (folders, files): (Vec<_>, Vec<_>) = (folders.iter().take(12).map(path).collect(), files.iter().take(12).map(path).collect());
        if let ([one], [], false) = (&folders[..], &files[..], tabs) {
            let one = one.clone();
            return self.go(one, None, window, cx);
        }
        // A find with Ctrl shows where it is.
        if let ([], [one], true) = (&folders[..], &files[..], tabs)
            && let Some(up) = one.parent()
            && self.tab().deep()
        {
            let one = one.clone();
            self.new_tab(up.into(), true, window, cx);
            self.tab_mut().wait = Some(Wish { paths: vec![one], name: false, until: None });
            return;
        }
        folders.into_iter().for_each(|f| self.new_tab(f, false, window, cx));
        for f in files {
            let name = plain(&f);
            self.outside(&name, cx, move |_, say| ask::open(f, say));
        }
    }

    /// Does something to files that can be taken back later. Says whether it began.
    pub fn work(&mut self, job: Job, cx: &mut Context<Self>) -> bool {
        self.run(job, None, cx)
    }

    /// With `undoing` it takes something back, except for this many files that were replaced.
    fn run(&mut self, job: Job, undoing: Option<usize>, cx: &mut Context<Self>) -> bool {
        if demo() {
            self.say("Nothing here is real, so nothing changes".into(), false, cx);
            return false;
        }
        let (tx, id) = (self.tx.clone(), (self.tab().id, self.tab().picks));
        let what = job.clone();
        act::start(job, away(), move |done| _ = tx.send_blocking(Word::Done(id, what, done, undoing)));
        true
    }

    pub fn done(&mut self, (id, picks): (u64, u64), job: Job, done: Done, undoing: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        crate::sys::places::refresh();
        for c in &done.changes {
            crate::sys::weigh::stale(&c.from);
            crate::sys::weigh::stale(&c.to);
        }
        let mut can_undo = None;
        if undoing.is_none() && !done.changes.is_empty() && !matches!(job, Job::Erase(_)) {
            let undo = back(&job, &done);
            self.undos += 1;
            can_undo = undo.is_some().then_some(self.undos);
            self.undo.push(Undo { id: self.undos, job: undo, replaced: done.changes.iter().filter(|c| c.before == Before::File).count() });
            if self.undo.len() > 50 {
                self.undo.remove(0);
            }
        }
        let moved: Vec<(PathBuf, PathBuf)> = match job {
            Job::Copy(..) | Job::NewFolder(_) => done.changes.iter().map(|c| (PathBuf::new(), c.to.clone())).collect(),
            _ => done.changes.iter().map(|c| (c.from.clone(), if c.bin { PathBuf::new() } else { c.to.clone() })).collect(),
        };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id && t.picks == picks && !t.deep()) {
            let here = fold(&t.path);
            let made: Vec<PathBuf> = done.changes.iter().filter(|c| !c.bin && c.to.parent().is_some_and(|p| fold(p) == here)).map(|c| c.to.clone()).collect();
            t.wait = (!made.is_empty()).then(|| Wish { paths: made, name: matches!(job, Job::NewFolder(_)) && undoing.is_none(), until: Some(Instant::now() + Duration::from_secs(2)) });
        }
        for at in 0..self.tabs.len() {
            if let Some(r) = &self.tabs[at].reader {
                r.look_again();
            }
            self.mend(at, moved.clone());
        }
        let text = told(&job, &done, undoing);
        if let Some(why) = done.trouble {
            self.say(why, true, cx);
        } else if let Some(text) = text {
            self.note = Some(Note { text: text.into(), bad: false, undo: can_undo });
            self.note_goes(cx);
        } else if self.note.as_ref().is_some_and(|n| n.undo.is_some()) {
            // It is about what was done before.
            self.note = None;
        }
        if let Some(at) = self.tabs.iter().position(|t| t.id == id) {
            self.settle(at, window, cx);
        }
    }

    pub fn drop_into(&mut self, paths: &[PathBuf], to: &Path, m: Modifiers, other: bool, cx: &mut Context<Self>) {
        if let Some(job) = dropped(paths, to, m, other) {
            _ = self.work(job, cx);
        }
    }
}

impl Tab {
    /// The full paths of what is selected, in the order they are shown.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.once().into_iter().map(|i| self.folder.path(i as usize)).collect()
    }

    /// What is selected, and of several lines of one file only the first.
    pub fn once(&self) -> Vec<u32> {
        let mut seen = std::collections::HashSet::new();
        let several = !self.folder.lines.is_empty();
        self.rows.shown.iter().copied().filter(|i| self.picked.has(*i) && (!several || seen.insert(self.folder.key(*i as usize)))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, Before, By, Done, Job, Modifiers, PathBuf, back, dropped, of_key, told};
    use crate::sys::act::Change;

    fn m(s: &str) -> Modifiers {
        Modifiers { control: s.contains('c'), alt: s.contains('a'), shift: s.contains('s'), ..Default::default() }
    }

    #[test]
    fn keys() {
        let k = |key, mods| of_key(key, m(mods), false);
        assert_eq!([k("t", "c"), k("tab", "cs"), k("left", "a"), k("backspace", "")], [Some(Act::NewTab), Some(Act::NextTab(-1)), Some(Act::Back), Some(Act::Back)]);
        assert_eq!([k("delete", ""), k("delete", "s"), k("n", "cs"), k("n", "c")], [Some(Act::Delete), Some(Act::Erase), Some(Act::NewFolder), None]);
        assert_eq!([k("enter", ""), k("enter", "c"), k("a", "")], [Some(Act::Open), Some(Act::OpenTab), None]);
        // A text field keeps what it needs.
        for (key, mods) in [("delete", ""), ("backspace", ""), ("c", "c"), ("a", "c"), ("z", "c"), ("enter", ""), ("delete", "s")] {
            assert_eq!(of_key(key, m(mods), true), None, "{key}");
        }
        assert_eq!(of_key("w", m("c"), true), Some(Act::CloseTab));
        assert_eq!([of_key("g", m("c"), true), of_key("f", m("cs"), true)], [Some(Act::FindInside), Some(Act::FindAll)]);
        assert_ne!(Act::Sort(By::Name), Act::Sort(By::Size));
    }

    #[test]
    fn dropping_moves_or_copies() {
        let paths = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (a, to) = (paths(&[r"C:\a\x", r"C:\a\y"]), PathBuf::from(r"c:\b"));
        assert_eq!(dropped(&a, &to, m(""), false), Some(Job::Move(a.clone(), to.clone())));
        assert_eq!(dropped(&a, &to, m("c"), false), Some(Job::Copy(a.clone(), to.clone())));
        let far = PathBuf::from(r"D:\b");
        assert_eq!(dropped(&a, &far, m(""), false), Some(Job::Copy(a.clone(), far.clone())));
        assert_eq!(dropped(&a, &far, m("s"), false), Some(Job::Move(a.clone(), far)));
        // Back to where they are, or into themselves.
        assert_eq!(dropped(&a, &PathBuf::from(r"C:\a"), m(""), false), None);
        assert!(dropped(&a, &PathBuf::from(r"C:\a"), m("c"), false).is_some());
        assert_eq!(dropped(&a, &PathBuf::from(r"C:\a\x\deep"), m("c"), false), None);
        assert_eq!(dropped(&[], &to, m(""), false), None);
    }

    #[test]
    fn other_programs_only_lend_their_files() {
        let (a, to) = (vec![PathBuf::from(r"C:\shots\x.png")], PathBuf::from(r"C:\b"));
        assert_eq!(dropped(&a, &to, m(""), true), Some(Job::Copy(a.clone(), to.clone())));
        assert_eq!(dropped(&a, &to, m("s"), true), Some(Job::Move(a.clone(), to)));
        let same = PathBuf::from(r"c:\Shots\");
        assert_eq!((dropped(&a, &same, m(""), true), dropped(&a, &same, m("s"), true)), (None, None));
        assert!(matches!(dropped(&a, &same, m("c"), true), Some(Job::Copy(..))));
    }

    fn change(from: &str, to: &str, before: Before) -> Change {
        Change { from: from.into(), to: to.into(), bin: false, before }
    }

    #[test]
    fn taking_back() {
        let done = |changes| Done { changes, trouble: None };
        let one = done(vec![change("a", "b", Before::Nothing)]);
        assert_eq!(back(&Job::Rename("a".into(), "b".into()), &one), Some(Job::PutBack(vec![("b".into(), "a".into())])));
        assert_eq!(back(&Job::Copy(vec!["a".into()], "x".into()), &one), Some(Job::Recycle(vec!["b".into()])));
        assert_eq!(back(&Job::Erase(vec!["a".into()]), &one), None);
        assert_eq!(back(&Job::Move(vec![], "x".into()), &Done::default()), None);
        // Into a folder that was there, over a file, and with a new folder.
        let into = done(vec![change("f", "x/f", Before::Folder), change("f/a", "x/f/a", Before::File), change("f/b", "x/f/b", Before::Nothing), change("f/n", "x/f/n", Before::Nothing), change("f/n/c", "x/f/n/c", Before::Nothing)]);
        assert_eq!(back(&Job::Copy(vec!["f".into()], "x".into()), &into), Some(Job::Recycle(vec!["x/f/b".into(), "x/f/n".into()])));
        assert_eq!(told(&Job::Copy(vec![], "x".into()), &into, None).as_deref(), Some("Copied 1 item"));
        assert_eq!(back(&Job::Move(vec![], "x".into()), &done(vec![change("a", "x/a", Before::File)])), None);
    }

    #[test]
    fn only_what_is_true() {
        let said = |job: &Job, changes: Vec<Change>, undoing| told(job, &Done { changes, trouble: None }, undoing);
        let (undo, bin) = (Job::PutBack(vec![]), Job::Recycle(vec![]));
        assert_eq!(said(&undo, vec![], Some(0)).as_deref(), Some("Nothing was taken back"));
        assert_eq!(said(&undo, vec![change("a", "b", Before::Nothing)], Some(1)).as_deref(), Some("Taken back, except 1 item that replaced others"));
        let kept = Change { bin: true, ..change("a", "$R", Before::Nothing) };
        assert_eq!(said(&bin, vec![kept.clone(), change("b", "", Before::Nothing)], None).as_deref(), Some("1 item in the Recycle Bin, 1 deleted for good"));
        assert_eq!(said(&bin, vec![kept], None).as_deref(), Some("1 item in the Recycle Bin"));
        assert_eq!(said(&Job::Erase(vec!["a".into()]), vec![], None), None);
    }
}
