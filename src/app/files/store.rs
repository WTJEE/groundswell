//! What the window remembers, in a file beside the one of the bar.

use crate::keep;
use crate::sys::folder::{By, Sort};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub grid: bool,
    pub sort: Sort,
    pub hidden: bool,
    /// How much is in each folder.
    pub sizes: bool,
    pub pinned: Vec<PathBuf>,
    /// Width and height of the window in points.
    pub window: (f32, f32),
    /// In hundredths.
    pub text: u32,
    /// Width of a picture in the grid, in points.
    pub picture: f32,
    /// Widths of the columns for date, kind and size.
    pub columns: [f32; 3],
    pub side: f32,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            grid: false,
            sort: Sort { by: By::Name, down: false },
            hidden: false,
            sizes: true,
            pinned: vec![],
            window: (1080., 680.),
            text: 105,
            picture: 112.,
            columns: [160., 140., 84.],
            side: 204.,
        }
    }
}

/// What the text and the pictures may measure.
pub const TEXT: (u32, u32) = (85, 150);
pub const PICTURE: (f32, f32) = (72., 240.);

fn file() -> Option<PathBuf> {
    Some(keep::home()?.join("files.json"))
}

impl Store {
    pub fn load() -> Self {
        let read = file().and_then(|f| std::fs::read(f).ok()).and_then(|t| serde_json::from_slice::<Self>(&t).ok());
        read.unwrap_or_default().sane()
    }

    /// Somebody may have written anything into the file.
    fn sane(mut self) -> Self {
        let fit = |v: f32, low: f32, high: f32, usual: f32| if v.is_finite() { v.clamp(low, high) } else { usual };
        self.text = self.text.clamp(TEXT.0, TEXT.1);
        self.picture = fit(self.picture, PICTURE.0, PICTURE.1, 112.);
        self.window = (fit(self.window.0, 640., 8000., 1080.), fit(self.window.1, 420., 8000., 680.));
        self.columns = self.columns.map(|c| fit(c, 60., 400., 120.));
        self.side = fit(self.side, 140., 400., 204.);
        self
    }

    /// What another window wrote in the meantime, and on top of it only what was changed in
    /// this one since `base`.
    fn onto(&self, base: &Self, now: Self) -> Self {
        fn newer<T: Clone + PartialEq>(mine: &T, base: &T, now: T) -> T {
            if mine == base { now } else { mine.clone() }
        }
        let mut pinned = now.pinned;
        pinned.retain(|p| self.pinned.contains(p) || !base.pinned.contains(p));
        for p in &self.pinned {
            if !base.pinned.contains(p) && !pinned.contains(p) {
                pinned.push(p.clone());
            }
        }
        Self {
            grid: newer(&self.grid, &base.grid, now.grid),
            sort: newer(&self.sort, &base.sort, now.sort),
            hidden: newer(&self.hidden, &base.hidden, now.hidden),
            sizes: newer(&self.sizes, &base.sizes, now.sizes),
            pinned,
            window: newer(&self.window, &base.window, now.window),
            text: newer(&self.text, &base.text, now.text),
            picture: newer(&self.picture, &base.picture, now.picture),
            columns: newer(&self.columns, &base.columns, now.columns),
            side: newer(&self.side, &base.side, now.side),
        }
    }
}

/// Writes the settings. Several windows may be open, and none undoes what another one kept.
pub struct Keeper(Mutex<Store>);

impl Keeper {
    /// `read` is what this window began with.
    pub fn new(read: &Store) -> Self {
        Self(Mutex::new(read.clone()))
    }

    fn base(&self) -> MutexGuard<'_, Store> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hands out the pinned folders of all windows.
    pub fn save(&self, mine: &Store) -> Vec<PathBuf> {
        let mut base = self.base();
        if *mine == *base {
            return mine.pinned.clone();
        }
        let all = mine.onto(&base, Store::load());
        all.write();
        *base = mine.clone();
        all.pinned
    }

    /// The window shows these from now on.
    pub fn pinned(&self, all: &[PathBuf]) {
        self.base().pinned = all.to_vec();
    }
}

impl Store {
    fn write(&self) {
        let Some(path) = file() else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // A power cut leaves either the old file or the new one.
            let new = path.with_extension(format!("{}.new", std::process::id()));
            std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(new, &path)
        };
        if let Err(e) = write() {
            eprintln!("{}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Store;

    #[test]
    fn a_strange_file_does_no_harm() {
        let s: Store = serde_json::from_str(r#"{"text": 9000, "picture": 1.0, "columns": [1, 2, 9999], "unknown": 1}"#).unwrap();
        let s = s.sane();
        assert_eq!((s.text, s.picture, s.columns), (150, 72., [60., 60., 400.]));
    }

    #[test]
    fn two_windows_keep_what_each_changed() {
        let pins = |l: &[&str]| l.iter().map(std::path::PathBuf::from).collect::<Vec<_>>();
        let base = Store { pinned: pins(&["a", "b"]), ..Default::default() };
        let one = Store { pinned: pins(&["b", "one"]), text: 120, ..base.clone() };
        let two = Store { pinned: pins(&["a", "b", "two"]), grid: true, ..base.clone() };
        let file = two.onto(&base, one.onto(&base, base.clone()));
        assert_eq!((file.pinned.clone(), file.text, file.grid), (pins(&["b", "one", "two"]), 120, true));
        // A window that changed nothing changes nothing.
        assert_eq!(base.onto(&base, file.clone()), file);
    }
}
