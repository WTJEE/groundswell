//! Folders open in our Files instead of the Explorer, for as long as the bar is there.
//!
//! This is written in the part of the registry that belongs to the user, and taken out again
//! when the bar ends, by the guard if need be. So folders open as before without Groundswell.
//! The command itself is kept in memory only: if the computer goes off all at once, Windows
//! forgets it, and the word that is left behind means the Explorer again.

use super::wide;
use std::ffi::c_void;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

const CLASSES: &str = r"Software\Classes";
/// Folders and whole drives.
const KINDS: [&str; 2] = ["Directory", "Drive"];
/// Says which of our processes wrote it.
const MARK: &str = "Groundswell";
/// The word that was there before, which may be none. It stands beside ours and outlives it.
const BEFORE: &str = "GroundswellBefore";

fn read(key: &str, name: &str) -> Option<String> {
    let mut room = [0u16; 2048];
    let mut size = size_of_val(&room) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).ptr(), wide(name).ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(room.as_mut_ptr() as *mut c_void), Some(&mut size)) };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&room[..(size as usize / 2).saturating_sub(1)]))
}

fn write(key: &str, name: &str, text: &str) -> bool {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).ptr(), wide(name).ptr(), REG_SZ.0, Some(text.as_ptr() as *const c_void), text.len() as u32 * 2) == ERROR_SUCCESS }
}

/// Makes a key that is gone when the computer starts anew.
fn brief(key: &str) -> bool {
    let mut h = HKEY::default();
    unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, wide(key).ptr(), None, PCWSTR::null(), REG_OPTION_VOLATILE, KEY_WRITE, None, &mut h, None) == ERROR_SUCCESS && RegCloseKey(h) == ERROR_SUCCESS }
}

fn erase(key: &str, name: &str) {
    unsafe { _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).ptr(), wide(name).ptr()) };
}

fn is_there(key: &str) -> bool {
    let mut h = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(key).ptr(), None, KEY_READ, &mut h) == ERROR_SUCCESS && RegCloseKey(h) == ERROR_SUCCESS }
}

fn open_in(classes: &str, exe: &str, me: u32) {
    for kind in KINDS {
        let (shell, open) = (format!(r"{classes}\{kind}\shell"), format!(r"{classes}\{kind}\shell\open"));
        if read(&open, MARK).is_none() {
            // Another file manager was here first, and it stays.
            if is_there(&open) {
                continue;
            }
            // It is there already if the computer went off before it could be put back.
            if read(&shell, BEFORE).is_none() && !write(&shell, BEFORE, &read(&shell, "").unwrap_or_default()) {
                continue;
            }
        }
        let command = format!(r"{open}\command");
        // First the command and last the word that makes Windows use it.
        if brief(&open) && write(&open, MARK, &me.to_string()) && brief(&command) && write(&command, "", &format!("\"{exe}\" --files --front \"%1\"")) {
            write(&shell, "", "open");
        }
    }
}

/// Undoes it. With `whose` only if that process did it, and not one that came later.
fn close_in(classes: &str, whose: Option<u32>) {
    for kind in KINDS {
        let (shell, open) = (format!(r"{classes}\{kind}\shell"), format!(r"{classes}\{kind}\shell\open"));
        let mark = read(&open, MARK);
        if mark.is_none() && is_there(&open) || mark.is_some_and(|m| whose.is_some_and(|w| m != w.to_string())) {
            continue;
        }
        let Some(before) = read(&shell, BEFORE) else { continue };
        // Another word than ours has been chosen since, and stays.
        if read(&shell, "").as_deref() == Some("open") {
            if before.is_empty() {
                erase(&shell, "");
            } else {
                write(&shell, "", &before);
            }
        }
        unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(&open).ptr()) };
        erase(&shell, BEFORE);
    }
}

/// Tests have a home of their own and leave the real one alone.
fn mine() -> bool {
    !super::desk::looking_only() && std::env::var_os("GROUNDSWELL_HOME").is_none()
}

/// Whether folders open in our Files from now on.
pub fn set(on: bool) {
    if !mine() {
        return;
    }
    if !on {
        close_in(CLASSES, None);
    } else if let Ok(exe) = std::env::current_exe() {
        open_in(CLASSES, &exe.display().to_string(), std::process::id());
    }
}

/// Puts back what a process that has ended left behind.
pub fn after(pid: Option<u32>) {
    if mine() {
        close_in(CLASSES, pid);
    }
}

/// Whether this is the Task Manager of Windows, by what the bar or the menu would open.
pub fn is_task_manager(what: &str) -> bool {
    let last = what.rsplit(['\\', '!']).next().unwrap_or(what);
    // The number is what Windows makes of the place of the program.
    ["Taskmgr.exe", "Task Manager.lnk", "Microsoft.AutoGenerated.{923DD477-5846-686B-A659-0FCCD73851A8}"].iter().any(|n| last.eq_ignore_ascii_case(n))
}

/// Whether this is the Explorer itself, by what the bar or the menu would open.
pub fn is_explorer(what: &str) -> bool {
    let last = what.rsplit(['\\', '!']).next().unwrap_or(what);
    ["Microsoft.Windows.Explorer", "explorer.exe", "File Explorer.lnk"].iter().any(|n| last.eq_ignore_ascii_case(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_open_as_before_afterwards() {
        let root = format!(r"Software\GroundswellTest{}", std::process::id());
        let all = format!(r"{root}\Classes");
        let (shell, open) = (format!(r"{all}\Directory\shell"), format!(r"{all}\Directory\shell\open"));
        // Nobody chose anything before.
        open_in(&all, r"C:\a b\g.exe", 7);
        assert_eq!(read(&shell, "").as_deref(), Some("open"));
        assert_eq!(read(&format!(r"{open}\command"), "").as_deref(), Some(r#""C:\a b\g.exe" --files --front "%1""#));
        // The next one takes over, and the guard of the first one leaves that alone.
        open_in(&all, r"C:\new.exe", 8);
        close_in(&all, Some(7));
        assert_eq!(read(&format!(r"{open}\command"), "").as_deref(), Some(r#""C:\new.exe" --files --front "%1""#));
        close_in(&all, Some(8));
        assert!(read(&shell, "").is_none() && !is_there(&open));
        // Somebody had chosen another word.
        write(&shell, "", "find");
        open_in(&all, "g.exe", 7);
        open_in(&all, "g.exe", 7);
        assert_eq!(read(&shell, "").as_deref(), Some("open"));
        close_in(&all, None);
        assert_eq!(read(&shell, "").as_deref(), Some("find"));
        // The computer went off all at once, which leaves only the word.
        open_in(&all, "g.exe", 7);
        unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(&open).ptr()) };
        open_in(&all, "g.exe", 9);
        assert_eq!(read(&shell, "").as_deref(), Some("open"));
        unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(&open).ptr()) };
        close_in(&all, Some(9));
        assert!(read(&shell, "").as_deref() == Some("find") && read(&shell, BEFORE).is_none());
        // Another file manager stays. It has a place of its own here, because an app container
        // does not let a lasting key follow a brief one of the same name.
        let all = format!(r"{root}\Others");
        let (shell, open) = (format!(r"{all}\Directory\shell"), format!(r"{all}\Directory\shell\open"));
        write(&shell, "", "find");
        write(&format!(r"{open}\command"), "", "other.exe");
        open_in(&all, "g.exe", 7);
        close_in(&all, None);
        assert_eq!((read(&shell, "").as_deref(), read(&format!(r"{open}\command"), "").as_deref()), (Some("find"), Some("other.exe")));
        unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(&root).ptr()) };
    }

    #[test]
    fn the_explorer_is_known() {
        for w in [r"C:\Windows\System32\Taskmgr.exe", r"shell:AppsFolder\Microsoft.AutoGenerated.{923DD477-5846-686B-A659-0FCCD73851A8}"] {
            assert!(super::is_task_manager(w) && !super::is_explorer(w), "{w}");
        }
        for w in [r"shell:AppsFolder\Microsoft.Windows.Explorer", r"C:\Windows\explorer.exe", r"C:\x\TaskBar\File Explorer.lnk"] {
            assert!(is_explorer(w), "{w}");
        }
        assert!(!is_explorer(r"C:\Windows\explorer.exe\x") && !is_explorer("iexplorer.exe") && !is_explorer(r"C:\Users"));
    }
}
