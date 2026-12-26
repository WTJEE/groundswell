//! What files are called, how large and how old they are, in words.

use crate::day;
use std::borrow::Cow;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// What can be done with a kind of file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Picture,
    Video,
    Sound,
    /// Can be read as it is.
    Text,
    Paper,
    /// Each one has an icon of its own.
    Program,
    Other,
}

use Group::*;

fn known(ext: &str) -> Option<(Group, &'static str)> {
    Some(match ext {
        "jpg" | "jpeg" | "jfif" => (Picture, "JPEG image"),
        "png" => (Picture, "PNG image"),
        "gif" => (Picture, "GIF image"),
        "webp" => (Picture, "WebP image"),
        "bmp" => (Picture, "Bitmap image"),
        "heic" | "heif" => (Picture, "HEIC image"),
        "avif" => (Picture, "AVIF image"),
        "tif" | "tiff" => (Picture, "TIFF image"),
        "psd" => (Picture, "Photoshop image"),
        "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "raf" | "rw2" => (Picture, "Raw photo"),
        "svg" => (Text, "SVG image"),
        "mp4" | "m4v" => (Video, "MP4 video"),
        "mkv" => (Video, "MKV video"),
        "mov" => (Video, "QuickTime video"),
        "webm" => (Video, "WebM video"),
        "avi" | "wmv" | "flv" | "mpg" | "mpeg" => (Video, "Video"),
        "mp3" => (Sound, "MP3 audio"),
        "flac" => (Sound, "FLAC audio"),
        "wav" => (Sound, "WAV audio"),
        "m4a" | "aac" => (Sound, "AAC audio"),
        "ogg" | "opus" | "wma" | "aiff" => (Sound, "Audio"),
        "mid" | "midi" => (Other, "MIDI music"),
        "txt" => (Text, "Text document"),
        "md" => (Text, "Markdown document"),
        "log" => (Text, "Log"),
        "csv" | "tsv" => (Text, "Table"),
        "json" | "jsonc" | "json5" => (Text, "JSON file"),
        "xml" => (Text, "XML file"),
        "yml" | "yaml" => (Text, "YAML file"),
        "toml" => (Text, "TOML file"),
        "ini" | "cfg" | "conf" | "env" | "properties" | "editorconfig" => (Text, "Settings"),
        "rs" => (Text, "Rust code"),
        "py" | "pyw" => (Text, "Python code"),
        "js" | "mjs" | "cjs" | "jsx" => (Text, "JavaScript code"),
        "ts" | "tsx" | "mts" => (Text, "TypeScript code"),
        "java" => (Text, "Java code"),
        "kt" | "kts" => (Text, "Kotlin code"),
        "groovy" | "gradle" => (Text, "Groovy code"),
        "c" | "h" => (Text, "C code"),
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => (Text, "C++ code"),
        "cs" => (Text, "C# code"),
        "go" => (Text, "Go code"),
        "php" => (Text, "PHP code"),
        "rb" => (Text, "Ruby code"),
        "swift" => (Text, "Swift code"),
        "lua" => (Text, "Lua code"),
        "sql" => (Text, "SQL code"),
        "html" | "htm" => (Text, "Web page"),
        "css" | "scss" | "sass" | "less" => (Text, "Style sheet"),
        "vue" | "svelte" | "astro" => (Text, "Web component"),
        "sh" | "bash" | "zsh" | "fish" => (Text, "Shell script"),
        "ps1" | "psm1" => (Text, "PowerShell script"),
        "bat" | "cmd" => (Text, "Batch script"),
        "reg" => (Text, "Registry entries"),
        "gitignore" | "gitattributes" | "lock" | "diff" | "patch" | "srt" | "vtt" | "tex" | "glsl" | "hlsl" | "wgsl" => (Text, "Text"),
        "pdf" => (Paper, "PDF document"),
        "doc" | "docx" | "odt" | "rtf" => (Paper, "Word document"),
        "xls" | "xlsx" | "ods" => (Paper, "Spreadsheet"),
        "ppt" | "pptx" | "odp" => (Paper, "Presentation"),
        "epub" => (Paper, "Book"),
        "exe" => (Program, "Program"),
        "msi" => (Program, "Installer"),
        "lnk" => (Program, "Shortcut"),
        "url" => (Program, "Web link"),
        "ico" | "cur" => (Program, "Icon"),
        "scr" => (Program, "Screen saver"),
        "dll" => (Other, "Library"),
        "sys" => (Other, "Driver"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "tgz" => (Other, "Archive"),
        "jar" => (Other, "Java archive"),
        "iso" | "img" | "vhd" | "vhdx" => (Other, "Disk image"),
        "ttf" | "otf" | "woff" | "woff2" => (Other, "Font"),
        "db" | "sqlite" | "sqlite3" => (Other, "Database"),
        "blend" | "obj" | "fbx" | "stl" | "gltf" | "glb" => (Other, "3D model"),
        "torrent" => (Other, "Torrent"),
        "tmp" | "part" | "crdownload" => (Other, "Unfinished file"),
        "" => (Other, "File"),
        _ => return None,
    })
}

pub fn name(ext: &str) -> Cow<'static, str> {
    known(ext).map_or_else(|| format!("{} file", ext.to_uppercase()).into(), |k| k.1.into())
}

pub fn group(ext: &str) -> Group {
    known(ext).map_or(Other, |k| k.0)
}

/// Kinds that Windows can show a small picture of.
pub fn has_inside(ext: &str) -> bool {
    matches!(group(ext), Picture | Video | Sound) || matches!(ext, "pdf")
}

pub fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let (mut n, mut unit) = (bytes as f64 / 1024., 0);
    while n >= 999.5 && unit < 4 {
        n /= 1024.;
        unit += 1;
    }
    let unit = ["KB", "MB", "GB", "TB", "PB"][unit];
    if n < 9.95 { format!("{n:.1} {unit}") } else { format!("{n:.0} {unit}") }
}

/// 12345 as "12 345".
pub fn count(n: usize) -> String {
    let s = n.to_string();
    let parts: Vec<&str> = s.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    parts.join("\u{2009}")
}

pub fn items(n: usize) -> String {
    format!("{} item{}", count(n), if n == 1 { "" } else { "s" })
}

/// Counted as Windows does, in the time of this place.
pub fn when(time: u64) -> String {
    if time == 0 {
        return String::new();
    }
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let done = unsafe {
        let t = FILETIME { dwLowDateTime: time as u32, dwHighDateTime: (time >> 32) as u32 };
        FileTimeToSystemTime(&t, &mut utc).and_then(|_| SystemTimeToTzSpecificLocalTime(None, &utc, &mut here))
    };
    match (done, (here.wMonth as usize).checked_sub(1).and_then(|m| day::MONTHS.get(m))) {
        (Ok(_), Some(month)) => format!("{} {} {}, {:02}:{:02}", here.wDay, &month[..3], here.wYear, here.wHour, here.wMinute),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{count, group, name, size, when, Group};

    #[test]
    fn sizes_in_words() {
        assert_eq!([0, 999, 1000, 1536, 10_240, 1_048_064, 5 << 30].map(size), ["0 B", "999 B", "1.0 KB", "1.5 KB", "10 KB", "1.0 MB", "5.0 GB"]);
        assert_eq!([7, 1234, 100_000].map(count), ["7", "1\u{2009}234", "100\u{2009}000"]);
    }

    #[test]
    fn kinds_have_names() {
        assert_eq!((name("jpg"), name("xyz"), name("")), ("JPEG image".into(), "XYZ file".into(), "File".into()));
        assert_eq!((group("ts"), group("avi"), group("exe")), (Group::Text, Group::Video, Group::Program));
    }

    #[test]
    fn times_in_words() {
        assert_eq!(when(0), "");
        // 1 January 2020, noon in Greenwich, which is the same year everywhere but on a few islands.
        assert!(when(132_223_536_000_000_000).contains("Jan 2020"));
    }
}
