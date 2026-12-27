//! A made-up computer for public pictures. Nothing in here touches a disk.

use crate::sys::Pixels;
use crate::sys::ask::Extra;
use crate::sys::folder::{DIR, Folder, Line, Trouble, Wanted};
use crate::sys::inside::{self, Seen};
use crate::sys::places::{Drive, Place};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

const HOME: &str = r"C:\Users\Ada";
/// Christmas 2026, as Windows counts.
const NOW: u64 = 134_427_000_000_000_000;
const HOUR: u64 = 36_000_000_000;

pub fn usual() -> Vec<Place> {
    let place = |name: &str, symbol, path: String| Place { name: name.into(), symbol, path: path.into() };
    let mut all = vec![place("Home", "home", HOME.into())];
    for (name, symbol) in [("Desktop", "desktop"), ("Documents", "file"), ("Downloads", "download"), ("Pictures", "image"), ("Music", "songs"), ("Videos", "film")] {
        all.push(place(name, symbol, format!(r"{HOME}\{name}")));
    }
    all
}

pub fn pinned() -> Vec<std::path::PathBuf> {
    vec![format!(r"{HOME}\Documents\Lighthouse").into(), format!(r"{HOME}\Pictures\North Sea").into()]
}

pub fn drives() -> Vec<Drive> {
    let drive = |name: &str, path: &str, free: u64, total: u64, loose| Drive { name: name.into(), path: path.into(), free: free << 30, total: total << 30, loose };
    vec![drive("System (C:)", r"C:\", 212, 476, false), drive("Archive (D:)", r"D:\", 1290, 1863, false), drive("Camera (E:)", r"E:\", 21, 119, true)]
}

/// Name, size in KB and hours since it was changed. A name without a size is a folder.
type Entry = (&'static str, Option<u64>, u64);

fn entries(place: &str) -> Vec<Entry> {
    const D: Option<u64> = None;
    match place {
        "" => vec![("Desktop", D, 30), ("Documents", D, 3), ("Downloads", D, 1), ("Music", D, 900), ("Pictures", D, 28), ("Projects", D, 2), ("Videos", D, 400), ("Notes.md", Some(6), 5), ("Packing list.txt", Some(2), 70)],
        "Desktop" => vec![("Lighthouse talk.pptx", Some(8400), 30), ("Tide table 2027.pdf", Some(640), 200), ("Sketch.png", Some(1900), 31)],
        "Documents" => vec![("Lighthouse", D, 3), ("Letters", D, 800), ("Taxes 2026", D, 220), ("Budget.xlsx", Some(88), 26), ("Contract boatyard.pdf", Some(412), 500), ("Reading list.md", Some(4), 9), ("Recipes.docx", Some(133), 1300)],
        r"Documents\Lighthouse" => vec![("Photos", D, 28), ("Plans", D, 90), ("Budget draft.xlsx", Some(64), 27), ("Floor plan 1.pdf", Some(2210), 90), ("Floor plan 2.pdf", Some(2304), 88), ("Floor plan 10.pdf", Some(1980), 60), ("Interview keeper.m4a", Some(41_200), 120), ("Lamp mechanism.png", Some(3400), 75), ("Letter to the harbour office.docx", Some(38), 48), ("Opening day.mp4", Some(412_000), 28), ("Readme.md", Some(5), 3), ("Timeline.csv", Some(12), 29)],
        "Downloads" => vec![("fonts.zip", Some(9100), 1), ("groundswell-0.2.0.zip", Some(11_300), 2), ("Boarding pass.pdf", Some(210), 7), ("Tide chart.png", Some(1200), 20), ("Podcast 118.mp3", Some(52_000), 50)],
        "Pictures" => vec![("North Sea", D, 28), ("Screenshots", D, 2), ("Winter 2025", D, 8000), ("Avatar.png", Some(320), 4000), ("Wallpaper dust.png", Some(5100), 60)],
        r"Pictures\North Sea" => vec![
            ("Dune at dawn.jpg", Some(4100), 28), ("Ferry.jpg", Some(3800), 28), ("Fog bank.jpg", Some(2900), 29), ("Harbour, evening.jpg", Some(4500), 30), ("High water.jpg", Some(5200), 30), ("Island.jpg", Some(3300), 31), ("Lantern room.jpg", Some(3900), 31), ("Last light.jpg", Some(4700), 32),
            ("Mudflats.jpg", Some(3600), 33), ("North pier.jpg", Some(4000), 33), ("Rain coming.jpg", Some(2700), 34), ("Seals.jpg", Some(5900), 35), ("Storm 1.jpg", Some(4300), 36), ("Storm 2.jpg", Some(4400), 36), ("Swell.jpg", Some(3500), 37), ("Tide pool.jpg", Some(6100), 38), ("Walk home.jpg", Some(3000), 40), ("Waves.jpg", Some(4800), 41),
        ],
        "Projects" => vec![("dust-shader", D, 2), ("tide-clock", D, 90), ("weather-station", D, 700)],
        r"Projects\dust-shader" => vec![("assets", D, 40), ("src", D, 2), ("Cargo.toml", Some(1), 40), ("LICENSE", Some(1), 900), ("README.md", Some(3), 2), ("build.rs", Some(1), 300)],
        "Music" => vec![("Field recordings", D, 900), ("Harbour bells.flac", Some(38_000), 900), ("Night train.mp3", Some(9200), 1900)],
        "Videos" => vec![("Opening day.mp4", Some(412_000), 28), ("Timelapse tide.mp4", Some(980_000), 400)],
        _ => vec![],
    }
}

pub fn read(path: &Path) -> Result<Folder, Trouble> {
    let mut f = Folder::new(path.into());
    let list = match path.strip_prefix(HOME) {
        Ok(below) => entries(&below.to_string_lossy()),
        Err(_) if path == Path::new(r"C:\") => vec![("Program Files", None, 3000), ("Users", None, 9000), ("Windows", None, 200)],
        Err(_) if path == Path::new(r"C:\Users") => vec![("Ada", None, 1), ("Public", None, 9000)],
        Err(_) => vec![],
    };
    let whole = weight(path);
    crate::sys::weigh::teach(path, whole.0, whole.1, whole.2);
    for (name, kb, hours) in list {
        let size = kb.map_or(0, |k| k * 1024 + 317);
        if kb.is_none() {
            let (size, files, folders) = weight(&path.join(name));
            crate::sys::weigh::teach(&path.join(name), size, files, folders);
        }
        f.push(OsStr::new(""), OsStr::new(name), if kb.is_none() { DIR } else { 0 }, size, NOW - hours * HOUR - (name.len() as u64 * 7 % 60) * HOUR / 60);
    }
    Ok(f)
}

/// What a made-up folder holds: what is in it, or something if nobody wrote that down.
fn weight(path: &Path) -> (u64, u32, u32) {
    let list = path.strip_prefix(HOME).map(|b| entries(&b.to_string_lossy())).unwrap_or_default();
    if list.is_empty() {
        let seed = path.to_string_lossy().bytes().fold(11u32, |h, b| h.wrapping_mul(167).wrapping_add(b as u32 + 5)) % 1000;
        return ((30e6 * 2f64.powf(seed as f64 / 110.)) as u64, seed * 13 + 4, seed / 3 + 1);
    }
    list.into_iter().fold((0, 0, 0), |all, (name, kb, _)| match kb {
        Some(k) => (all.0 + k * 1024 + 317, all.1 + 1, all.2),
        None => {
            let w = weight(&path.join(name));
            (all.0 + w.0, all.1 + w.1, all.2 + w.2 + 1)
        }
    })
}

/// Looks through the made-up folders.
pub fn search(root: &Path, typed: &str, tell: impl Fn(Arc<Folder>, bool)) {
    let wanted = Wanted::new(typed);
    let (mut found, mut list) = (Folder::new(root.into()), vec![std::path::PathBuf::new()]);
    while let Some(below) = list.pop() {
        let Ok(f) = read(&root.join(&below)) else { continue };
        for (i, item) in f.items.iter().enumerate() {
            let name = f.name(i);
            if wanted.takes(&f, i, &mut vec![]) {
                found.push(below.as_os_str(), OsStr::new(&*name), item.flags, item.size, item.time);
            }
            if item.is(DIR) {
                list.push(below.join(&*name));
            }
        }
    }
    tell(Arc::new(found), true);
}

/// What is in a made-up file.
pub fn text(name: &str) -> &'static str {
    match name {
        "Cargo.toml" => "[package]\nname = \"dust-shader\"\nversion = \"0.3.1\"\nedition = \"2024\"\ndescription = \"Dust in the beam of a lighthouse lamp\"\n\n[dependencies]\nwgpu = \"27\"\n",
        "README.md" => "# dust-shader\n\nDraws the dust that drifts through the light of a lamp.\n\n## Use\n\n    cargo run --release -- --lamp 0.8\n\nThe lamp turns once in twelve seconds, like the real one.\n",
        "build.rs" => "fn main() {\n    println!(\"cargo:rerun-if-changed=assets/lamp.wgsl\");\n    let lamp = std::fs::read_to_string(\"assets/lamp.wgsl\").expect(\"the lamp shader\");\n    assert!(lamp.contains(\"fn beam\"));\n}\n",
        "Notes.md" => "# Notes\n\n- Call the keeper about the lamp before Friday\n- Return the ladder\n- Buy two litres of lamp oil and a wick\n",
        "Packing list.txt" => "Boots\nHead lamp and batteries\nRope\nThermos\n",
        "Reading list.md" => "- The Lamplighter's Year\n- Tides and how to read them\n- Optics for the patient\n",
        "Timeline.csv" => "year,what\n1871,Foundation stone\n1874,First lamp lit\n1931,Lamp becomes electric\n1988,Last keeper leaves\n2026,Lamp repaired\n",
        "Readme.md" => TEXT,
        _ => "",
    }
}

/// Looks into the made-up files.
pub fn inside(root: &Path, typed: &str, seen: &Seen, tell: impl Fn(Option<Arc<Folder>>, bool)) {
    let (needle, filter) = inside::wanted(typed);
    let (mut found, mut list) = (Folder::new(root.into()), vec![std::path::PathBuf::new()]);
    while let Some(below) = list.pop() {
        let Ok(f) = read(&root.join(&below)) else { continue };
        for (i, item) in f.items.iter().enumerate() {
            let name = f.name(i);
            if item.is(DIR) {
                list.push(below.join(&*name));
                continue;
            }
            let text = text(&name);
            let to = if text.is_empty() { &seen.sealed } else { &seen.files };
            to.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            for (n, l) in text.lines().enumerate().filter(|_| filter.has(f.ext(i))) {
                if needle.as_ref().is_some_and(|w| w.find(l.as_bytes(), 0).is_some()) {
                    found.push(below.as_os_str(), OsStr::new(&*name), item.flags, item.size, item.time);
                    found.lines.push(Line { number: n as u32 + 1, text: l.trim().into() });
                }
            }
        }
    }
    tell(Some(Arc::new(found)), true);
}

/// What made-up programs offer.
pub fn extras(open: bool) -> Vec<Extra> {
    let line = |label: &str| Extra { label: label.into(), able: true, ..Default::default() };
    let rule = || Extra { rule: true, ..Default::default() };
    match open {
        true => vec![line("Paper"), line("Harbour Editor"), Extra { below: vec![line("Swell"), line("Tide Notes")], ..line("More programs") }, rule(), line("Choose what always opens it…")],
        false => vec![Extra { below: vec![line("Add to an archive…"), line("Pack as .zip")], ..line("Archive") }, line("Open in Harbour Editor"), rule(), Extra { below: vec![line("Bluetooth device"), line("Desktop (shortcut)")], ..line("Send to") }, line("Create a shortcut")],
    }
}

/// A quiet landscape of dunes; each name gives another one.
pub fn picture(name: &str, side: u32) -> Pixels {
    let seed = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let random = |n: u32| (seed.wrapping_mul(2_654_435_761).wrapping_add(n.wrapping_mul(974_711_561)) >> 8) as f32 % 997. / 997.;
    let (w, h) = if random(9) < 0.2 { (side * 3 / 4, side) } else { (side, side * 3 / 4) };
    // From cold blue to the sand of a warm evening.
    let warm = random(4) * random(4);
    let deep = 0.7 + 0.5 * random(1);
    let mix = |a: f32, b: f32| a + (b - a) * warm;
    let (dark, light) = ([mix(14., 52.) * deep, mix(30., 40.) * deep, mix(58., 48.) * deep], [mix(140., 246.), mix(188., 200.), mix(232., 164.)]);
    let level = 0.30 + 0.2 * random(7);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            // The sky grows pale towards the horizon; each ridge before it is darker.
            let mut shade = 0.45 + 0.55 * (v / level).min(1.);
            for k in 0..4 {
                let k = k as f32;
                let ridge = level + 0.15 * k + 0.05 * ((u * (3. + 2. * k) + random(10 + k as u32) * 6.3).sin() + 0.5 * (u * (9. + 3. * k) + random(20 + k as u32) * 6.3).sin());
                if v > ridge {
                    shade = 0.62 - 0.17 * k + 0.10 * (1. - ((v - ridge) * 7.).min(1.));
                }
            }
            let c = |i: usize| (dark[i] + (light[i] - dark[i]) * shade) as u8;
            bgra.extend([c(2), c(1), c(0), 255]);
        }
    }
    Pixels { w, h, bgra: Arc::new(bgra) }
}

pub const TEXT: &str = "# Lighthouse\n\nEverything about the old lighthouse on the north pier, and how it opens again.\n\n## What is left to do\n\n- [x] Clean the lens\n- [x] Repair the railing on the gallery\n- [ ] Oil the lamp mechanism\n- [ ] Print the floor plans\n- [ ] Ask the harbour office for the key to the lower door\n\n## Opening day\n\nThe first group climbs up at 15:30, half an hour before sunset. There are\n112 steps, so everybody gets a moment on the second landing.\n\n    15:00  Doors open\n    15:30  First group\n    16:04  Sunset, lamp on\n";
