//! Everything Groundswell asks of Windows. Each part runs on a thread of its own and
//! reports what changed; the interface never waits for any of them.

pub mod act;
pub mod apps;
pub mod ask;
pub mod audio;
pub mod bin;
pub mod boot;
pub mod clip;
pub mod desk;
pub mod dib;
pub mod disk;
pub mod doors;
pub mod drag;
pub mod files;
pub mod filter;
pub mod find;
pub mod folder;
pub mod icons;
pub mod inside;
pub mod keys;
pub mod load;
pub mod mail;
pub mod media;
pub mod paste;
pub mod pictures;
pub mod places;
pub mod procs;
pub mod safe;
pub mod shots;
pub mod space;
pub mod stats;
pub mod sweep;
pub mod tab;
pub mod tray;
pub mod weigh;

use std::sync::Arc;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::PCWSTR;

/// What the threads tell the interface.
pub enum Event {
    Windows(apps::Desktop),
    Apps(Vec<apps::App>),
    /// For whom, made for which sizes, and the pictures.
    Icon(String, icons::Sizes, icons::Icon),
    Level(f32),
    Sound(audio::Sound),
    Media(Option<media::Media>),
    Stats(stats::Stats),
    Tray(Vec<tray::Item>),
    Settings(desk::Settings),
    Copied(String),
    Shots(shots::News),
    Files(u64, Vec<files::Hit>),
    /// The Windows key was pressed alone.
    Start,
    /// The Windows key was pressed with E.
    Explore,
    /// Ctrl, Shift and Escape were pressed.
    Tasks,
    /// Alt+Tab: which message this is, what to do, and when the key was pressed.
    Turn(u32, crate::turns::Turn, std::time::Instant),
    /// The colour below the pointer, and whether it was chosen.
    Colour(Option<([u8; 3], bool)>),
}

pub type Tx = async_channel::Sender<Event>;

/// A string as Windows wants it.
pub struct Wide(Vec<u16>);

impl Wide {
    pub fn ptr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}

pub fn wide(s: &str) -> Wide {
    Wide(s.encode_utf16().chain([0]).collect())
}

pub fn thread(name: &str, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().name(name.into()).spawn(f).map(drop).unwrap_or_else(|e| eprintln!("{name}: {e}"));
}

/// For threads that show or ask the shell for something.
pub fn com_shell() {
    unsafe { _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

pub fn com() {
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Straight blue, green, red and alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub bgra: Arc<Vec<u8>>,
}
