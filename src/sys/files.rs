//! Finds files by name.
//!
//! The names of all drives are asked first, see `find`. Until those were collected, the ones at
//! home are read from the disk when the first question comes, and forgotten when no more follow.

use super::{Event, Tx, find, thread};
use rayon::prelude::*;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    pub path: String,
}

/// Percent-encodes everything but plain letters and digits.
pub fn encoded(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// How well a name answers what was typed, 0 being best: it starts with it, one of its words
/// does, it contains it, or at least its letters in this order.
pub fn rank(name: &str, typed: &str) -> Option<u8> {
    let (name, typed) = (name.to_lowercase(), typed.trim().to_lowercase());
    if name.starts_with(&typed) {
        return Some(0);
    }
    if let Some(first) = name.find(&typed) {
        let word = std::iter::once(first).chain(name.match_indices(&typed).map(|m| m.0)).any(|i| !name[..i].ends_with(char::is_alphanumeric));
        return Some(if word { 1 } else { 2 });
    }
    let mut letters = name.chars();
    typed.chars().filter(|c| !c.is_whitespace()).all(|c| letters.any(|l| l == c)).then_some(3)
}

/// More names than this are not worth their memory.
const MOST: usize = 250_000;

/// Names by folder.
struct Names {
    folders: Vec<PathBuf>,
    files: Vec<(u32, OsString)>,
}

/// The home folder, and the usual ones that were moved elsewhere.
fn roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("USERPROFILE").map(PathBuf::from).into_iter().collect();
    for id in [&FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos] {
        let path = unsafe {
            SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                PathBuf::from(s)
            })
        };
        if let Some(p) = path.filter(|p| !out.iter().any(|o| p.starts_with(o))) {
            out.push(p);
        }
    }
    out
}

/// The folders and the files in a folder, without what programs keep for themselves.
fn look(folder: &Path) -> (Vec<PathBuf>, Vec<OsString>) {
    let (mut folders, mut files) = (vec![], vec![]);
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = f.file_type() else { continue };
        let name = f.file_name();
        if name.as_encoded_bytes().starts_with(b".") || kind.is_symlink() {
            continue;
        }
        if !kind.is_dir() {
            files.push(name);
        } else if !["AppData", "node_modules", "target", "site-packages", "__pycache__"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
            folders.push(f.path());
        }
    }
    (folders, files)
}

impl Names {
    fn read() -> Self {
        let mut all = Self { folders: roots(), files: vec![] };
        let mut next = 0;
        // Outwards from home, so that what lies near is there even if it gets too much.
        while next < all.folders.len() && all.files.len() < MOST {
            let to = all.folders.len().min(next + 512);
            let found: Vec<_> = all.folders[next..to].par_iter().map(|f| look(f)).collect();
            for (i, (folders, files)) in found.into_iter().enumerate() {
                all.folders.extend(folders);
                all.files.extend(files.into_iter().map(|f| ((next + i) as u32, f)));
            }
            next = to;
        }
        all
    }

    fn find(&self, typed: &str, most: usize) -> Vec<Hit> {
        let mut found: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, (_, name))| {
                let name = name.to_string_lossy();
                Some((rank(&name, typed).filter(|r| *r < 3)?, name.len(), i))
            })
            .collect();
        found.sort_unstable();
        let hit = |i: usize| {
            let (folder, name) = &self.files[i];
            Hit { name: name.to_string_lossy().into(), path: self.folders[*folder as usize].join(name).to_string_lossy().into() }
        };
        // One may have been deleted since.
        found.into_iter().map(|f| hit(f.2)).filter(|h| Path::new(&h.path).exists()).take(most).collect()
    }
}

/// How many files the menu shows.
const SHOWN: usize = 6;

/// The best finds on all drives.
fn everywhere(f: &find::Finder, typed: &str) -> Vec<Hit> {
    let found = f.find(typed, None, false, 5_000, &Default::default());
    let mut names: HashMap<String, usize> = HashMap::new();
    // Programs are above already, so their links are left out. Others may have been deleted.
    let all = (0..found.items.len()).filter(|i| !matches!(found.ext(*i), "lnk" | "url")).map(|i| (found.name(i).into_owned(), found.path(i)));
    // Hundreds may be called the same, and two of a kind say enough.
    let some = all.filter(|(n, _)| {
        let seen = names.entry(n.to_lowercase()).or_default();
        *seen += 1;
        *seen < 3
    });
    some.filter(|(_, p)| p.symlink_metadata().is_ok()).take(SHOWN).map(|(name, p)| Hit { name, path: p.to_string_lossy().into_owned() }).collect()
}

/// Answers the latest question only.
pub fn start(tx: Tx) -> mpsc::Sender<(u64, String)> {
    const FRESH: Duration = Duration::from_secs(180);
    let (send, asked) = mpsc::channel::<(u64, String)>();
    thread("files", move || {
        let mut names: Option<(Names, Instant)> = None;
        let mut all: Option<find::Finder> = None;
        loop {
            let first = if names.is_some() || all.is_some() { asked.recv_timeout(FRESH) } else { asked.recv().map_err(Into::into) };
            let mut q = match first {
                Ok(q) => q,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    (names, all) = (None, None);
                    continue;
                }
                Err(_) => return,
            };
            while let Ok(next) = asked.try_recv() {
                q = next;
            }
            // One letter fits everything.
            if q.1.trim().chars().count() < 2 {
                if tx.send_blocking(Event::Files(q.0, vec![])).is_err() {
                    return;
                }
                continue;
            }
            if all.is_none() {
                all = find::Finder::open();
                if all.is_none() {
                    find::start(true);
                }
            }
            if let Some(f) = all.as_mut() {
                // What was known before is told at once, and what is new a moment later.
                let first = everywhere(f, &q.1);
                if tx.send_blocking(Event::Files(q.0, first.clone())).is_err() {
                    return;
                }
                if f.refresh() {
                    let now = everywhere(f, &q.1);
                    if now != first && tx.send_blocking(Event::Files(q.0, now)).is_err() {
                        return;
                    }
                }
                continue;
            }
            // Typing goes on for a moment.
            std::thread::sleep(Duration::from_millis(60));
            while let Ok(next) = asked.try_recv() {
                q = next;
            }
            let mut hits = vec![];
            if q.1.trim().chars().count() > 1 {
                if names.as_ref().is_none_or(|n| n.1.elapsed() > FRESH) {
                    names = Some((Names::read(), Instant::now()));
                }
                // More was typed while the disk was read.
                while let Ok(next) = asked.try_recv() {
                    q = next;
                }
                hits = names.as_ref().map(|n| n.0.find(&q.1, SHOWN)).unwrap_or_default();
            }
            if tx.send_blocking(Event::Files(q.0, hits)).is_err() {
                return;
            }
        }
    });
    send
}

/// Files that were opened lately, the last one first.
pub fn recent(most: usize) -> Vec<Hit> {
    let Some(base) = std::env::var_os("APPDATA") else { return vec![] };
    let mut all: Vec<_> = std::fs::read_dir(std::path::Path::new(&base).join("Microsoft/Windows/Recent"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let p = f.path();
            let name = p.file_stem()?.to_string_lossy().to_string();
            // Folders and web pages end up here, too.
            (p.extension()? == "lnk" && name.rsplit_once('.').is_some_and(|(_, e)| (2..=5).contains(&e.len()) && !e.contains(' '))).then_some(())?;
            Some((f.metadata().ok()?.modified().ok()?, Hit { name, path: p.to_string_lossy().replace('/', "\\") }))
        })
        .collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all.into_iter().take(most).map(|a| a.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn better_matches_come_first() {
        let ranks = ["Paint", "MS Paint", "Repainter", "Print Adjust Tool", "Notes"].map(|n| rank(n, "pai"));
        assert_eq!(ranks, [Some(0), Some(1), Some(2), None, None]);
        assert_eq!(rank("Visual Studio Code", "vsc"), Some(3));
        assert_eq!(rank("Łódź.txt", "łó"), Some(0));
    }

    #[test]
    fn addresses_are_encoded() {
        assert_eq!(encoded("a b&ł"), "a%20b%26%C5%82");
    }

    #[test]
    #[ignore = "reads the names of all files at home"]
    fn finding_is_quick() {
        let t = Instant::now();
        let names = Names::read();
        println!("{} files in {} folders, {:?}", names.files.len(), names.folders.len(), t.elapsed());
        for q in ["readme", "img", "a"] {
            let t = Instant::now();
            println!("{} found, {:?}", names.find(q, 5).len(), t.elapsed());
        }
    }
}
