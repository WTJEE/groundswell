//! Everything the window can do, and the keys for it.

use super::kinds::{self, items};
use super::store::{PICTURE, TEXT};
use super::{Ask, Files, Note, Tab, Word, plain};
use crate::app::{away, demo};
use crate::sys::act::{self, Done, Job};
use crate::sys::folder::{By, DIR};
use crate::sys::{ask, paste, thread};
use crate::ui::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open,
    OpenTab,
    OpenWith,
    Look,
    Copy,
    Cut,
    Paste,
    CopyPath,
    Rename,
    Delete,
    Erase,
    NewFolder,
    Undo,
    SelectAll,
    Pin(PathBuf),
    Unpin(PathBuf),
    Terminal,
    Properties,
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
    Grid(bool),
    Hidden,
    Sort(By),
    /// Larger or smaller.
    Text(i32),
    Picture(i32),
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
/// copies to another one, unless Ctrl or Shift says otherwise.
pub fn dropped(paths: &[PathBuf], to: &Path, m: Modifiers) -> Option<Job> {
    let first = paths.first()?;
    // Nothing fits into itself.
    if paths.iter().any(|p| to.starts_with(p)) {
        return None;
    }
    let copy = m.control || !m.shift && !same_drive(first, to);
    if !copy && paths.iter().all(|p| p.parent() == Some(to)) {
        return None;
    }
    Some(if copy { Job::Copy(paths.to_vec(), to.into()) } else { Job::Move(paths.to_vec(), to.into()) })
}

/// What takes back what was done.
fn back(job: &Job, done: &Done) -> Option<Job> {
    let made = || done.changes.iter().filter_map(|c| c.to.clone()).collect::<Vec<_>>();
    let undo = match job {
        Job::Copy(..) | Job::NewFolder(_) => Job::Recycle(made()),
        Job::Move(..) | Job::MoveEach(_) | Job::Rename(..) => Job::MoveEach(done.changes.iter().filter_map(|c| Some((c.to.clone()?, c.from.clone()))).collect()),
        Job::Recycle(_) => Job::Restore(done.changes.iter().filter_map(|c| c.bin.clone()).collect()),
        Job::Restore(_) | Job::Erase(_) => return None,
    };
    let something = match &undo {
        Job::Recycle(l) => !l.is_empty(),
        Job::MoveEach(l) => !l.is_empty(),
        Job::Restore(l) => !l.is_empty(),
        _ => false,
    };
    something.then_some(undo)
}

impl Files {
    /// Where new things go: the folder that is shown.
    fn here(&self) -> PathBuf {
        self.tab().path.clone()
    }

    fn one(&self) -> Option<PathBuf> {
        let t = self.tab();
        (t.picked.len() == 1).then(|| t.picked.iter().next().map(|i| t.folder.path(i as usize))).flatten()
    }

    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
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
            Act::Paste => {
                let (tx, to, id) = (self.tx.clone(), self.here(), self.tab().id);
                thread("paste", move || {
                    if let Some(files) = paste::get() {
                        _ = tx.send_blocking(Word::Paste(id, files, paste::number(), to));
                    }
                });
            }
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
                    self.work(Job::Recycle(paths), cx);
                }
            }
            Act::Erase => {
                let paths = paths();
                if !paths.is_empty() {
                    self.ask = Some(Ask { paths });
                    window.focus(&self.focus, cx);
                }
            }
            Act::NewFolder => self.work(Job::NewFolder(self.here()), cx),
            Act::Undo => match self.undo.pop() {
                Some(job) => self.run(job, true, cx),
                None => self.say("There is nothing to take back".into(), false, cx),
            },
            Act::SelectAll => {
                let t = self.tab_mut();
                let folder = t.folder.clone();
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
                self.outside("Terminal", cx, move |_| ask::terminal(to));
            }
            Act::OpenWith => {
                if let Some(p) = self.one() {
                    self.outside("Open with", cx, move |h| ask::open_with(h, p));
                }
            }
            Act::Properties => {
                let mut paths = paths();
                if paths.is_empty() {
                    paths.push(self.here());
                }
                self.outside("Properties", cx, move |h| ask::properties(h, paths));
            }
            Act::More => {
                let (mut paths, folder) = (paths(), self.here());
                if paths.is_empty() {
                    paths.push(folder.clone());
                }
                self.outside("The menu of Windows", cx, move |h| ask::menu(h, paths, folder));
            }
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
            Act::Find => self.find(window, cx),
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
            Act::Sort(by) => {
                let s = &mut self.store.sort;
                // Dates and sizes are more useful from the top.
                *s = if s.by == by { crate::sys::folder::Sort { by, down: !s.down } } else { crate::sys::folder::Sort { by, down: matches!(by, By::Date | By::Size) } };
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
    fn outside(&mut self, what: &str, cx: &mut Context<Self>, f: impl FnOnce(isize)) {
        if away() || demo() {
            return self.say(format!("{what} would open now"), false, cx);
        }
        f(self.window);
    }

    /// Opens what is selected: folders in here or in tabs, files with their programs.
    fn open(&mut self, tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.tab();
        let (folders, files): (Vec<u32>, Vec<u32>) = t.picked.iter().partition(|i| t.folder.items[*i as usize].is(DIR));
        let path = |i: &u32| t.folder.path(*i as usize);
        let (folders, files): (Vec<_>, Vec<_>) = (folders.iter().take(12).map(path).collect(), files.iter().take(12).map(path).collect());
        if let ([one], [], false) = (&folders[..], &files[..], tabs) {
            let one = one.clone();
            return self.go(one, None, window, cx);
        }
        folders.into_iter().for_each(|f| self.new_tab(f, false, window, cx));
        for f in files {
            let name = plain(&f);
            self.outside(&name, cx, move |_| ask::open(f));
        }
    }

    /// Does something to files that can be taken back later.
    pub fn work(&mut self, job: Job, cx: &mut Context<Self>) {
        self.run(job, false, cx);
    }

    pub fn run(&mut self, job: Job, undoing: bool, cx: &mut Context<Self>) {
        if demo() {
            return self.say("Nothing here is real, so nothing changes".into(), false, cx);
        }
        let (tx, id) = (self.tx.clone(), self.tab().id);
        let what = job.clone();
        act::start(job, self.window, away(), move |done| _ = tx.send_blocking(Word::Done(id, what, done, undoing)));
    }

    pub fn done(&mut self, id: u64, job: Job, done: Done, undoing: bool, window: &mut Window, cx: &mut Context<Self>) {
        crate::sys::places::refresh();
        let n = done.changes.len();
        let undo = if undoing { None } else { back(&job, &done) };
        let can_undo = undo.is_some();
        self.undo.extend(undo);
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
        let made: Vec<PathBuf> = done.changes.iter().filter_map(|c| c.to.clone()).collect();
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.wait = (!made.is_empty()).then(|| (made.clone(), matches!(job, Job::NewFolder(_)) && !undoing));
        }
        for t in &self.tabs {
            if let Some(r) = &t.reader {
                r.look_again();
            }
        }
        if let Some(why) = done.trouble {
            self.say(why, true, cx);
        } else {
            let what = match &job {
                _ if undoing => Some("Taken back".to_string()),
                Job::Copy(..) => Some(format!("Copied {}", items(n))),
                Job::Move(..) => Some(format!("Moved {}", items(n))),
                Job::Recycle(_) => Some(format!("{} in the Recycle Bin", items(n))),
                Job::Erase(p) => Some(format!("Deleted {}", items(p.len()))),
                _ => None,
            };
            if let Some(text) = what.filter(|_| n > 0 || matches!(job, Job::Erase(_)) || undoing) {
                self.note = Some(Note { text: text.into(), bad: false, undo: can_undo });
                self.note_goes(cx);
            }
        }
        self.settle(window, cx);
    }

    pub fn drop_into(&mut self, paths: &[PathBuf], to: &Path, m: Modifiers, cx: &mut Context<Self>) {
        if let Some(job) = dropped(paths, to, m) {
            self.work(job, cx);
        }
    }
}

impl Tab {
    /// The full paths of what is selected, in the order they are shown.
    pub fn paths(&self) -> Vec<PathBuf> {
        if self.picked.len() == 1 {
            return self.picked.iter().map(|i| self.folder.path(i as usize)).collect();
        }
        self.rows.shown.iter().filter(|i| self.picked.has(**i)).map(|i| self.folder.path(*i as usize)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, By, Done, Job, Modifiers, PathBuf, back, dropped, of_key};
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
        assert_ne!(Act::Sort(By::Name), Act::Sort(By::Size));
    }

    #[test]
    fn dropping_moves_or_copies() {
        let paths = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (a, to) = (paths(&[r"C:\a\x", r"C:\a\y"]), PathBuf::from(r"c:\b"));
        assert_eq!(dropped(&a, &to, m("")), Some(Job::Move(a.clone(), to.clone())));
        assert_eq!(dropped(&a, &to, m("c")), Some(Job::Copy(a.clone(), to.clone())));
        let far = PathBuf::from(r"D:\b");
        assert_eq!(dropped(&a, &far, m("")), Some(Job::Copy(a.clone(), far.clone())));
        assert_eq!(dropped(&a, &far, m("s")), Some(Job::Move(a.clone(), far)));
        // Back to where they are, or into themselves.
        assert_eq!(dropped(&a, &PathBuf::from(r"C:\a"), m("")), None);
        assert!(dropped(&a, &PathBuf::from(r"C:\a"), m("c")).is_some());
        assert_eq!(dropped(&a, &PathBuf::from(r"C:\a\x\deep"), m("c")), None);
        assert_eq!(dropped(&[], &to, m("")), None);
    }

    #[test]
    fn taking_back() {
        let change = |from: &str, to: &str| Change { from: from.into(), to: Some(to.into()), bin: None };
        let done = Done { changes: vec![change("a", "b")], trouble: None };
        assert_eq!(back(&Job::Rename("a".into(), "b".into()), &done), Some(Job::MoveEach(vec![("b".into(), "a".into())])));
        assert_eq!(back(&Job::Copy(vec!["a".into()], "x".into()), &done), Some(Job::Recycle(vec!["b".into()])));
        assert_eq!(back(&Job::Erase(vec!["a".into()]), &done), None);
        assert_eq!(back(&Job::Move(vec![], "x".into()), &Done::default()), None);
    }
}
