//! What Groundswell remembers: one readable file.

pub use crate::looks::Look;
use crate::sys::{apps::App, thread};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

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
    /// Our Files stand in for the Explorer: with the Windows key and E, its icon, and folders.
    pub win_e: bool,
    /// Our Tasks stand in for the Task Manager: with Ctrl, Shift and Escape, and its icon.
    pub win_t: bool,
    /// Alt+Tab opens our switcher.
    pub alt_tab: bool,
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

impl Default for Keep {
    fn default() -> Self {
        Self { pins: None, tasks: vec![], plans: vec![], win_key: true, win_e: true, win_t: true, alt_tab: true, look: Look::default(), shots: Shots::default() }
    }
}

/// Where Groundswell and its programs keep their files.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("GROUNDSWELL_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Groundswell")))
}

/// For what is too much to roam with a profile.
pub fn local() -> Option<PathBuf> {
    std::env::var_os("GROUNDSWELL_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Groundswell")))
}

/// Where pictures of the screen wait until they are thrown away.
pub fn shots() -> Option<PathBuf> {
    Some(local()?.join("Shots"))
}

fn file() -> Option<PathBuf> {
    Some(home()?.join("groundswell.json"))
}

/// The settings are there but could not be read. They are not written over.
static UNREAD: AtomicBool = AtomicBool::new(false);

impl Keep {
    pub fn load() -> Self {
        let Some(path) = file() else { return Self::default() };
        let mut tries = 0;
        let text = loop {
            match std::fs::read(&path) {
                Ok(text) => break text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
                // Right after the start of Windows a virus scanner may hold it for a moment.
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(150));
                }
                Err(e) => {
                    eprintln!("{}: {e}", path.display());
                    UNREAD.store(true, SeqCst);
                    return Self::default();
                }
            }
        };
        serde_json::from_slice(&text).unwrap_or_else(|e| {
            // Whatever is in there may still be worth something to its owner.
            eprintln!("{}: {e}", path.display());
            _ = std::fs::rename(&path, path.with_extension("broken.json"));
            Self::default()
        })
    }

    /// Hands the file to a thread of its own, because a disk can take its time.
    pub fn save(&self) {
        _ = writer().send(Job::Write(Box::new(self.clone())));
    }

    /// Waits until everything is written. For the end of the program.
    pub fn finish() {
        let (tx, rx) = mpsc::channel();
        if writer().send(Job::Tell(tx)).is_ok() {
            _ = rx.recv_timeout(Duration::from_secs(3));
        }
    }

    fn write(&self) {
        if UNREAD.load(SeqCst) {
            return;
        }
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

enum Job {
    Write(Box<Keep>),
    Tell(mpsc::Sender<()>),
}

/// The one thread that writes, so that an older state never replaces a newer one.
fn writer() -> &'static mpsc::Sender<Job> {
    static WRITER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread("keep", move || {
            while let Ok(first) = rx.recv() {
                let (mut last, mut waiting) = (None, vec![]);
                // Of all that piled up only the latest counts.
                for job in std::iter::once(first).chain(rx.try_iter()) {
                    match job {
                        Job::Write(k) => last = Some(k),
                        Job::Tell(t) => waiting.push(t),
                    }
                }
                if let Some(k) = last {
                    k.write();
                }
                waiting.into_iter().for_each(|t| _ = t.send(()));
            }
        });
        tx
    })
}

#[cfg(test)]
mod tests {
    use super::{Keep, Look};

    #[test]
    fn a_file_from_before_keeps_everything() {
        let old = r#"{"pins":[{"id":"a","name":"A","open":"a.exe"}],"tasks":[{"text":"x"}],"plans":[],"win_key":false,"look":{"bar":2,"icons":0,"text":1,"waves":1,"left":true,"load":false,"song":true,"tray":true}}"#;
        let k: Keep = serde_json::from_str(old).unwrap();
        assert!(!k.win_key && k.pins.as_ref().unwrap().len() == 1 && k.tasks.len() == 1);
        assert!(k.look.left && !k.look.load && k.look.tray && k.look.waves == 1 && k.look.high() == 56.);
        // And once more in its new form.
        assert_eq!(serde_json::from_slice::<Keep>(&serde_json::to_vec(&k).unwrap()).unwrap(), k);
    }

    #[test]
    fn a_broken_look_costs_nothing_else() {
        for look in ["7", "null", "[]", r#""big""#, r#"{"size":5}"#, r#"{"bar":"x","waves":-1}"#] {
            let k: Keep = serde_json::from_str(&format!(r#"{{"win_key":false,"look":{look}}}"#)).unwrap();
            assert!(!k.win_key && k.look == Look::default(), "{look}");
        }
    }
}
