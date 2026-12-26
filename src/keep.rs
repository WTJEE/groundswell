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
    /// Waves of dust between the parts of the bar.
    pub dust: bool,
}

impl Default for Keep {
    fn default() -> Self {
        Self { pins: None, tasks: vec![], plans: vec![], win_key: true, dust: true }
    }
}

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("GROUNDSWELL_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Groundswell")))?;
    Some(base.join("groundswell.json"))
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
