//! Icons and thumbnails for what is on the screen right now, and for nothing else.

use super::icons::{self, Icon, Sizes};
use super::{Pixels, com_shell, thread};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Whose picture it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Whose {
    /// All files with this ending.
    Kind(Box<str>),
    /// A program or a link, which has an icon of its own.
    Own(PathBuf),
    /// A thumbnail this large, of the file as it was at that time.
    Inside(PathBuf, u64, u32),
}

pub enum Picture {
    Icon(Icon),
    Inside(Pixels),
    /// There is none.
    Nothing,
}

#[derive(Default)]
struct List {
    wanted: Vec<Whose>,
    at_work: Vec<Whose>,
    closed: bool,
}

/// The list of wishes that some threads work on.
pub struct Painter {
    list: Arc<(Mutex<List>, Condvar)>,
}

fn open(l: &Mutex<List>) -> MutexGuard<'_, List> {
    l.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for Painter {
    fn drop(&mut self) {
        open(&self.list.0).closed = true;
        self.list.1.notify_all();
    }
}

impl Painter {
    pub fn start(sizes: Sizes, tell: impl Fn(Whose, Picture) -> bool + Clone + Send + 'static) -> Self {
        let list = Arc::new((Mutex::new(List::default()), Condvar::new()));
        for _ in 0..3 {
            let (list, tell) = (list.clone(), tell.clone());
            thread("pictures", move || {
                com_shell();
                let (list, more) = &*list;
                let mut l = open(list);
                loop {
                    if l.closed {
                        return;
                    }
                    let Some(next) = l.wanted.pop() else {
                        l = more.wait(l).unwrap_or_else(|e| e.into_inner());
                        continue;
                    };
                    l.at_work.push(next.clone());
                    drop(l);
                    let made = match &next {
                        Whose::Kind(ext) => icons::of_kind(ext, sizes).map(Picture::Icon),
                        Whose::Own(path) => icons::load(&path.to_string_lossy(), sizes).map(Picture::Icon),
                        Whose::Inside(path, _, side) => icons::thumbnail(&path.to_string_lossy(), *side).map(Picture::Inside),
                    };
                    let there = tell(next.clone(), made.unwrap_or(Picture::Nothing));
                    l = open(list);
                    l.at_work.retain(|w| *w != next);
                    if !there {
                        return;
                    }
                }
            });
        }
        Self { list }
    }

    /// Everything that is needed now, the most urgent first. What was asked for before and has
    /// not begun is forgotten, for example because it was scrolled away.
    pub fn want(&self, mut all: Vec<Whose>) {
        let mut l = open(&self.list.0);
        if all.is_empty() && l.wanted.is_empty() {
            return;
        }
        all.retain(|w| !l.at_work.contains(w));
        all.reverse();
        l.wanted = all;
        self.list.1.notify_all();
    }
}
