use gpui::*;
use std::borrow::Cow;

/// Hand-drawn 24 px icon set, compiled into the binary.
pub struct Icons;

const STROKE: &str = r#"fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round""#;

fn body(name: &str) -> Option<(bool, &'static str)> {
    Some(match name {
        "home" => (false, r#"<path d="M4 11.2 12 4.5l8 6.7V19a1.2 1.2 0 0 1-1.2 1.2H15v-5.4H9v5.4H5.200A1.200 1.200 0 0 1 4 19z"/>"#),
        "search" => (false, r#"<circle cx="10.800" cy="10.800" r="6.300"/><path d="m15.500 15.500 4.500 4.500"/>"#),
        "songs" => (false, r#"<circle cx="7" cy="17.500" r="2.700"/><circle cx="17" cy="15.500" r="2.700"/><path d="M9.700 17.500V6.200l10-2v11.300"/>"#),
        "albums" => (false, r#"<circle cx="12" cy="12" r="8.300"/><circle cx="12" cy="12" r="2.300"/><path d="M12 6.600a5.400 5.400 0 0 1 5.400 5.400"/>"#),
        "artists" => (false, r#"<circle cx="12" cy="8.200" r="3.900"/><path d="M4.800 20c.7-4 3.600-5.900 7.200-5.900s6.500 1.900 7.200 5.900"/>"#),
        "heart" => (false, r#"<path d="M12 19.800C5.600 15.600 3.700 12.400 3.700 9.300a4.300 4.300 0 0 1 8.300-1.600 4.300 4.300 0 0 1 8.300 1.600c0 3.100-1.900 6.300-8.300 10.500z"/>"#),
        "heart-on" => (true, r#"<path d="M12 20.700C5.200 16.300 2.900 12.900 2.900 9.300a5.100 5.100 0 0 1 9.100-3.100 5.100 5.100 0 0 1 9.100 3.100c0 3.600-2.300 7-9.100 11.400z"/>"#),
        "download" => (false, r#"<path d="M12 4v11M7.500 10.800 12 15.300l4.500-4.500M4.800 19.800h14.400"/>"#),
        "sound" => (false, r#"<path d="M6 4v5M6 14v6M12 4v9M12 18v2M18 4v2.500M18 11.500V20"/><circle cx="6" cy="11.500" r="2.200"/><circle cx="12" cy="15.500" r="2.200"/><circle cx="18" cy="9" r="2.200"/>"#),
        "sliders" => (false, r#"<path d="M4 7h9M18.500 7H20M4 17h1.500M11 17h9"/><circle cx="15.700" cy="7" r="2.600"/><circle cx="8.300" cy="17" r="2.600"/>"#),
        "play" => (true, r#"<path stroke="black" stroke-width="2.2" stroke-linejoin="round" d="M7.4 5.200v13.600L18.600 12z"/>"#),
        "pause" => (true, r#"<rect x="6" y="4.500" width="4.200" height="15" rx="1.300"/><rect x="13.800" y="4.500" width="4.200" height="15" rx="1.300"/>"#),
        "next" => (true, r#"<path stroke="black" stroke-width="2.2" stroke-linejoin="round" d="M3.200 7.600v8.800L10.400 12zM13 7.600v8.800L20.200 12z"/>"#),
        "prev" => (true, r#"<path stroke="black" stroke-width="2.2" stroke-linejoin="round" d="M20.800 7.600v8.800L13.600 12zM11 7.600v8.800L3.800 12z"/>"#),
        "shuffle" => (false, r#"<path d="M3.800 7h2.700c2 0 3.200.9 4.300 2.500l2.400 5c1.100 1.600 2.300 2.500 4.300 2.500h2.300M3.800 17h2.700c1.300 0 2.300-.4 3.100-1.100M14.400 8.100c.8-.7 1.800-1.100 3.100-1.100h2.300M17.500 4.500 20 7l-2.500 2.500M17.500 14.500 20 17l-2.500 2.500"/>"#),
        "repeat" => (false, r#"<path d="M4.500 11V9.500A3 3 0 0 1 7.500 6.500h11M16 4l2.500 2.500L16 9M19.500 13v1.500a3 3 0 0 1-3 3h-11M8 20l-2.500-2.500L8 15"/>"#),
        "repeat-one" => (false, r#"<path d="M4.500 11V9.500A3 3 0 0 1 7.500 6.500h11M16 4l2.500 2.500L16 9M19.500 13v1.500a3 3 0 0 1-3 3h-11M8 20l-2.500-2.500L8 15M11 10.800l1.300-.8v4.200"/>"#),
        "volume" => (false, r##"<path fill="black" d="M4 9.800v4.400h3.200L12 18.200V5.800L7.200 9.800z"/><path d="M15.800 9.200a4 4 0 0 1 0 5.600M18.300 6.700a7.500 7.500 0 0 1 0 10.600"/>"##),
        "mute" => (false, r##"<path fill="black" d="M4 9.800v4.400h3.200L12 18.200V5.800L7.200 9.800z"/><path d="m16 9.800 4.400 4.400M20.400 9.800 16 14.200"/>"##),
        "queue" => (false, r#"<path d="M4 6.500h16M4 11.500h9.500M4 16.500h9.500"/><path d="m17 13 3.800 2.500L17 18z" fill="black"/>"#),
        "lyrics" => (false, r#"<path d="M4.500 5h15v11h-8l-4 3.500V16h-3zM8 9h8M8 12h5"/>"#),
        "plus" => (false, r#"<path d="M12 5v14M5 12h14"/>"#),
        "close" => (false, r#"<path d="m6.500 6.500 11 11M17.500 6.500l-11 11"/>"#),
        "min" => (false, r#"<path d="M6 12.500h12"/>"#),
        "max" => (false, r#"<rect x="6.500" y="6.500" width="11" height="11" rx="1.800"/>"#),
        "bar" => (false, r#"<rect x="3.500" y="8" width="17" height="8" rx="2.500"/><path d="M7 12h.01M10.500 12h.01M17 12h-3"/>"#),
        "undo" => (false, r#"<path d="M8.500 5.500 4.500 9.500l4 4M4.500 9.500H14a5 5 0 0 1 0 10h-4"/>"#),
        "redo" => (false, r#"<path d="m15.500 5.500 4 4-4 4M19.500 9.500H10a5 5 0 0 0 0 10h4"/>"#),
        "back" => (false, r#"<path d="M14.500 5.500 8 12l6.500 6.500"/>"#),
        "down" => (false, r#"<path d="M5.500 9.500 12 16l6.500-6.500"/>"#),
        "expand" => (false, r#"<path d="M5.500 14.500 12 8l6.500 6.500"/>"#),
        "dots" => (true, r#"<circle cx="5.500" cy="12" r="1.700"/><circle cx="12" cy="12" r="1.700"/><circle cx="18.500" cy="12" r="1.700"/>"#),
        "check" => (false, r#"<path d="m5 12.800 4.600 4.500L19 7.500"/>"#),
        "folder" => (false, r#"<path d="M3.800 7a1.700 1.700 0 0 1 1.700-1.700h4l2 2.400h7a1.700 1.700 0 0 1 1.700 1.700v7.900a1.700 1.700 0 0 1-1.700 1.700h-13A1.700 1.700 0 0 1 3.800 17.300z"/>"#),
        "trash" => (false, r#"<path d="M5 7h14M9.500 7V4.800h5V7M7 7l.8 12.500h8.400L17 7"/>"#),
        "list" => (false, r#"<path d="M9 6.500h11M9 12h11M9 17.500h11M4.500 6.500h.1M4.500 12h.1M4.500 17.500h.1"/>"#),
        "wifi" => (false, r#"<path d="M3.500 9.800a12.300 12.300 0 0 1 17 0M6.500 13.200a8 8 0 0 1 11 0M9.400 16.500a3.800 3.800 0 0 1 5.200 0"/><path d="M12 19.500h.01"/>"#),
        "cable" => (false, r#"<rect x="4" y="5" width="16" height="11" rx="2"/><path d="M9 20h6M12 16v4"/>"#),
        "bluetooth" => (false, r#"<path d="m7 7.500 10 9-5 4.500V3l5 4.500-10 9"/>"#),
        "headphones" => (false, r#"<path d="M4.500 15v-2.500a7.500 7.500 0 0 1 15 0V15"/><rect x="3.800" y="13.800" width="3.900" height="6" rx="1.700"/><rect x="16.300" y="13.800" width="3.900" height="6" rx="1.700"/>"#),
        "gauge" => (false, r#"<path d="M5 18a8.500 8.500 0 1 1 14 0M12 13.500l3.500-4.500"/><circle cx="12" cy="13.800" r="1.300"/>"#),
        "sun" => (false, r#"<circle cx="12" cy="12" r="3.700"/><path d="M12 3.500v1.800M12 18.700v1.800M3.500 12h1.800M18.700 12h1.800M6 6l1.300 1.300M16.700 16.700 18 18M18 6l-1.300 1.300M7.300 16.700 6 18"/>"#),
        "moon" => (false, r#"<path d="M19.500 14.300A8 8 0 0 1 9.700 4.500a8 8 0 1 0 9.800 9.800z"/>"#),
        "night" => (false, r#"<circle cx="12" cy="12" r="7.800"/><path fill="black" d="M12 4.200a7.800 7.800 0 0 1 0 15.600z"/>"#),
        "screenshot" => (false, r#"<path d="M4 8.500V6a2 2 0 0 1 2-2h2.500M15.500 4H18a2 2 0 0 1 2 2v2.500M20 15.500V18a2 2 0 0 1-2 2h-2.500M8.500 20H6a2 2 0 0 1-2-2v-2.500"/><circle cx="12" cy="12" r="3"/>"#),
        "picker" => (false, r#"<path d="m13.500 7.500 3 3M12 6l6 6M14.500 8.500l2.700-2.700a2 2 0 0 1 2.900 2.900l-2.700 2.700M13.700 9.700 6.500 17l-2 3 3-2 7.200-7.200"/>"#),
        "cast" => (false, r#"<path d="M4 8V7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-4M4 11.500a7.500 7.500 0 0 1 7.500 7.500M4 15.300A3.700 3.700 0 0 1 7.700 19M4 19h.01"/>"#),
        "access" => (false, r#"<circle cx="12" cy="4.800" r="1.700"/><path d="M4.800 8.800 10 10v4l-2.300 6M19.200 8.800 14 10v4l2.300 6M10 10h4M10 14h4"/>"#),
        "awake" => (false, r#"<path d="M5 9.500h11V15a4 4 0 0 1-4 4H9a4 4 0 0 1-4-4zM16 11h1.500a2.300 2.300 0 0 1 0 4.700H16M8.500 3.500v2.500M12.500 3.500v2.500"/>"#),
        "focus" => (false, r#"<circle cx="12" cy="12" r="8.200"/><circle cx="12" cy="12" r="4.200"/><path d="M12 12h.01"/>"#),
        "lock" => (false, r#"<rect x="5.500" y="10.500" width="13" height="9.500" rx="2"/><path d="M8.500 10.500V8a3.500 3.500 0 0 1 7 0v2.500"/>"#),
        "power" => (false, r#"<path d="M12 4v7.500M7.300 6.800a7.300 7.300 0 1 0 9.400 0"/>"#),
        "gear" => (false, r#"<circle cx="12" cy="12" r="3"/><path d="m10.400 3.700-.5 2.300-1.900 1.100-2.300-.7-1.600 2.800L5.800 11v2l-1.700 1.800 1.600 2.800 2.300-.7L9.900 18l.5 2.300h3.200l.5-2.300 1.900-1.100 2.300.7 1.600-2.800-1.700-1.800v-2l1.700-1.800-1.600-2.800-2.300.7L14.100 6l-.5-2.300z"/>"#),
        "bell" => (false, r#"<path d="M6.500 16.500V11a5.500 5.500 0 0 1 11 0v5.500l1.500 1.300H5zM10 20.300h4"/>"#),
        "pin" => (false, r#"<path d="m14 4 6 6-3 .8-3.500 3.500-.3 3.700-7.200-7.200 3.700-.3L13.200 7zM8.800 15.200 4 20"/>"#),
        "clock" => (false, r#"<circle cx="12" cy="12" r="8.200"/><path d="M12 7.300V12l3 2"/>"#),
        "calendar" => (false, r#"<rect x="4.500" y="5.500" width="15" height="14" rx="2.200"/><path d="M4.500 10h15M8.500 3.500v3.500M15.500 3.500v3.500"/>"#),
        "link" => (false, r#"<path d="M10 14a4 4 0 0 0 5.700 0l3-3A4 4 0 0 0 13 5.300l-1 1M14 10a4 4 0 0 0-5.700 0l-3 3A4 4 0 0 0 11 18.700l1-1"/>"#),
        "text" => (false, r#"<path d="M5 6.500h14M5 11h14M5 15.500h8.500"/>"#),
        "open" => (false, r#"<path d="M13.500 4.500h6v6M19.500 4.500l-8.300 8.300M17.500 14v3.700a1.800 1.800 0 0 1-1.800 1.800H6.300a1.800 1.800 0 0 1-1.800-1.800V8.300a1.800 1.800 0 0 1 1.800-1.800H10"/>"#),
        "copy" => (false, r#"<rect x="8.500" y="8.500" width="11" height="11" rx="2"/><path d="M15.500 8.500V6.500a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"/>"#),
        "chip" => (false, r#"<rect x="6.500" y="6.500" width="11" height="11" rx="2"/><path d="M9.500 3.500v3M14.500 3.500v3M9.500 17.500v3M14.500 17.500v3M3.500 9.500h3M3.500 14.500h3M17.500 9.500h3M17.500 14.500h3"/>"#),
        "right" => (false, r#"<path d="M9.500 5.500 16 12l-6.500 6.500"/>"#),
        "globe" => (false, r#"<circle cx="12" cy="12" r="8.200"/><path d="M3.800 12h16.400M12 3.800c3 2.700 3.800 5.400 3.800 8.200s-.8 5.500-3.800 8.200c-3-2.700-3.800-5.400-3.800-8.200s.8-5.500 3.800-8.200z"/>"#),
        "file" => (false, r#"<path d="M6.500 4h7l4 4v11a1.200 1.200 0 0 1-1.200 1.200H6.500A1.200 1.200 0 0 1 5.300 19V5.200A1.200 1.200 0 0 1 6.500 4zM13.500 4v4h4"/>"#),
        "shield" => (false, r#"<path d="M12 3.800 5 6.300v5c0 4.300 2.800 7.300 7 8.900 4.200-1.600 7-4.600 7-8.900v-5z"/>"#),
        "windows" => (true, r#"<path d="M4 4h7.400v7.400H4zM12.600 4H20v7.400h-7.400zM4 12.600h7.400V20H4zM12.600 12.600H20V20h-7.400z"/>"#),
        "wave" => (false, r#"<path d="M3 9c3-3.500 6-3.500 9 0s6 3.500 9 0M3 15.500c3-3.500 6-3.500 9 0s6 3.500 9 0"/>"#),
        "folder-on" => (true, r#"<path d="M3 7.200A2.200 2.200 0 0 1 5.200 5h3.700c.6 0 1.200.3 1.600.7l1.400 1.500h6.900A2.200 2.200 0 0 1 21 9.400v7.900a2.200 2.200 0 0 1-2.200 2.200H5.200A2.200 2.200 0 0 1 3 17.300z"/>"#),
        "grid" => (false, r#"<rect x="4.500" y="4.500" width="6" height="6" rx="1.500"/><rect x="13.500" y="4.500" width="6" height="6" rx="1.500"/><rect x="4.500" y="13.500" width="6" height="6" rx="1.500"/><rect x="13.500" y="13.500" width="6" height="6" rx="1.500"/>"#),
        "image" => (false, r#"<rect x="4" y="5" width="16" height="14" rx="2.200"/><circle cx="9" cy="10" r="1.500"/><path d="m4.500 17 4.300-3.800 2.700 2.300 3.700-4 4.500 4.500"/>"#),
        "film" => (false, r#"<rect x="4" y="5" width="16" height="14" rx="2.200"/><path d="M8 5v14M16 5v14M4 9.700h4M4 14.300h4M16 9.700h4M16 14.300h4"/>"#),
        "desktop" => (false, r#"<rect x="3.800" y="5" width="16.400" height="11" rx="2"/><path d="M8.500 19.500h7M12 16v3.500"/>"#),
        "disk" => (false, r#"<rect x="3.800" y="7.500" width="16.400" height="9.500" rx="2.200"/><path d="M7 12.300h6M16.500 12.300h.1"/>"#),
        "stick" => (false, r#"<rect x="7" y="9" width="10" height="11" rx="2"/><path d="M9 9V4.500h6V9M11 6.700h.1M13 6.700h.1"/>"#),
        "up" => (false, r#"<path d="M12 19V5.500M6 11.500l6-6 6 6"/>"#),
        "eye" => (false, r#"<path d="M3.500 12C5.500 8.300 8.500 6.500 12 6.500s6.500 1.800 8.500 5.500c-2 3.700-5 5.500-8.500 5.500S5.500 15.700 3.500 12z"/><circle cx="12" cy="12" r="2.600"/>"#),
        "terminal" => (false, r#"<rect x="3.800" y="5" width="16.400" height="14" rx="2.200"/><path d="m7.500 9.500 2.700 2.500-2.700 2.500M12.500 14.700h4"/>"#),
        "edit" => (false, r#"<path d="M5 19l.8-3.700L15.500 5.600a1.700 1.700 0 0 1 2.400 0l.5.5a1.700 1.700 0 0 1 0 2.400L8.700 18.200zM13.700 7.500l2.800 2.800"/>"#),
        "cut" => (false, r#"<circle cx="7" cy="17" r="2.500"/><circle cx="17" cy="17" r="2.500"/><path d="M8.500 15 16 4.500M15.500 15 8 4.500"/>"#),
        "paste" => (false, r#"<rect x="5.500" y="5.500" width="13" height="14.500" rx="2"/><path d="M9.500 7V4.300h5V7zM9 12h6M9 15.500h4"/>"#),
        "info" => (false, r#"<circle cx="12" cy="12" r="8.200"/><path d="M12 11.300v4.700M12 8.200h.01"/>"#),
        "refresh" => (false, r#"<path d="M19 12a7 7 0 1 1-2.100-5M19.500 4v4h-4"/>"#),
        "new-folder" => (false, r#"<path d="M20.200 11V9.400a1.700 1.700 0 0 0-1.700-1.700h-7L9.500 5.300h-4A1.700 1.700 0 0 0 3.800 7v10.300A1.700 1.700 0 0 0 5.500 19H12M17.500 14.500v6M14.500 17.500h6"/>"#),
        "photo" => (false, r#"<rect x="4" y="5" width="16" height="14" rx="2.200"/><circle cx="9" cy="10" r="1.500"/><path d="m4.500 17 4.700-4 3.300 2.700 3-2.700 4.300 3.700"/>"#),
        "memory" => (false, r#"<path d="M4 7.500h16v8.500H4zM7 16v2.500M10.300 16v2.500M13.700 16v2.500M17 16v2.500"/><path d="M8 10.500v2.500M12 10.500v2.500M16 10.500v2.500"/>"#),
        "outside" => (false, r#"<path d="M13.500 4.500h6v6M19.500 4.500l-8 8M10 5.500H6.500a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V14"/>"#),
        "leaf" => (false, r#"<path d="M19.500 4.500C11 4.500 5.500 8 5.500 13.500c0 3 2 5 5 5 6 0 9-5.500 9-14zM4.500 20c2-4.500 5-7.500 9-9.500"/>"#),
        "drive" => (false, r#"<rect x="3.800" y="7" width="16.400" height="10" rx="2.200"/><path d="M7.300 12h5M16.500 12h.1"/>"#),
        "broom" => (false, r#"<path d="M19.500 4.500 13 11M10.300 9.300l4.400 4.400c-1 3.600-3.700 5.800-7.700 6.300l-3-3c.5-4 2.700-6.700 6.300-7.700zM7.500 13.500l3 3"/>"#),
        _ => return None,
    })
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.trim_start_matches("icons/").trim_end_matches(".svg");
        Ok(body(name).map(|(filled, b)| {
            let attrs = if filled { r#"fill="black""# } else { STROKE };
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {attrs}>{b}</svg>"#).into_bytes().into()
        }))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(format!("icons/{name}.svg")).size(super::grown(size)).flex_none().text_color(color)
}
