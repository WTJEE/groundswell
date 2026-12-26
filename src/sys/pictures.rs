//! Icons and thumbnails for what is on the screen right now, and for nothing else.

use super::folder::odd;
use super::icons::{self, Icon, Sizes};
use super::{Pixels, com_shell, thread};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a file has to be in view before its thumbnail is made. What only flies past while
/// somebody scrolls is not worth the work.
const REST: Duration = Duration::from_millis(80);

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
    /// The most urgent last, and since when it is wanted.
    wanted: Vec<(Whose, Instant)>,
    at_work: Vec<Whose>,
    closed: bool,
}

impl List {
    /// The next thing to do, or how long it is until there is one.
    fn next(&mut self, now: Instant) -> Result<Whose, Option<Duration>> {
        let left = |(w, since): &(Whose, Instant)| if matches!(w, Whose::Inside(..)) { REST.saturating_sub(now.saturating_duration_since(*since)) } else { Duration::ZERO };
        match self.wanted.iter().rposition(|w| left(w).is_zero()) {
            Some(i) => Ok(self.wanted.remove(i).0),
            None => Err(self.wanted.iter().map(left).min()),
        }
    }

    fn want(&mut self, all: Vec<Whose>, now: Instant) {
        let mut before: HashMap<Whose, Instant> = std::mem::take(&mut self.wanted).into_iter().collect();
        self.wanted = all.into_iter().rev().filter(|w| !self.at_work.contains(w)).map(|w| before.remove_entry(&w).unwrap_or((w, now))).collect();
    }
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
                    let next = match l.next(Instant::now()) {
                        Ok(next) => next,
                        Err(None) => {
                            l = more.wait(l).unwrap_or_else(|e| e.into_inner());
                            continue;
                        }
                        Err(Some(left)) => {
                            l = more.wait_timeout(l, left).unwrap_or_else(|e| e.into_inner()).0;
                            continue;
                        }
                    };
                    l.at_work.push(next.clone());
                    drop(l);
                    let made = match &next {
                        // It would be the picture of another file.
                        Whose::Own(path) | Whose::Inside(path, ..) if odd(path) => None,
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
    pub fn want(&self, all: Vec<Whose>) {
        let mut l = open(&self.list.0);
        if all.is_empty() && l.wanted.is_empty() {
            return;
        }
        l.want(all, Instant::now());
        self.list.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::{List, REST, Whose};
    use std::time::{Duration, Instant};

    #[test]
    fn what_flies_past_is_left_alone() {
        let (file, kind) = (|n: &str| Whose::Inside(n.into(), 0, 64), Whose::Kind("txt".into()));
        let (mut l, t) = (List::default(), Instant::now());
        l.want(vec![kind.clone(), file("a"), file("b")], t);
        // Icons at once, thumbnails after a rest.
        assert_eq!(l.next(t), Ok(kind));
        assert_eq!(l.next(t), Err(Some(REST)));
        let later = t + Duration::from_millis(50);
        l.want(vec![file("b"), file("c")], later);
        assert_eq!(l.next(t + REST), Ok(file("b")));
        assert_eq!(l.next(t + REST), Err(Some(Duration::from_millis(50))));
        assert_eq!(l.next(later + REST), Ok(file("c")));
        assert_eq!(l.next(later + REST), Err(None));
    }
}
