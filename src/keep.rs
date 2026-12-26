//! What Groundswell remembers: one readable file.

use crate::sys::apps::App;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub id: String,
    pub name: String,
    pub open: String,
}

impl From<App> for Pin {
    fn from(a: App) -> Self {
        Self { id: a.id, name: a.name, open: a.open }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Days since 1970.
    pub day: i64,
    /// Minutes since midnight.
    pub at: Option<u32>,
    pub text: String,
    #[serde(default)]
    pub told: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keep {
    /// None until the pins of the Windows taskbar were taken over.
    pub pins: Option<Vec<Pin>>,
    pub tasks: Vec<Task>,
    pub plans: Vec<Plan>,
    /// The Windows key opens the menu.
    pub win_key: bool,
    pub look: Look,
    pub shots: Shots,
}

/// Pictures of the screen, kept for a while.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shots {
    pub on: bool,
    /// How long our own copies are kept.
    pub hours: u32,
    /// How many minutes the newest one waits on the bar, 0 being until it is replaced.
    pub stay: u32,
    /// Those in the Screenshots folder count, too.
    pub folder: bool,
}

impl Default for Shots {
    fn default() -> Self {
        Self { on: true, hours: 24, stay: 5, folder: true }
    }
}

/// How the bar looks. Sizes are 0, 1 or 2.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub bar: u8,
    pub icons: u8,
    pub text: u8,
    /// Never, with music, or always.
    pub waves: u8,
    /// Programs beside the start button instead of in the middle.
    pub left: bool,
    /// Processor and memory.
    pub load: bool,
    pub song: bool,
    /// The small icons of programs in the background are unfolded.
    pub tray: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { bar: 1, icons: 1, text: 1, waves: 2, left: false, load: true, song: true, tray: false }
    }
}

impl Look {
    fn of(sizes: [f32; 3], n: u8) -> f32 {
        sizes[n.min(2) as usize]
    }

    /// Height of the bar in points.
    pub fn high(&self) -> f32 {
        Self::of([40., 48., 56.], self.bar)
    }

    /// Icons grow with the bar.
    pub fn icon(&self) -> f32 {
        (self.high() * Self::of([0.46, 0.54, 0.64], self.icons)).round()
    }

    pub fn text(&self) -> f32 {
        Self::of([1., 1.1, 1.22], self.text)
    }
}

impl Default for Keep {
    fn default() -> Self {
        Self { pins: None, tasks: vec![], plans: vec![], win_key: true, look: Look::default(), shots: Shots::default() }
    }
}

/// Where Groundswell and its programs keep their files.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("GROUNDSWELL_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Groundswell")))
}

/// Where pictures of the screen wait until they are thrown away. Too much to roam with a profile.
pub fn shots() -> Option<PathBuf> {
    let base = std::env::var_os("GROUNDSWELL_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Groundswell")))?;
    Some(base.join("Shots"))
}

fn file() -> Option<PathBuf> {
    Some(home()?.join("groundswell.json"))
}

impl Keep {
    pub fn load() -> Self {
        let Some(path) = file() else { return Self::default() };
        let Ok(text) = std::fs::read(&path) else { return Self::default() };
        serde_json::from_slice(&text).unwrap_or_else(|e| {
            // Whatever is in there may still be worth something to its owner.
            eprintln!("{}: {e}", path.display());
            _ = std::fs::rename(&path, path.with_extension("broken.json"));
            Self::default()
        })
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
