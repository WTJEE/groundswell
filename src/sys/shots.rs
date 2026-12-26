//! Pictures of the screen: notices them, keeps them for a while, and throws them away.
//!
//! They come from the clipboard, or as a file in the Screenshots folder, or both ways at once.
//! One thread does all of it, and sleeps until Windows or the interface wakes it.

use super::dib::{self, Picture};
use super::{Event, Pixels, Tx, clip, com_shell, drag, thread, wide};
use crate::keep::Shots as Conf;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::io::{self, BufWriter};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HSTRING};

/// Size of a picture in the panel, in points.
pub const TILE: (f32, f32) = (138., 86.);
/// More than this are neither shown nor kept.
const MOST: usize = 100;
const MOST_BYTES: u64 = 600 << 20;
/// Pictures for the panel that are kept ready, so that it opens with something in it.
const READY: usize = 12;
/// The same picture arrives both ways within this time.
const TWINS: Duration = Duration::from_secs(20);
/// A copy that was replaced by the owner's file stays this long, in case it is being dragged.
const LATER: Duration = Duration::from_secs(120);

/// One picture of the screen, without the picture itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub id: u64,
    pub path: PathBuf,
    /// Made by Groundswell, so it goes by itself. All others belong to the owner.
    pub own: bool,
    pub at: SystemTime,
    /// The same in local time: year, month, day, hour, minute, second.
    pub when: [u32; 6],
    pub size: (u32, u32),
    pub bytes: u64,
}

/// What a program put on the clipboard.
pub enum Raw {
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

pub enum Do {
    Taken(Raw),
    Conf(Conf),
    /// Looks whether the files are still there.
    Look,
    /// Pictures for the panel, and one that fits into this many pixels.
    Tiles(Vec<u64>),
    Large(u64, u32, u32),
    /// Nobody looks any more.
    Enough,
    Copy(u64),
    Folder(u64),
    Save(u64),
    Delete(u64),
    /// Deletes all that are not the owner's.
    Clear,
}

/// What happened, for the interface.
pub enum News {
    /// All there are, the newest first.
    All(Vec<Shot>),
    /// One was just taken. Its picture is made for the bar.
    New(u64, Pixels),
    Tile(u64, Pixels),
    Large(u64, Pixels),
    Said(&'static str, String),
}

static ON: AtomicBool = AtomicBool::new(false);

/// Whether anyone wants pictures at all.
pub fn on() -> bool {
    ON.load(Relaxed)
}

struct Wake(isize);

impl Drop for Wake {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(HANDLE(self.0 as *mut c_void)) };
    }
}

/// Asks the thread for something and wakes it.
#[derive(Clone)]
pub struct Ask {
    tx: mpsc::Sender<Do>,
    wake: Option<Arc<Wake>>,
    small: Arc<AtomicU32>,
}

impl Ask {
    /// Nobody listens. For the demo.
    pub fn deaf() -> Self {
        Self { tx: mpsc::channel().0, wake: None, small: Default::default() }
    }

    pub fn send(&self, what: Do) {
        if self.tx.send(what).is_ok()
            && let Some(w) = &self.wake
        {
            unsafe { _ = SetEvent(HANDLE(w.0 as *mut c_void)) };
        }
    }

    /// How many pixels a picture on the bar has from now on.
    pub fn small(&self, w: u32, h: u32) {
        self.small.store(w << 16 | h & 0xFFFF, Relaxed);
    }
}

pub fn start(tx: Tx, conf: Conf, scale: f32) -> Ask {
    start_in(tx, conf, scale, crate::keep::shots(), folders())
}

pub(super) fn start_in(tx: Tx, conf: Conf, scale: f32, dir: Option<PathBuf>, folders: Vec<PathBuf>) -> Ask {
    let Ok(event) = (unsafe { CreateEventW(None, false, true, None) }) else { return Ask::deaf() };
    let (ask, asked) = mpsc::channel();
    let wake = Arc::new(Wake(event.0 as isize));
    let small = Arc::new(AtomicU32::new(48 << 16 | 30));
    let out = Ask { tx: ask, wake: Some(wake.clone()), small: small.clone() };
    ON.store(conf.on, Relaxed);
    thread("shots", move || {
        com_shell();
        let mut k = Keeper { tx, conf, dir, folders, scale, small, all: vec![], next: 1, tiles: HashMap::new(), watch: vec![], seen: vec![], coming: vec![], later: vec![], wanted: VecDeque::new(), large: None, clean: Instant::now() };
        k.run(asked, HANDLE(wake.0 as *mut c_void));
    });
    out
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Where Windows and the Snipping Tool save them.
fn folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = known(&FOLDERID_Screenshots).into_iter().collect();
    if let Some(p) = known(&FOLDERID_Pictures).map(|p| p.join("Screenshots"))
        && !out.iter().any(|o| o.as_os_str().eq_ignore_ascii_case(&p))
    {
        out.push(p);
    }
    out
}

/// "Screenshot 2026-05-14 16-29-07.png", with a number if there were several in a second.
fn name(when: [u32; 6], again: u32) -> String {
    let [y, mo, d, h, mi, s] = when;
    let again = if again > 1 { format!(" ({again})") } else { String::new() };
    format!("Screenshot {y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}{again}.png")
}

/// The time in a name of ours. Every other name is none of our business.
fn ours(file: &str) -> Option<[u32; 6]> {
    let rest = file.strip_prefix("Screenshot ")?.strip_suffix(".png")?;
    let (time, again) = rest.split_once(" (").map_or((rest, 1), |(t, n)| (t, n.strip_suffix(')').and_then(|n| n.parse().ok()).unwrap_or(0)));
    let mut parts = time.split(['-', ' ']).map(|p| p.parse::<u32>().unwrap_or(0));
    let when: [u32; 6] = std::array::from_fn(|_| parts.next().unwrap_or(0));
    (name(when, again) == file).then_some(when)
}

/// A file on its way has this at its end.
const PART: &str = ".part";

/// Deletes what is too old or too much. Only files in this folder that have a name of ours, no
/// links, and nothing in folders below. Says how long the next one still has.
fn clean(dir: &Path, keep: Duration, most: usize, most_bytes: u64, now: SystemTime) -> Option<Duration> {
    // A link in place of the folder could lead anywhere.
    if !fs::symlink_metadata(dir).ok()?.file_type().is_dir() {
        return None;
    }
    let mut files = vec![];
    for f in fs::read_dir(dir).ok()?.flatten() {
        let (Ok(about), file) = (f.metadata(), f.file_name().to_string_lossy().into_owned()) else { continue };
        let part = file.ends_with(PART);
        if about.file_type().is_file() && ours(file.trim_end_matches(PART)).is_some() {
            let age = about.modified().ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default();
            if part && age > Duration::from_secs(600) {
                _ = fs::remove_file(f.path());
            } else if !part {
                files.push((age, about.len(), f.path()));
            }
        }
    }
    files.sort();
    let (mut n, mut bytes, mut next) = (0, 0, None);
    for (age, len, path) in files {
        (n, bytes) = (n + 1, bytes + len);
        if age >= keep || n > most || n > 1 && bytes > most_bytes {
            _ = fs::remove_file(path);
        } else {
            next = Some(keep - age);
        }
    }
    next
}

/// A picture that may still come the other way, too.
struct Seen {
    id: u64,
    at: Instant,
    clip: bool,
    size: (u32, u32),
    print: Vec<u8>,
    /// Both ways are used up.
    done: bool,
}

/// Finds the same picture that came before, by the other way, or twice by the same.
fn twin(seen: &mut Vec<Seen>, new: &Seen) -> Option<u64> {
    seen.retain(|s| new.at.duration_since(s.at) < TWINS);
    let same = |s: &Seen| s.size == new.size && s.print.len() == new.print.len() && s.print.iter().zip(&new.print).all(|(a, b)| a.abs_diff(*b) <= 2);
    // Some programs copy twice in a row.
    if new.clip && let Some(s) = seen.iter().rev().find(|s| s.clip && new.at.duration_since(s.at) < Duration::from_millis(1500) && same(s)) {
        return Some(s.id);
    }
    let s = seen.iter_mut().find(|s| s.clip != new.clip && !s.done && same(s))?;
    s.done = true;
    Some(s.id)
}

fn local(t: SystemTime) -> [u32; 6] {
    let ticks = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos() / 100 + 116_444_736_000_000_000;
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 }, &mut utc);
        _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut here);
    }
    [here.wYear, here.wMonth, here.wDay, here.wHour, here.wMinute, here.wSecond].map(u32::from)
}

/// A PNG or JPEG file that is really here, not one that a cloud would have to fetch first.
fn picture_file(path: &Path, about: &fs::Metadata) -> bool {
    let kind = path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    kind && about.file_type().is_file() && about.file_attributes() & (FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_HIDDEN.0) == 0
}

fn read(path: &Path) -> Option<(Vec<u8>, Picture)> {
    let bytes = fs::read(path).ok()?;
    let p = dib::from_file(&bytes)?;
    Some((bytes, p))
}

/// Tells when a folder gets a new file or loses one, without anyone asking again and again.
struct Watch {
    dir: PathBuf,
    folder: HANDLE,
    event: HANDLE,
    over: Box<OVERLAPPED>,
    buffer: Box<[u32; 2048]>,
}

impl Watch {
    fn new(dir: &Path) -> Option<Self> {
        unsafe {
            // Others may still rename or delete the folder.
            let folder = CreateFileW(&HSTRING::from(dir), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None).ok()?;
            let Ok(event) = CreateEventW(None, true, false, None) else {
                _ = CloseHandle(folder);
                return None;
            };
            let mut w = Self { dir: dir.into(), folder, event, over: Box::default(), buffer: Box::new([0; 2048]) };
            w.arm().then_some(w)
        }
    }

    fn arm(&mut self) -> bool {
        *self.over = OVERLAPPED { hEvent: self.event, ..Default::default() };
        let size = size_of_val(&*self.buffer) as u32;
        unsafe { ReadDirectoryChangesW(self.folder, self.buffer.as_mut_ptr() as *mut c_void, size, false, FILE_NOTIFY_CHANGE_FILE_NAME, None, Some(&mut *self.over), None).is_ok() }
    }

    /// The files that came, and whether some went. None once the folder is gone.
    fn news(&mut self) -> Option<(Vec<PathBuf>, bool)> {
        let mut n = 0;
        match unsafe { GetOverlappedResult(self.folder, &*self.over, &mut n, false) } {
            Err(e) if e.code() == ERROR_IO_INCOMPLETE.to_hresult() => return Some((vec![], false)),
            Err(_) => return None,
            Ok(()) => {}
        }
        // Too much at once, so Windows kept nothing of it: look for yourself.
        let (mut came, mut went, mut at) = (vec![], n == 0, 0usize);
        let words = &self.buffer[..(n as usize).div_ceil(4).min(self.buffer.len())];
        while let Some([next, action, len]) = words.get(at..at + 3) {
            let name = words[at + 3..].iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).take(*len as usize / 2).collect::<Vec<_>>();
            match FILE_ACTION(*action) {
                FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME => came.push(self.dir.join(String::from_utf16_lossy(&name))),
                _ => went = true,
            }
            if *next == 0 {
                break;
            }
            at += *next as usize / 4;
        }
        self.arm().then_some((came, went))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            // Windows writes into the buffer until it says that it stopped.
            if CancelIoEx(self.folder, Some(&*self.over)).is_ok() {
                _ = GetOverlappedResult(self.folder, &*self.over, &mut 0, true);
            }
            _ = CloseHandle(self.folder);
            _ = CloseHandle(self.event);
        }
    }
}

/// A new file that its program may still be writing.
struct Coming {
    path: PathBuf,
    due: Instant,
    len: u64,
    tries: u32,
}

struct Keeper {
    tx: Tx,
    conf: Conf,
    dir: Option<PathBuf>,
    folders: Vec<PathBuf>,
    scale: f32,
    small: Arc<AtomicU32>,
    all: Vec<Shot>,
    next: u64,
    /// The newest ones, ready for the panel.
    tiles: HashMap<u64, Pixels>,
    watch: Vec<Watch>,
    seen: Vec<Seen>,
    coming: Vec<Coming>,
    /// Copies the owner has a file of, and when they may go.
    later: Vec<(Instant, PathBuf)>,
    wanted: VecDeque<u64>,
    large: Option<(u64, u32, u32)>,
    clean: Instant,
}

impl Keeper {
    fn tell(&self, n: News) -> bool {
        self.tx.send_blocking(Event::Shots(n)).is_ok()
    }

    fn say(&self, icon: &'static str, what: impl Into<String>) {
        self.tell(News::Said(icon, what.into()));
    }

    fn run(&mut self, asked: mpsc::Receiver<Do>, wake: HANDLE) {
        loop {
            loop {
                match asked.try_recv() {
                    Ok(d) => self.obey(d),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(_) => return,
                }
            }
            self.folders_changed();
            self.arrivals();
            self.throw_away();
            // One at a time, so that whatever is asked next does not wait for the rest.
            if let Some((id, w, h)) = self.large.take() {
                if let Some(p) = self.find(id).and_then(|s| read(&s.path)) {
                    self.tell(News::Large(id, p.1.inside(w, h)));
                }
                continue;
            }
            if let Some(id) = self.wanted.pop_front() {
                if let Some(p) = self.tile(id) {
                    self.tell(News::Tile(id, p));
                }
                continue;
            }
            let due = self.coming.iter().map(|c| c.due).chain(self.later.iter().map(|l| l.0)).chain([self.clean]).min().unwrap_or(self.clean);
            let wait = due.saturating_duration_since(Instant::now()).as_millis().min(INFINITE as u128 - 1) as u32;
            let on: Vec<HANDLE> = std::iter::once(wake).chain(self.watch.iter().map(|w| w.event)).collect();
            unsafe { WaitForMultipleObjects(&on, false, wait.saturating_add(1)) };
        }
    }

    fn find(&self, id: u64) -> Option<&Shot> {
        self.all.iter().find(|s| s.id == id)
    }

    fn obey(&mut self, d: Do) {
        match d {
            Do::Taken(raw) => self.taken(raw),
            Do::Conf(c) => {
                self.conf = c;
                ON.store(c.on, Relaxed);
                self.clean = Instant::now();
                self.look();
            }
            Do::Look => {
                self.look();
                self.all.first().into_iter().for_each(|s| drag::warm(&s.path));
            }
            Do::Tiles(ids) => self.wanted = ids.into(),
            Do::Large(id, w, h) => self.large = Some((id, w, h)),
            Do::Enough => {
                self.wanted.clear();
                self.large = None;
            }
            Do::Copy(id) => {
                let done = self.find(id).and_then(|s| read(&s.path)).is_some_and(|(bytes, p)| clip::put(bytes.starts_with(b"\x89PNG").then_some(&bytes), &p.dib()));
                self.say("copy", if done { "Picture copied" } else { "Could not copy the picture" });
            }
            Do::Folder(id) => {
                if let Some(s) = self.find(id) {
                    _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", s.path.display())).spawn();
                }
            }
            Do::Save(id) => {
                let done = self.find(id).is_some_and(|s| save(&s.path, known(&FOLDERID_Pictures).as_deref()).is_ok());
                self.say("download", if done { "Saved to Pictures" } else { "Could not save the picture" });
            }
            Do::Delete(id) => self.delete(id),
            Do::Clear => {
                // Also those that are not shown, because their owner has a file of them.
                let all: Vec<PathBuf> = self.dir.iter().flat_map(fs::read_dir).flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file())).map(|f| f.path()).collect();
                all.iter().for_each(|p| self.remove_own(p));
                self.later.clear();
                self.look();
            }
        }
    }

    /// Deletes a copy of ours, and nothing else.
    fn remove_own(&self, path: &Path) {
        let inside = self.dir.is_some() && path.parent() == self.dir.as_deref();
        if inside && path.file_name().is_some_and(|n| ours(&n.to_string_lossy()).is_some()) {
            _ = fs::remove_file(path);
        }
    }

    fn delete(&mut self, id: u64) {
        let Some(s) = self.find(id).cloned() else { return };
        if s.own {
            self.remove_own(&s.path);
        } else if self.folders.iter().any(|f| s.path.parent() == Some(f)) && recycle(&s.path).is_err() {
            self.say("trash", "Could not move it to the Recycle Bin");
        }
        self.look();
    }

    /// Reads which files there are, keeps the numbers of those it knows, and tells if anything changed.
    fn look(&mut self) {
        self.watch_folders();
        let now = SystemTime::now();
        let keep = Duration::from_secs(self.conf.hours.max(1) as u64 * 3600);
        let places = self.dir.iter().map(|d| (d, true)).chain(self.folders.iter().filter(|_| self.conf.folder).map(|d| (d, false)));
        let mut found = vec![];
        for (dir, own) in places.filter(|_| self.conf.on) {
            for f in fs::read_dir(dir).into_iter().flatten().flatten() {
                let (Ok(about), path) = (f.metadata(), f.path()) else { continue };
                let Ok(at) = about.modified() else { continue };
                let old = now.duration_since(at).is_ok_and(|age| age > keep);
                if old || !picture_file(&path, &about) || own && ours(&f.file_name().to_string_lossy()).is_none() || self.later.iter().any(|l| l.1 == path) || self.coming.iter().any(|c| c.path == path) {
                    continue;
                }
                found.push((at, own, path, about.len()));
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.truncate(MOST);
        let mut all: Vec<Shot> = vec![];
        for (at, own, path, bytes) in found {
            if let Some(known) = self.all.iter().find(|s| s.path == path && s.bytes == bytes) {
                all.push(known.clone());
            } else if let Ok(size) = image::image_dimensions(&path) {
                all.push(Shot { id: self.next, path, own, at, when: local(at), size, bytes });
                self.next += 1;
            }
        }
        // Whoever has it as a file of their own needs no copy of ours beside it.
        let files: Vec<_> = all.iter().filter(|s| !s.own).map(|s| (s.at, s.size)).collect();
        all.retain(|s| !s.own || self.all.iter().any(|k| k.id == s.id) || !files.iter().any(|(at, size)| *size == s.size && apart(*at, s.at) < Duration::from_secs(5)));
        if all != self.all {
            self.all = all;
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.all.sort_by(|a, b| b.at.cmp(&a.at));
        self.all.truncate(MOST);
        let newest: Vec<u64> = self.all.iter().take(READY).map(|s| s.id).collect();
        self.tiles.retain(|id, _| newest.contains(id));
        self.tell(News::All(self.all.clone()));
    }

    fn watch_folders(&mut self) {
        if !self.conf.on || !self.conf.folder {
            self.watch.clear();
            return;
        }
        // One that was not there before may have been made since.
        for f in &self.folders {
            if !self.watch.iter().any(|w| w.dir == *f) {
                self.watch.extend(Watch::new(f));
            }
        }
    }

    fn folders_changed(&mut self) {
        let mut look = false;
        let coming = &mut self.coming;
        self.watch.retain_mut(|w| {
            let Some((came, went)) = w.news() else {
                look = true;
                return false;
            };
            look |= went;
            coming.extend(came.into_iter().map(|path| Coming { path, due: Instant::now() + Duration::from_millis(120), len: 0, tries: 0 }));
            true
        });
        if look {
            self.look();
        }
    }

    /// Takes files in once they stopped growing.
    fn arrivals(&mut self) {
        let now = Instant::now();
        let (due, wait) = std::mem::take(&mut self.coming).into_iter().partition(|c| c.due <= now);
        self.coming = wait;
        for mut c in due {
            let Some(about) = fs::symlink_metadata(&c.path).ok().filter(|a| picture_file(&c.path, a)) else { continue };
            let steady = about.len() > 0 && about.len() == c.len && about.len() < dib::BYTES as u64;
            if let Some((_, p)) = steady.then(|| read(&c.path)).flatten() {
                let at = about.modified().unwrap_or(SystemTime::now());
                self.arrived(p, None, Some((c.path, at, about.len())));
            } else if c.tries < 8 {
                (c.len, c.tries) = (about.len(), c.tries + 1);
                c.due = now + Duration::from_millis(100 << c.tries.min(5));
                self.coming.push(c);
            }
        }
    }

    fn taken(&mut self, raw: Raw) {
        if !self.conf.on {
            return;
        }
        // The Snipping Tool makes the folder when it needs it.
        self.watch_folders();
        match raw {
            Raw::Png(b) => {
                if let Some(p) = dib::from_file(&b) {
                    self.arrived(p, Some(b), None);
                }
            }
            Raw::Dib(b) => {
                if let Some(p) = dib::from_dib(b) {
                    self.arrived(p, None, None);
                }
            }
        }
    }

    /// A picture is there: from the clipboard, or as a file with its time and length.
    fn arrived(&mut self, p: Picture, png: Option<Vec<u8>>, file: Option<(PathBuf, SystemTime, u64)>) {
        let size = (p.w, p.h);
        let less = p.smaller();
        let view = less.as_ref().unwrap_or(&p);
        let mut seen = Seen { id: 0, at: Instant::now(), clip: file.is_none(), size, print: view.print(), done: false };
        if let Some(id) = twin(&mut self.seen, &seen) {
            // The owner's own file is the better one of the two.
            if let (Some((path, _, bytes)), Some(s)) = (file, self.all.iter_mut().find(|s| s.id == id && s.own)) {
                let old = std::mem::replace(&mut s.path, path);
                (s.own, s.bytes) = (false, bytes);
                self.later.push((Instant::now() + LATER, old));
                self.changed();
            }
            return;
        }
        let made = match file {
            Some(f) => Ok(f),
            None => self.store(&p, png.as_deref()),
        };
        let (path, at, bytes) = match made {
            Ok(m) => m,
            Err(e) => {
                eprintln!("A screenshot was lost: {e}");
                return self.say("screenshot", "Could not keep the screenshot");
            }
        };
        let tile = |t: (f32, f32)| view.filling((t.0 * self.scale).round() as u32, (t.1 * self.scale).round() as u32);
        let small = self.small.load(Relaxed);
        let (tile, small) = (tile(TILE), view.filling((small >> 16).max(1), (small & 0xFFFF).max(1)));
        drop((less, p, png));
        // The folder may have been read while the file was already there.
        self.all.retain(|s| s.path != path);
        let id = self.next;
        self.next += 1;
        seen.id = id;
        self.seen.push(seen);
        self.tiles.insert(id, tile);
        self.all.push(Shot { id, own: self.dir.is_some() && path.parent() == self.dir.as_deref(), path, at, when: local(at), size, bytes });
        self.changed();
        self.tell(News::New(id, small));
        self.find(id).into_iter().for_each(|s| drag::warm(&s.path));
        self.clean = Instant::now();
    }

    /// Writes it into our own folder. Until it is complete it has another name.
    fn store(&self, p: &Picture, png: Option<&[u8]>) -> io::Result<(PathBuf, SystemTime, u64)> {
        let dir = self.dir.as_ref().ok_or(io::ErrorKind::NotFound)?;
        fs::create_dir_all(dir)?;
        let when = super::stats::clock();
        let path = (1..1000).map(|i| dir.join(name(when, i))).find(|p| !p.exists()).ok_or(io::ErrorKind::AlreadyExists)?;
        let part = PathBuf::from(format!("{}{PART}", path.display()));
        let write = || -> io::Result<()> {
            match png {
                Some(b) => fs::write(&part, b)?,
                None => {
                    let mut to = BufWriter::with_capacity(1 << 18, fs::File::create(&part)?);
                    p.write_png(&mut to).map_err(io::Error::other)?;
                    to.into_inner().map_err(|e| e.into_error())?;
                }
            }
            fs::rename(&part, &path)
        };
        write().inspect_err(|_| _ = fs::remove_file(&part))?;
        let about = fs::metadata(&path)?;
        Ok((path, about.modified()?, about.len()))
    }

    /// The picture for the panel: ready, or read from its file.
    fn tile(&mut self, id: u64) -> Option<Pixels> {
        if let Some(p) = self.tiles.get(&id) {
            return Some(p.clone());
        }
        let place = self.all.iter().position(|s| s.id == id)?;
        let (_, p) = read(&self.all[place].path)?;
        let less = p.smaller();
        let out = less.as_ref().unwrap_or(&p).filling((TILE.0 * self.scale).round() as u32, (TILE.1 * self.scale).round() as u32);
        if place < READY {
            self.tiles.insert(id, out.clone());
        }
        Some(out)
    }

    fn throw_away(&mut self) {
        let now = Instant::now();
        let (due, wait): (Vec<_>, _) = std::mem::take(&mut self.later).into_iter().partition(|l| l.0 <= now);
        self.later = wait;
        due.iter().for_each(|(_, path)| self.remove_own(path));
        if self.clean <= now {
            let keep = Duration::from_secs(self.conf.hours.max(1) as u64 * 3600);
            let next = self.dir.as_deref().and_then(|d| clean(d, keep, MOST, MOST_BYTES, SystemTime::now()));
            // Also when the clock was changed or the computer slept.
            self.clean = now + next.unwrap_or(Duration::MAX).clamp(Duration::from_secs(5), Duration::from_secs(3600));
            self.look();
        }
    }
}

fn apart(a: SystemTime, b: SystemTime) -> Duration {
    a.duration_since(b).unwrap_or_else(|e| e.duration())
}

/// Copies a file into a folder and never over another one.
fn save(from: &Path, to: Option<&Path>) -> io::Result<PathBuf> {
    let to = to.ok_or(io::ErrorKind::NotFound)?;
    let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let end = from.extension().unwrap_or_default().to_string_lossy().into_owned();
    for i in 1..1000 {
        let path = to.join(if i == 1 { format!("{stem}.{end}") } else { format!("{stem} ({i}).{end}") });
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut out) => {
                let copied = fs::File::open(from).and_then(|mut f| io::copy(&mut f, &mut out));
                drop(out);
                return copied.map(|_| path.clone()).inspect_err(|_| _ = fs::remove_file(&path));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Moves a file of the owner to the Recycle Bin. Where there is none, Windows asks first.
fn recycle(path: &Path) -> windows::core::Result<()> {
    unsafe {
        let how: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        how.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT)?;
        let item: IShellItem = SHCreateItemFromParsingName(wide(&path.to_string_lossy()).ptr(), None)?;
        how.DeleteItem(&item, None)?;
        how.PerformOperations()?;
        if how.GetAnyOperationsAborted()?.as_bool() { Err(E_ABORT.into()) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Conf, Do, Event, News, PART, Raw, Seen, Shot, Watch, clean, dib::Picture, name, ours, save, twin};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime};

    /// A folder that is gone when the test is.
    struct Place(PathBuf);

    impl Place {
        fn new(what: &str) -> Self {
            let p = std::env::temp_dir().join(format!("groundswell-{what}-{}", std::process::id()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }

        fn file(&self, name: &str, hours: u64, bytes: usize) -> PathBuf {
            let p = self.0.join(name);
            fs::write(&p, vec![0; bytes]).unwrap();
            fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap();
            p
        }

        fn names(&self) -> Vec<String> {
            let mut all: Vec<String> = fs::read_dir(&self.0).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into()).collect();
            all.sort();
            all
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    const DAY: Duration = Duration::from_secs(24 * 3600);

    #[test]
    fn only_our_names_are_ours() {
        assert_eq!(name([2026, 5, 14, 16, 29, 7], 1), "Screenshot 2026-05-14 16-29-07.png");
        assert_eq!(name([2026, 5, 14, 16, 29, 7], 3), "Screenshot 2026-05-14 16-29-07 (3).png");
        for n in [1, 2, 41] {
            assert_eq!(ours(&name([2026, 5, 14, 16, 29, 7], n)), Some([2026, 5, 14, 16, 29, 7]));
        }
        for other in ["Screenshot 2026-05-14 162907.png", "Screenshot 2026-05-14 16-29-07.jpg", "Screenshot 2026-05-14 16-29-07 (1).png", "Screenshot 2026-05-14 16-29-07 (x).png", "Screenshot 2026-05-14 16-29-07 copy.png", "Screenshot (12).png", "Screenshot .png", "screenshot 2026-05-14 16-29-07.png", "holiday.png", ""] {
            assert_eq!(ours(other), None, "{other}");
        }
    }

    #[test]
    fn cleaning_touches_nothing_else() {
        let p = Place::new("clean");
        let own = |s| name([2026, 5, 14, 16, 29, s], 1);
        p.file(&own(1), 2, 10);
        p.file(&own(2), 30, 10);
        p.file(&format!("{}{PART}", own(3)), 1, 10);
        p.file(&format!("{}{PART}", own(4)), 0, 10);
        p.file("holiday.png", 900, 10);
        p.file("Screenshot (3).png", 900, 10);
        // Something of the same name in a folder below, and a folder with such a name.
        fs::create_dir(p.0.join("below")).unwrap();
        p.file(&format!("below/{}", own(5)), 900, 10);
        fs::create_dir(p.0.join(own(6))).unwrap();
        let next = clean(&p.0, DAY, 100, 1 << 30, SystemTime::now()).unwrap();
        assert!(next <= DAY - Duration::from_secs(7190) && next > DAY - Duration::from_secs(7300), "{next:?}");
        let mut left = vec![own(1), format!("{}{PART}", own(4)), own(6), "Screenshot (3).png".into(), "below".into(), "holiday.png".into()];
        left.sort();
        assert_eq!(p.names(), left);
        assert!(p.0.join("below").join(own(5)).exists());
    }

    #[test]
    fn links_are_never_followed() {
        let (p, other) = (Place::new("links"), Place::new("target"));
        let kept = other.file(&name([2026, 5, 14, 16, 29, 1], 1), 900, 10);
        // A junction needs no rights, unlike other links.
        let link = p.0.join("link");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&other.0).output().unwrap();
        assert!(made.status.success());
        assert_eq!(clean(&link, DAY, 0, 0, SystemTime::now()), None);
        clean(&p.0, DAY, 0, 0, SystemTime::now());
        assert!(kept.exists());
        fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn too_many_and_too_much_go_from_the_old_end() {
        let p = Place::new("much");
        let own = |s| name([2026, 5, 14, 16, 29, s], 1);
        (0..6).for_each(|i| _ = p.file(&own(i), i as u64, 100));
        clean(&p.0, DAY, 4, 1 << 30, SystemTime::now());
        assert_eq!(p.names(), [own(0), own(1), own(2), own(3)]);
        clean(&p.0, DAY, 4, 250, SystemTime::now());
        assert_eq!(p.names(), [own(0), own(1)]);
        // The newest one stays, however large it is.
        clean(&p.0, DAY, 4, 10, SystemTime::now());
        assert_eq!(p.names(), [own(0)]);
    }

    #[test]
    fn saving_never_replaces_a_file() {
        let (a, b) = (Place::new("from"), Place::new("to"));
        let f = a.file("x.png", 0, 5);
        assert_eq!(save(&f, Some(&b.0)).unwrap(), b.0.join("x.png"));
        assert_eq!(save(&f, Some(&b.0)).unwrap(), b.0.join("x (2).png"));
        assert_eq!(fs::read(b.0.join("x (2).png")).unwrap().len(), 5);
        assert!(save(&f, Some(Path::new("Q:\\nowhere"))).is_err());
    }

    #[test]
    fn the_same_picture_counts_once() {
        let t = Instant::now();
        let seen = |id, clip, at, v: u8| Seen { id, at: t + Duration::from_millis(at), clip, size: (8, 8), print: vec![v; 16], done: false };
        let mut all = vec![seen(1, true, 0, 100)];
        // Copied twice in a row.
        assert_eq!(twin(&mut all, &seen(0, true, 100, 100)), Some(1));
        // Its file, a little different from rounding.
        assert_eq!(twin(&mut all, &seen(0, false, 900, 101)), Some(1));
        // A second one that looks the same is a second one, with a file of its own.
        assert_eq!(twin(&mut all, &seen(0, true, 5000, 100)), None);
        all.push(seen(2, true, 5000, 100));
        assert_eq!(twin(&mut all, &seen(0, false, 6000, 100)), Some(2));
        assert_eq!(twin(&mut all, &seen(0, false, 6100, 100)), None);
        assert_eq!(twin(&mut all, &seen(0, false, 6100, 140)), None);
        // Too late.
        all.push(seen(3, true, 7000, 50));
        assert_eq!(twin(&mut all, &seen(0, false, 60_000, 50)), None);
    }

    #[test]
    fn a_folder_tells_what_came_and_went() {
        let p = Place::new("watch");
        let mut w = Watch::new(&p.0).unwrap();
        assert_eq!(w.news(), Some((vec![], false)));
        fs::write(p.0.join("Żółw 1.png"), b"x").unwrap();
        fs::write(p.0.join("b.png"), b"x").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let mut came = w.news().unwrap().0;
        std::thread::sleep(Duration::from_millis(100));
        came.extend(w.news().unwrap().0);
        assert_eq!(came, [p.0.join("Żółw 1.png"), p.0.join("b.png")]);
        fs::remove_file(p.0.join("b.png")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(w.news(), Some((vec![], true)));
        assert!(Watch::new(&p.0.join("nothing")).is_none());
        // Closing it must not wait for ever.
        drop(w);
    }

    /// Everything the thread does, on folders of its own: both ways in, once on the list,
    /// pictures for the panel, deleting, and what goes by itself.
    #[test]
    fn from_the_clipboard_to_the_list() {
        let (own, theirs) = (Place::new("own"), Place::new("theirs"));
        let (tx, rx) = async_channel::unbounded();
        let ask = super::start_in(tx, Conf::default(), 1.0, Some(own.0.clone()), vec![theirs.0.clone()]);
        ask.small(60, 40);
        let mut all: Vec<Shot> = vec![];
        let until = |all: &mut Vec<Shot>, what: &str, f: &dyn Fn(&News, &[Shot]) -> bool| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                let Ok(Event::Shots(n)) = rx.try_recv() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                if let News::All(a) = &n {
                    *all = a.clone();
                }
                if f(&n, all) {
                    return n;
                }
            }
            panic!("never came: {what}");
        };
        let picture = |v: u8| Picture::new(640, 360, |x, y| [(x / 3) as u8, (y / 2) as u8, v]);
        ask.send(Do::Taken(Raw::Dib(picture(0).dib())));
        let News::New(id, small) = until(&mut all, "the first", &|n, _| matches!(n, News::New(..))) else { unreachable!() };
        assert_eq!((small.w, small.h), (60, 40));
        assert!(all.len() == 1 && all[0].own && all[0].size == (640, 360) && all[0].path.exists());
        assert_eq!(super::read(&all[0].path).unwrap().1, picture(0));
        let copy = all[0].path.clone();
        // The same one as a file, written slowly.
        let file = theirs.0.join("Screenshot 2026-05-14 162907.png");
        let mut png = vec![];
        picture(0).write_png(&mut png).unwrap();
        fs::write(&file, &png[..png.len() / 2]).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        fs::write(&file, &png).unwrap();
        until(&mut all, "its file", &|n, all| matches!(n, News::All(_)) && all.len() == 1 && !all[0].own);
        assert_eq!((all[0].id, &all[0].path), (id, &file));
        // Still there for whoever drags it at this moment.
        assert!(copy.exists());
        // Another one, as a file only, then the panel.
        let mut png = vec![];
        picture(200).write_png(&mut png).unwrap();
        fs::write(theirs.0.join("two.png"), &png).unwrap();
        until(&mut all, "the second", &|n, _| matches!(n, News::New(..)));
        assert_eq!(all.len(), 2);
        ask.send(Do::Tiles(all.iter().map(|s| s.id).collect()));
        until(&mut all, "a tile", &|n, _| matches!(n, News::Tile(i, p) if *i == id && (p.w, p.h) == (138, 86)));
        ask.send(Do::Large(id, 300, 300));
        until(&mut all, "a preview", &|n, _| matches!(n, News::Large(i, p) if *i == id && (p.w, p.h) == (300, 169)));
        // Broken ones make no noise, and what the owner deletes is gone here, too.
        ask.send(Do::Taken(Raw::Png(b"nothing".into())));
        fs::remove_file(theirs.0.join("two.png")).unwrap();
        until(&mut all, "one less", &|n, all| matches!(n, News::All(_)) && all.len() == 1);
        // Clearing leaves the owner's file alone.
        ask.send(Do::Taken(Raw::Dib(picture(90).dib())));
        until(&mut all, "the third", &|n, _| matches!(n, News::New(..)));
        assert_eq!(all.len(), 2);
        ask.send(Do::Clear);
        until(&mut all, "cleared", &|n, all| matches!(n, News::All(_)) && all.len() == 1);
        assert!(file.exists() && !all[0].own);
        ask.send(Do::Conf(Conf { on: false, ..Conf::default() }));
        until(&mut all, "off", &|n, all| matches!(n, News::All(_)) && all.is_empty());
        ask.send(Do::Taken(Raw::Dib(picture(91).dib())));
        std::thread::sleep(Duration::from_millis(200));
        assert!(rx.try_recv().is_err());
    }

    /// Processor time of the whole process, in milliseconds, and its most memory, in megabytes.
    fn used() -> (u64, usize) {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut a, mut b, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let mut m = PROCESS_MEMORY_COUNTERS::default();
        unsafe {
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user).unwrap();
            GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).unwrap();
        }
        let of = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) / 10_000;
        (of(kernel) + of(user), m.PeakPagefileUsage >> 20)
    }

    #[test]
    #[ignore = "takes a while; run it alone with --nocapture for the numbers"]
    fn what_it_costs() {
        let (own, theirs) = (Place::new("own"), Place::new("theirs"));
        (0..2000).for_each(|i| _ = theirs.file(&format!("{i}.png"), 900, 1));
        let (tx, rx) = async_channel::unbounded();
        let ask = super::start_in(tx, Conf::default(), 1.0, Some(own.0.clone()), vec![theirs.0.clone()]);
        std::thread::sleep(Duration::from_millis(500));
        let before = used().0;
        std::thread::sleep(Duration::from_secs(5));
        println!("idle: {} milliseconds of processor time in 5 seconds until now", used().0 - before);
        for (w, h) in [(1920, 1080), (3840, 2160), (11_520, 2160)] {
            // Windows with text: flat areas and small busy ones.
            let p = Picture::new(w, h, |x, y| {
                let busy = (x / 9 + y / 14) % 3 == 0 && x % 900 < 500;
                let v = if busy { (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761) >> 25 } else { x / 900 * 9 };
                [40, (v / 2) as u8, v as u8]
            });
            let d = p.dib();
            drop(p);
            let t = Instant::now();
            ask.send(Do::Taken(Raw::Dib(d)));
            while !matches!(rx.try_recv(), Ok(Event::Shots(News::New(..)))) {
                std::thread::sleep(Duration::from_millis(1));
            }
            println!("{w} x {h}: {} milliseconds until it is a file and on the bar, {} MB at most", t.elapsed().as_millis(), used().1);
        }
        let t = Instant::now();
        ask.send(Do::Clear);
        while !matches!(rx.try_recv(), Ok(Event::Shots(News::All(a))) if a.is_empty()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("folder with 2000 files read in less than {} milliseconds until now", t.elapsed().as_millis());
    }
}
