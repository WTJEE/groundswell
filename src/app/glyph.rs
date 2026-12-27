//! Our own icons: folders, papers and drives in graphite and in the light of the dust, and
//! the programs of Groundswell. They are drawn for every size anew so that they are sharp.
//! Other programs keep the icons they came with.

use super::files::kinds::{self, Group};
use crate::ui::accent;
use gpui::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

/// Colours between the one of the dust and another one, as SVG wants them.
fn shade(to: u32, part: f32) -> String {
    let (a, b) = (accent(), to);
    let c = [16, 8, 0].map(|s| {
        let (a, b) = ((a >> s & 255) as f32, (b >> s & 255) as f32);
        (a + (b - a) * part) as u8
    });
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Two waves of points, the sign of the house.
fn dust(x: f32, y: f32, wide: f32, light: f32) -> String {
    let mut out = String::new();
    for (row, dim) in [(0, 1.), (1, 0.62), (2, 0.34)] {
        for i in 0..9 {
            let t = i as f32 / 8.;
            let up = (t * 6.6 + 0.5 - row as f32 * 0.7).sin() * 2.3 * (1. - 0.2 * row as f32);
            out += &format!(r##"<circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="#fff" opacity="{:.2}"/>"##, x + wide * t, y + row as f32 * 5. - up, 0.95 - 0.12 * row as f32, light * dim * (0.55 + 0.45 * (t * 3.2).sin().abs()));
        }
    }
    out
}

fn folder(sign: &str, small: bool) -> String {
    let (back, top, low, edge) = (shade(0x0A1630, 0.52), shade(0xFFFFFF, 0.16), shade(0x0A1838, 0.36), shade(0xFFFFFF, 0.55));
    // At the size of a line of text, points would only be noise.
    let by = if small { 1.04 } else { 0.82 };
    let mark = if !sign.is_empty() {
        format!(r##"<g fill="none" stroke="#fff" stroke-opacity=".92" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round" transform="translate({} {}) scale({by})">{sign}</g>"##, if small { 2.6 } else { 2.2 }, 32. - 12. * by, 37.2 - 12. * by)
    } else if small {
        String::new()
    } else {
        dust(15., 37., 34., 0.85)
    };
    format!(
        r##"<defs><linearGradient id="f" x1="0" y1="0" x2="0.25" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{low}"/></linearGradient></defs>
        <path d="M5 16.500A5.500 5.500 0 0 1 10.500 11h12.200a5 5 0 0 1 3.800 1.800l3 3.500a3 3 0 0 0 2.300 1.100h21.700A5.500 5.500 0 0 1 59 22.900V44H5z" fill="{back}"/>
        <path d="M5 27a5.500 5.500 0 0 1 5.500-5.500h43A5.500 5.500 0 0 1 59 27v20.500a5.500 5.500 0 0 1-5.500 5.500h-43A5.500 5.500 0 0 1 5 47.500z" fill="url(#f)"/>
        <path d="M8.200 22.900a4.800 4.800 0 0 1 2.300-.6h43a4.800 4.800 0 0 1 2.300.6" fill="none" stroke="{edge}" stroke-width="1.300" stroke-linecap="round" stroke-opacity=".75"/>{mark}"##
    )
}

/// A sheet with a sign on it, or words if there is no sign for the kind.
fn paper(sign: &str, tint: Option<u32>, small: bool) -> String {
    let light = tint.map_or_else(|| shade(0xFFFFFF, 0.12), |t| format!("#{t:06X}"));
    let wide = if small { 3. } else { 2.1 };
    // In a line of text it has to stand out from the ground by itself.
    let (pale, deep) = if small { ("#566072", "#394150") } else { ("#3F4654", "#262B34") };
    format!(
        r##"<defs><linearGradient id="p" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{pale}"/><stop offset="1" stop-color="{deep}"/></linearGradient></defs>
        <path d="M12 10.500A5.500 5.500 0 0 1 17.500 5H37l15 15v33.500a5.500 5.500 0 0 1-5.500 5.500h-29a5.500 5.500 0 0 1-5.500-5.500z" fill="url(#p)"/>
        <path d="M12.700 10.500a4.800 4.800 0 0 1 4.800-4.800H36.700L51.300 20.300V53.500a4.800 4.800 0 0 1-4.800 4.800h-29a4.800 4.800 0 0 1-4.800-4.800z" fill="none" stroke="#fff" stroke-opacity=".17" stroke-width="1.400"/>
        <path d="M37 5l15 15H40.500A3.500 3.500 0 0 1 37 16.500z" fill="{light}" fill-opacity=".85"/>
        <g fill="none" stroke="{light}" stroke-width="{wide}" stroke-linecap="round" stroke-linejoin="round" transform="translate(18.500 25.500) scale(1.120)">{sign}</g>"##
    )
}

/// A drive in graphite, with a light and a wave of dust on it.
fn drive(loose: bool, small: bool) -> String {
    let light = shade(0xFFFFFF, 0.25);
    let ground = r##"<defs><linearGradient id="d" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#444C5A"/><stop offset="1" stop-color="#23272F"/></linearGradient></defs>"##;
    if loose {
        return format!(r##"{ground}<rect x="23" y="5" width="18" height="15" rx="2.500" fill="#2B313B" stroke="#fff" stroke-opacity=".3" stroke-width="1.400"/><rect x="16.700" y="18.700" width="30.600" height="40.600" rx="7" fill="url(#d)" stroke="#fff" stroke-opacity=".2" stroke-width="1.400"/><circle cx="32" cy="30" r="{}" fill="{light}"/>"##, if small { 4.5 } else { 3. });
    }
    let mark = if small { String::new() } else { dust(13., 27., 38., 0.7) };
    format!(r##"{ground}<rect x="4.700" y="15.700" width="54.600" height="33.600" rx="7.500" fill="url(#d)" stroke="#fff" stroke-opacity=".2" stroke-width="1.400"/><path d="M5 41h54" stroke="#0B0D11" stroke-opacity=".55" stroke-width="1.600"/><circle cx="50.500" cy="45" r="{}" fill="{light}"/>{mark}"##, if small { 3. } else { 2. })
}

/// A program of ours: a dark tile with the dust rolling along its foot.
fn tile(name: &str, small: bool) -> String {
    let (top, light) = (shade(0xFFFFFF, 0.62), shade(0xFFFFFF, 0.1));
    let mark = match name {
        // Four bars, as high as four processors are busy.
        "gauge" => [(14.5, 24.), (24.5, 34.), (34.5, 19.), (44.5, 28.)].iter().map(|(x, h)| format!(r##"<rect x="{x}" y="{}" width="{}" height="{h}" rx="2.800" fill="url(#t)"/>"##, 47. - h, if small { 6.5 } else { 5.6 })).collect::<String>(),
        // Light that is left where something was wiped away.
        _ => format!(r##"<path d="M27 11.500c1.600 9.800 4.400 12.600 14.200 14.200-9.800 1.600-12.600 4.400-14.200 14.200-1.600-9.800-4.400-12.600-14.200-14.200 9.800-1.600 12.600-4.400 14.200-14.200zM45 31.500c.9 5.300 2.400 6.800 7.700 7.700-5.300.9-6.800 2.400-7.700 7.700-.9-5.300-2.400-6.800-7.700-7.700 5.300-.9 6.800-2.400 7.700-7.700z" fill="url(#t)"/>"##),
    };
    let sea = if small { String::new() } else { dust(11.5, 46.5, 41., 0.8).replace("#fff", &light) };
    format!(
        r##"<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2E3541"/><stop offset="1" stop-color="#14171D"/></linearGradient><linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{light}"/></linearGradient></defs>
        <rect x="4" y="4" width="56" height="56" rx="14.500" fill="url(#g)"/><rect x="4.700" y="4.700" width="54.600" height="54.600" rx="13.800" fill="none" stroke="#fff" stroke-opacity=".17" stroke-width="1.400"/>{sea}{mark}"##
    )
}

/// A sign on 24 points of width and height.
fn sign(name: &str) -> &'static str {
    match name {
        "picture" | "image" => r#"<path d="M3 19.500l6-7.500 4.200 5 3-3.500 5 6z"/><circle cx="16.500" cy="7" r="2.200"/>"#,
        "video" | "film" => r#"<path d="M7.500 4.800v14.400L20 12z" />"#,
        "sound" | "songs" => r#"<path d="M9 18V6l10-2v12"/><circle cx="6.300" cy="18" r="2.700"/><circle cx="16.300" cy="16" r="2.700"/>"#,
        "text" => r#"<path d="M4 5h16M4 10.500h16M4 16h9.500"/>"#,
        "code" => r#"<path d="M8 6l-5.500 6L8 18M16 6l5.500 6L16 18"/>"#,
        "settings" => r#"<path d="M3 7.500h9M17 7.500h4M3 16.500h4M12 16.500h9"/><circle cx="14.500" cy="7.500" r="2.500"/><circle cx="9.500" cy="16.500" r="2.500"/>"#,
        "table" => r#"<rect x="3" y="4.500" width="18" height="15" rx="2"/><path d="M3 9.700h18M3 14.600h18M10 4.500v15"/>"#,
        "slides" => r#"<path d="M4 19V12M10 19V5M16 19v-9M21.500 19H2.500"/>"#,
        "book" | "file" => r#"<path d="M12 6.500C9.500 4.700 6 4.500 3 5v13c3-.5 6.500-.3 9 1.500 2.500-1.800 6-2 9-1.500V5c-3-.5-6.500-.3-9 1.500zM12 6.500v13"/>"#,
        "archive" => r#"<path d="M12 3v2M12 8v2M12 13v1.500"/><rect x="9.500" y="14.500" width="5" height="6" rx="1.600"/>"#,
        "disk" => r#"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2.600"/>"#,
        "font" => r#"<path d="M4 19.500 11 4h1.500l7 15.500M6.800 13.700h10"/>"#,
        "data" => r#"<ellipse cx="12" cy="5.500" rx="8" ry="2.800"/><path d="M4 5.500v13c0 1.500 3.600 2.800 8 2.800s8-1.300 8-2.800v-13M4 12c0 1.500 3.600 2.800 8 2.800s8-1.300 8-2.800"/>"#,
        "model" => r#"<path d="M12 2.800 20.500 7.500v9.300L12 21.500l-8.500-4.700V7.500zM3.500 7.500 12 12.200l8.500-4.700M12 12.200v9.300"/>"#,
        "gear" => r#"<circle cx="12" cy="12" r="3.200"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.700 5.700l2.100 2.100M16.200 16.200l2.100 2.100M18.300 5.700l-2.100 2.100M7.800 16.200l-2.100 2.100"/>"#,
        "program" => r#"<rect x="3" y="4.500" width="18" height="15" rx="2.500"/><path d="M3 9h18M6.200 6.800h.1"/>"#,
        "download" => r#"<path d="M12 3.500v12M6.500 10.500 12 16l5.500-5.500M4.500 20.500h15"/>"#,
        "desktop" => r#"<rect x="2.500" y="4" width="19" height="12.500" rx="2"/><path d="M8.500 20.500h7M12 16.500v4"/>"#,
        "home" => r#"<path d="M4 11 12 4l8 7v8.500h-5.500v-5.500h-5v5.500H4z"/>"#,
        _ => "",
    }
}

/// Which sign a file gets, and its own colour if it has one that everybody knows.
fn of(ext: &str) -> (&'static str, Option<u32>) {
    match ext {
        "pdf" => ("text", Some(0xFF7A6B)),
        "xls" | "xlsx" | "ods" | "csv" | "tsv" => ("table", Some(0x5FD3A2)),
        "ppt" | "pptx" | "odp" => ("slides", Some(0xF6AE6B)),
        "epub" | "mobi" => ("book", None),
        "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "log" | "tex" | "srt" | "vtt" => ("text", None),
        "ini" | "cfg" | "conf" | "env" | "properties" | "editorconfig" | "toml" | "yml" | "yaml" | "reg" => ("settings", None),
        "svg" => ("picture", None),
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "tgz" | "jar" | "cab" => ("archive", Some(0xF2C66D)),
        "iso" | "img" | "vhd" | "vhdx" => ("disk", None),
        "ttf" | "otf" | "woff" | "woff2" => ("font", None),
        "db" | "sqlite" | "sqlite3" | "dat" | "bin" | "idx" => ("data", None),
        "blend" | "obj" | "fbx" | "stl" | "gltf" | "glb" | "rbxl" | "rbxm" | "step" | "3mf" | "schem" => ("model", None),
        "dll" | "sys" | "ocx" => ("gear", None),
        "torrent" | "tmp" | "part" | "crdownload" => ("download", None),
        "mid" | "midi" => ("sound", None),
        _ => match kinds::group(ext) {
            Group::Picture => ("picture", None),
            Group::Video => ("video", None),
            Group::Sound => ("sound", None),
            Group::Text => ("code", None),
            Group::Paper => ("text", None),
            Group::Program => ("program", None),
            Group::Other => ("", None),
        },
    }
}

/// What an icon is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum For {
    /// With the sign of a place, if it is one that everybody has.
    Folder(&'static str),
    File(&'static str, Option<u32>),
    /// One that can be pulled out or not.
    Drive(bool),
    /// A program of Groundswell, by its symbol.
    Own(&'static str),
}

impl For {
    pub fn file(ext: &str) -> Self {
        let (sign, tint) = of(ext);
        Self::File(sign, tint)
    }

    /// For a file by its whole path, unless it is a program, which has its own.
    pub fn document(path: &str) -> Option<Self> {
        let ext = Path::new(path).extension()?.to_string_lossy().to_lowercase();
        (kinds::group(&ext) != Group::Program).then(|| Self::file(&ext))
    }

    fn svg(self, small: bool) -> String {
        let body = match self {
            Self::Folder(place) => folder(sign(place), small),
            Self::Own("folder") => folder("", small),
            Self::Own(name) => tile(name, small),
            Self::Drive(loose) => drive(loose, small),
            Self::File(s, tint) => paper(sign(s), tint, small),
        };
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">{body}</svg>"#)
    }
}

type Made = HashMap<(For, u32, u32), Option<Arc<RenderImage>>>;

/// The icon with this many pixels, in the colour that is chosen now.
pub fn drawn(drawer: &SvgRenderer, what: For, pixels: u32) -> Option<Arc<RenderImage>> {
    static MADE: LazyLock<Mutex<Made>> = LazyLock::new(Mutex::default);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let draw = || {
        let svg = drawer.parse_svg(what.svg(pixels < 30).as_bytes()).ok()?;
        let side = DevicePixels(pixels.max(8) as i32);
        drawer.render_parsed(&svg, SvgSize::ExactSize(size(side, side))).ok()
    };
    made.entry((what, pixels, accent())).or_insert_with(draw).clone()
}

/// The icon as large as this, sharp also while it does not grow or shrink.
pub fn icon(what: For, side: Pixels) -> impl IntoElement {
    let paint = move |b: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
        let k = window.scale_factor();
        let want = f32::from(b.size.width) * k;
        let whole = (want - want.round()).abs() < 0.02;
        // On its way from one size to another, a large one is made smaller.
        let Some(p) = drawn(&cx.svg_renderer(), what, if whole { want.round() as u32 } else { 96 }) else { return };
        let snap = |v: Pixels| if whole { px((f32::from(v) * k).round() / k) } else { v };
        let b = Bounds::new(point(snap(b.origin.x), snap(b.origin.y)), b.size);
        _ = window.paint_image(b, b, Corners::default(), p, 0, false);
    };
    canvas(|_, _, _| (), paint).size(side).flex_none()
}

#[cfg(test)]
mod tests {
    use super::{For, drawn};
    use gpui::SvgRenderer;
    use std::sync::Arc;

    #[test]
    fn every_kind_has_an_icon_that_can_be_drawn() {
        let drawer = SvgRenderer::new(Arc::new(()));
        let files = ["png", "mp4", "mp3", "txt", "rs", "toml", "xlsx", "pptx", "epub", "zip", "iso", "ttf", "db", "stl", "dll", "exe", "part", "xyz", ""].map(For::file);
        for what in files.into_iter().chain(["", "home", "desktop", "file", "download", "image", "songs", "film"].map(For::Folder)).chain([For::Drive(true), For::Drive(false), For::Own("gauge"), For::Own("trash"), For::Own("folder")]) {
            for n in [18, 72] {
                let p = drawn(&drawer, what, n).expect("an icon");
                assert_eq!(p.size(0).width.0, n as i32);
                assert!(p.as_bytes(0).unwrap().chunks_exact(4).any(|p| p[3] > 200));
            }
        }
    }

    #[test]
    #[ignore = "writes our icons as files into the folder GROUNDSWELL_ICONS"]
    fn as_files() {
        let to = std::path::PathBuf::from(std::env::var_os("GROUNDSWELL_ICONS").expect("a folder"));
        let drawer = SvgRenderer::new(Arc::new(()));
        for (name, symbol) in [("Files", "folder"), ("Tasks", "gauge"), ("Cleaner", "trash")] {
            for n in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
                let p = drawn(&drawer, For::Own(symbol), n).unwrap();
                let rgba = p.as_bytes(0).unwrap().chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
                image::RgbaImage::from_raw(n, n, rgba).unwrap().save(to.join(format!("{name}-{n}.png"))).unwrap();
            }
        }
    }
}
