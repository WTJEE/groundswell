//! Programs that start with Windows, and whether they may. Uses the same notes as Windows'
//! own Task Manager, so both always agree and everything can be switched back.

use super::{disk, procs, safe, wide};
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, IsUserAnAdmin};
use windows::core::{PCWSTR, PWSTR};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Its name in the registry, or of the file.
    pub id: String,
    /// What the program calls itself.
    pub name: String,
    /// What is run.
    pub command: String,
    /// The file of the program.
    pub path: String,
    pub missing: bool,
    pub on: bool,
    from: usize,
}

struct Place {
    root: HKEY,
    /// Where the programs are listed. None for a folder.
    run: Option<&'static str>,
    /// Where it says whether they may start.
    notes: &'static str,
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";

const PLACES: [Place; 5] = [
    Place { root: HKEY_CURRENT_USER, run: Some(RUN), notes: "Run" },
    Place { root: HKEY_CURRENT_USER, run: None, notes: "StartupFolder" },
    Place { root: HKEY_LOCAL_MACHINE, run: Some(RUN), notes: "Run" },
    Place { root: HKEY_LOCAL_MACHINE, run: Some(RUN32), notes: "Run32" },
    Place { root: HKEY_LOCAL_MACHINE, run: None, notes: "StartupFolder" },
];

const NOTES: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

impl Entry {
    /// Whether it starts for everyone who uses this computer.
    pub fn shared(&self) -> bool {
        self.from >= 2
    }

    pub fn from(&self) -> &'static str {
        match self.from {
            0 => "Your registry",
            1 => "Your Startup folder",
            4 => "Startup folder for everyone",
            _ => "Registry, for everyone",
        }
    }

    pub fn made_up(name: &str, path: &str, shared: bool, on: bool) -> Self {
        Self { id: name.into(), name: name.into(), command: path.into(), path: path.into(), missing: false, on, from: if shared { 2 } else { 0 } }
    }
}

/// Everything in a key as name, kind and bytes.
fn values(root: HKEY, key: &str) -> Vec<(String, u32, Vec<u8>)> {
    let mut out = vec![];
    unsafe {
        let mut h = HKEY::default();
        if RegOpenKeyExW(root, wide(key).ptr(), None, KEY_QUERY_VALUE | KEY_WOW64_64KEY, &mut h).is_err() {
            return out;
        }
        for i in 0.. {
            let (mut name, mut n, mut kind, mut data, mut size) = (vec![0u16; 16384], 16384, 0, vec![0u8; 32768], 32768);
            let r = RegEnumValueW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut size));
            if r == ERROR_MORE_DATA {
                continue;
            }
            if r.is_err() {
                break;
            }
            data.truncate(size as usize);
            out.push((String::from_utf16_lossy(&name[..n as usize]), kind, data));
        }
        _ = RegCloseKey(h);
    }
    out
}

/// Whether a note allows it. No note means yes, and the lowest bit means no.
fn allows(note: Option<&[u8]>) -> bool {
    note.and_then(|n| n.first()).is_none_or(|b| b & 1 == 0)
}

/// The note that says so, made from the one that was there: a kind, and when it was forbidden.
fn note(before: Option<&[u8]>, on: bool, now: i64) -> [u8; 12] {
    // Windows also knows 6 and 7, which mean the same with one more mark.
    let kind = before.and_then(|b| b.first()).copied().filter(|b| *b < 16).unwrap_or(2) & !1;
    let kind = if kind == 0 { 2 } else { kind };
    let mut out = [0; 12];
    out[0] = kind | !on as u8;
    if !on {
        out[4..].copy_from_slice(&now.to_le_bytes());
    }
    out
}

fn text(data: &[u8]) -> String {
    let w: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

fn expand(s: &str) -> String {
    let mut b = vec![0u16; 4096];
    let n = unsafe { ExpandEnvironmentStringsW(wide(s).ptr(), Some(&mut b)) } as usize;
    if n == 0 || n > b.len() { s.into() } else { String::from_utf16_lossy(&b[..n - 1]) }
}

/// The program in a line that runs one. Without quotes a path with blanks could end at any of
/// them; like Windows, this takes the first that is there.
fn program(line: &str, there: impl Fn(&str) -> bool) -> String {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        return rest.split('"').next().unwrap_or_default().into();
    }
    let ends = line.match_indices(' ').map(|m| m.0).chain([line.len()]);
    for e in ends {
        let short = &line[..e];
        if there(short) {
            return short.into();
        }
        let long = format!("{short}.exe");
        if there(&long) {
            return long;
        }
    }
    let low = line.to_lowercase();
    match low.find(".exe").filter(|_| low.len() == line.len()) {
        Some(e) => line[..e + 4].into(),
        None => line.split(' ').next().unwrap_or_default().into(),
    }
}

fn there(p: &str) -> bool {
    p.contains('\\') && std::path::Path::new(p).is_file()
}

/// Everything that starts with Windows. Asks the disk, so not for the interface thread.
pub fn list() -> Vec<Entry> {
    let mut out = vec![];
    for (from, p) in PLACES.iter().enumerate() {
        let notes = values(p.root, &format!(r"{NOTES}\{}", p.notes));
        let on = |id: &str| allows(notes.iter().find(|n| n.0.eq_ignore_ascii_case(id)).map(|n| &n.2[..]));
        let mut add = |id: String, command: String, path: String| {
            let short = || std::path::Path::new(&id).file_stem().unwrap_or_default().to_string_lossy().to_string();
            // Those that others run are better known by their entry.
            let host = ["cmd.exe", "rundll32.exe", "powershell.exe", "wscript.exe", "mshta.exe", "update.exe"].iter().any(|h| path.to_lowercase().ends_with(h));
            let name = procs::title(&path).filter(|t| !host && t.chars().count() < 60).unwrap_or_else(|| if p.run.is_some() { id.clone() } else { short() });
            out.push(Entry { name, missing: !there(&path) && path.contains('\\'), on: on(&id), id, command, path, from });
        };
        if let Some(run) = p.run {
            for (id, _, data) in values(p.root, run).into_iter().filter(|v| (v.1 == REG_SZ.0 || v.1 == REG_EXPAND_SZ.0) && !v.0.is_empty()) {
                let command = expand(&text(&data));
                let path = program(&command, there);
                add(id, command, path);
            }
        } else {
            let folder: PathBuf = safe::known(if from == 1 { &FOLDERID_Startup } else { &FOLDERID_CommonStartup }).unwrap_or_default();
            for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                if !name.eq_ignore_ascii_case("desktop.ini") {
                    let path = f.path().to_string_lossy().to_string();
                    add(name, path.clone(), path);
                }
            }
        }
    }
    out.sort_by_cached_key(|e| (e.shared(), e.name.to_lowercase()));
    out
}

pub fn admin() -> bool {
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Lets it start with Windows or not.
pub fn set(e: &Entry, on: bool) -> Result<(), String> {
    let p = &PLACES[e.from];
    write(p.root, &format!(r"{NOTES}\{}", p.notes), &e.id, on)
}

fn write(root: HKEY, key: &str, id: &str, on: bool) -> Result<(), String> {
    let before = values(root, key).into_iter().find(|n| n.0.eq_ignore_ascii_case(id)).map(|n| n.2);
    let new = note(before.as_deref(), on, disk::now());
    unsafe {
        let mut h = HKEY::default();
        let r = RegCreateKeyExW(root, wide(key).ptr(), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE | KEY_WOW64_64KEY, None, &mut h, None);
        let r = r.ok().and_then(|_| {
            let r = RegSetValueExW(h, wide(id).ptr(), None, REG_BINARY, Some(&new)).ok();
            _ = RegCloseKey(h);
            r
        });
        r.map_err(|e| if e.code() == E_ACCESSDENIED { "This needs administrator rights.".into() } else { format!("Windows refused: {}", e.message()) })
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_written_like_windows_does() {
        let now = 0x01DA_1234_5678_9ABCu64 as i64;
        assert_eq!(note(None, true, now), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(note(None, false, now), [3, 0, 0, 0, 0xBC, 0x9A, 0x78, 0x56, 0x34, 0x12, 0xDA, 0x01]);
        let off = note(Some(&[6; 12]), false, now);
        assert_eq!((off[0], &off[1..4]), (7, &[0u8; 3][..]));
        assert_eq!(note(Some(&off), true, now), [6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(note(Some(&[]), true, now)[0], 2);
        for (kind, on) in [(2, true), (3, false), (6, true), (7, false), (0, true)] {
            assert_eq!(allows(Some(&[kind, 0, 0, 0])), on);
        }
        assert!(allows(None) && allows(Some(&[])));
    }

    #[test]
    fn switching_can_be_undone() {
        // A key of our own, far from the real ones.
        let key = format!(r"Software\GroundswellTest\{}", std::process::id());
        let read = || values(HKEY_CURRENT_USER, &key).into_iter().find(|v| v.0 == "Some Program").map(|v| (v.1, v.2));
        assert_eq!(read(), None);
        write(HKEY_CURRENT_USER, &key, "Some Program", false).unwrap();
        let (kind, off) = read().unwrap();
        assert_eq!((kind, off.len(), off[0]), (REG_BINARY.0, 12, 3));
        assert!(off[4..] != [0; 8]);
        write(HKEY_CURRENT_USER, &key, "Some Program", true).unwrap();
        assert_eq!(read().unwrap().1, [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        unsafe {
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(&key).ptr());
            // Goes only when nothing else is in it.
            _ = RegDeleteKeyW(HKEY_CURRENT_USER, windows::core::w!(r"Software\GroundswellTest"));
        }
        assert_eq!(read(), None);
    }

    #[test]
    fn the_program_is_found_in_its_line() {
        let is = |p: &'static str| move |s: &str| s == p;
        assert_eq!(program(r#""C:\A b\c.exe" --quiet"#, |_| false), r"C:\A b\c.exe");
        assert_eq!(program(r"C:\A b\c.exe /x y", is(r"C:\A b\c.exe")), r"C:\A b\c.exe");
        assert_eq!(program(r"C:\A b\c /x", is(r"C:\A b\c.exe")), r"C:\A b\c.exe");
        assert_eq!(program(r"C:\gone b\c.exe /x", |_| false), r"C:\gone b\c.exe");
        assert_eq!(program("tool /x", |_| false), "tool");
        assert_eq!(program("", |_| false), "");
    }

    #[test]
    fn the_list_can_be_read() {
        for e in list() {
            assert!(!e.name.is_empty() && !e.id.is_empty());
        }
    }
}
