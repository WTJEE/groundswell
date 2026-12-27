//! Programs of their own that share the looks of the bar. Each runs as a process of its
//! own, so that nothing they do can slow the bar down, and nothing is left when they close.

pub mod clean;
pub mod files;
pub mod glyph;
mod parts;
pub mod tasks;

use crate::sea;
use crate::sys::{act, apps, desk, doors, keys, wide};
use crate::ui::living::Shore;
use crate::ui::*;
use std::time::Duration;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What they are: the word that starts them, their name, and their symbol.
const ALL: [(&str, &str, &str); 3] = [("--files", "Files", "folder"), ("--tasks", "Tasks", "gauge"), ("--clean", "Cleaner", "trash")];

/// Begins the address under which the bar opens one of them, e.g. "groundswell:--files".
const SCHEME: &str = "groundswell:";

/// All of them, for the lists of programs.
pub fn all() -> impl Iterator<Item = apps::App> {
    ALL.iter().map(|(word, name, _)| apps::App { id: format!("Groundswell.{name}"), name: name.to_string(), open: format!("{SCHEME}{word}") })
}

/// The symbol of one of them, by the id Windows knows its windows by.
pub fn symbol(id: &str) -> Option<&'static str> {
    let name = instead(id).unwrap_or(id).strip_prefix("Groundswell.")?;
    ALL.iter().find(|a| a.1.eq_ignore_ascii_case(name)).map(|a| a.2)
}

/// Their icon.
pub fn tile(symbol: &'static str, side: f32) -> impl IntoElement {
    glyph::icon(glyph::For::Own(symbol), grown(side))
}

/// Which of ours stands in for a program of Windows, by its id or by what opens it.
pub fn instead(what: &str) -> Option<&'static str> {
    use std::sync::atomic::Ordering::Relaxed;
    if keys::WIN_E.load(Relaxed) && doors::is_explorer(what) {
        Some("Groundswell.Files")
    } else if keys::WIN_T.load(Relaxed) && doors::is_task_manager(what) {
        Some("Groundswell.Tasks")
    } else {
        None
    }
}

/// Starts one of them if the address is theirs.
pub fn start(address: &str) -> bool {
    let Some(what) = address.strip_prefix(SCHEME) else { return false };
    let (word, rest) = what.split_once(' ').unwrap_or((what, ""));
    // What comes behind a word is one thing, even with spaces in it.
    let rest = match rest.strip_prefix("--front") {
        Some(path) => vec!["--front", path.trim()],
        None => vec![rest],
    };
    let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(word).args(rest.iter().filter(|r| !r.is_empty())).spawn());
    if let Err(e) = started {
        eprintln!("{what} did not start: {e}");
    }
    true
}

/// Set for tests: windows open far away from every screen and never take the keyboard.
pub fn away() -> bool {
    std::env::var_os("GROUNDSWELL_AWAY").is_some()
}

/// Everything is made up, for pictures.
pub fn demo() -> bool {
    std::env::args().any(|a| a == "--demo")
}

/// Whoever wants no waves on the bar wants none in the windows either.
pub fn waves() -> bool {
    demo() || crate::keep::Keep::load().look.waves > 0
}

/// The process behind one of the words in `ALL`.
pub fn main(word: &str, rest: Vec<String>, cx: &mut App) {
    if let Some((_, name, _)) = ALL.iter().find(|a| a.0 == word) {
        // The bar keeps them apart by this, although they are one file.
        let id = wide(&format!("Groundswell.{name}"));
        unsafe { _ = SetCurrentProcessExplicitAppUserModelID(id.ptr()) };
        // One window is enough where there is only one thing to show.
        if word != "--files" && !away() && show_other(name) {
            return cx.quit();
        }
    }
    match word {
        "--files" => open("Files", "folder", files::size(), cx, move |window, cx| {
            let folder = rest.iter().find(|a| !a.starts_with("--")).cloned();
            // What to look for on all drives, or in the files of this folder.
            let find = [("--find=", false), ("--inside=", true)].into_iter().find_map(|(word, inside)| Some((rest.iter().find_map(|a| a.strip_prefix(word))?.to_string(), inside)));
            cx.new(|cx| files::Files::new(folder, find, window, cx)).into()
        }),
        "--tasks" => open("Tasks", "gauge", size(px(980.), px(660.)), cx, |window, cx| cx.new(|cx| tasks::Tasks::new(window, cx)).into()),
        _ => open("Cleaner", "trash", size(px(980.), px(660.)), cx, |window, cx| cx.new(|cx| clean::Clean::new(window, cx)).into()),
    }
}

/// Opens a window with our own title bar around `body`. The process ends with it.
fn open(title: &'static str, symbol: &'static str, size: Size<Pixels>, cx: &mut App, body: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static) {
    // It may remember a larger screen than this one.
    let size = cx.primary_display().map_or(size, |d| {
        let all = d.bounds().size;
        gpui::size(size.width.min(all.width * 0.96), size.height.min(all.height * 0.88))
    });
    let bounds = if away() { Bounds::new(point(px(-9000.), px(100.)), size) } else { Bounds::centered(None, size, cx) };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), appears_transparent: true, ..Default::default() }),
        focus: !away(),
        show: !away(),
        window_min_size: Some(gpui::size(px(640.), px(420.))),
        app_id: Some("Groundswell".into()),
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        let body = body(window, cx);
        cx.new(|cx| Frame::new(title, symbol, body, window, cx))
    });
    // What is being copied goes on after the window is closed, and the process with it.
    cx.set_quit_mode(QuitMode::Explicit);
    cx.on_window_closed(|cx, _| {
        let rested = act::rested();
        cx.spawn(async move |cx| {
            _ = rested.recv().await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    })
    .detach();
    cx.spawn(async move |cx| {
        let window = match window.await {
            Ok(w) => w,
            Err(e) => {
                eprintln!("{title} could not be opened: {e}");
                return cx.update(|cx| cx.quit());
            }
        };
        // Windows opens a window behind the others if a shortcut asked for it, and no click.
        if !away() && std::env::args().any(|a| a == "--front") {
            if let Some(h) = cx.update(|cx| sheet::settle(window, true, cx)) {
                apps::show(h.0 as isize);
            }
        }
        if away() {
            let h = cx.update(|cx| sheet::settle(window, true, cx));
            if let Some(h) = h {
                sheet::unlisted(h);
                unsafe { _ = SetWindowPos(h, None, -9000, 100, 0, 0, SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE) };
            }
        }
    })
    .detach();
}

/// The window around one of the programs.
struct Frame {
    title: &'static str,
    symbol: &'static str,
    body: AnyView,
    /// The dust at the foot, behind everything else. The graphics card draws it on a layer below
    /// the window, and the window stays as it is.
    waves: bool,
    /// The size those waves were made for.
    seen: Size<Pixels>,
    /// Draws them where there is no such layer.
    shore: Option<Entity<Shore>>,
}

impl Frame {
    fn new(title: &'static str, symbol: &'static str, body: AnyView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let waves = waves();
        if waves {
            sea::look(accent(), (1., 1.));
            Self::mood(window);
            cx.observe_window_activation(window, |_, window, _| Self::mood(window)).detach();
            cx.spawn_in(window, async move |this, cx| {
                let mut known = (true, false);
                loop {
                    let new = (sea::there(), sea::shown());
                    let goes_on = this.update_in(cx, |_, window, cx| {
                        Self::mood(window);
                        if new != known {
                            cx.notify();
                        }
                    });
                    if goes_on.is_err() {
                        return;
                    }
                    known = new;
                    cx.background_executor().timer(Duration::from_millis(if new == (true, false) { 16 } else { 1000 })).await;
                }
            })
            .detach();
        }
        Self { title, symbol, body, waves, seen: Size::default(), shore: None }
    }

    /// Nobody looks at a window behind others for its waves, or when nobody is there.
    fn mood(window: &Window) {
        sea::mood(2, !away() && (!window.is_window_active() || desk::idle() > 60), false);
    }
}

/// How high the dust reaches.
const SHORE: f32 = 150.0;

/// Height of the title bar.
pub const TOP: f32 = 42.0;

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.waves && sea::there() {
            if let Some(h) = sheet::hwnd(window) {
                sea::stand(sea::Place { bar: 0, window: h.0 as isize, scale: window.scale_factor(), high: SHORE, shore: true });
            }
            if std::mem::replace(&mut self.seen, window.viewport_size()) != window.viewport_size() {
                sea::again();
            }
        } else if self.waves && self.shore.is_none() {
            self.shore = Some(cx.new(|cx| Shore::new(SHORE, window, cx)));
        }
        // The layer brings the ground for its part of the window.
        let dry = if self.waves && sea::shown() { SHORE - 2. } else { 0. };
        let b = |id: &'static str, area: WindowControlArea| {
            div()
                .id(id)
                .w(px(44.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(if id == "close" { rgb(0xC8412F).into() } else { ink(0.10) }))
                .window_control_area(area)
                .child(icon(id, 16., ink(0.8)))
        };
        let inside = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family("Inter")
            .text_size(pt(13.))
            .text_color(ink(TEXT))
            .when(!window.is_maximized(), |d| d.border_1().border_color(ink(0.08)))
            .children(self.shore.clone().map(|s| div().absolute().left_0().right_0().bottom_0().h(px(SHORE)).opacity(0.75).child(s)))
            .child(
                div()
                    .h(px(TOP))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(div().flex_1().h_full().pl(px(14.)).flex().items_center().gap(px(9.)).window_control_area(WindowControlArea::Drag).child(glyph::icon(glyph::For::Own(self.symbol), px(20.))).child(div().font_weight(FontWeight::SEMIBOLD).child(self.title)))
                    .child(b("min", WindowControlArea::Min))
                    .child(b("max", WindowControlArea::Max))
                    .child(b("close", WindowControlArea::Close)),
            )
            .child(div().flex_1().min_h_0().relative().child(self.body.clone().cached(StyleRefinement::default().size_full())));
        div().size_full().relative().child(div().absolute().top_0().left_0().right_0().bottom(px(dry)).bg(ground())).child(inside)
    }
}

/// Opens a file with the program for it, or a folder, or a page.
pub fn launch(what: &str) {
    apps::open(what, false);
}

/// Shows the window of this name that another of our processes has open already.
fn show_other(title: &str) -> bool {
    let (title, me) = (wide(title), std::env::current_exe().unwrap_or_default());
    let other = unsafe { FindWindowW(None, title.ptr()) }.ok().filter(|h| me.as_os_str().eq_ignore_ascii_case(apps::exe_of(*h)));
    if let Some(h) = other {
        apps::show(h.0 as isize);
    }
    other.is_some()
}
