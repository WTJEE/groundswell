//! What the window remembers, in a file beside the one of the bar.

use crate::keep;
use crate::sys::folder::{By, Sort};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub grid: bool,
    pub sort: Sort,
    pub hidden: bool,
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

    pub fn save(&self) {
        let Some(path) = file() else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // A power cut leaves either the old file or the new one.
            let new = path.with_extension("new");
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
}
