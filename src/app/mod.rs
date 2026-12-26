//! Programs of their own that share the looks of the bar. Each runs as a process of its
//! own, so that nothing they do can slow the bar down, and nothing is left when they close.

pub mod clean;
pub mod files;
pub mod tasks;

use crate::sys::wide;
use crate::ui::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What the bar can start, by the word that starts it.
pub const ALL: [(&str, &str, &str); 3] = [("--files", "Files", "folder"), ("--tasks", "Tasks", "gauge"), ("--clean", "Cleaner", "trash")];

/// Set for tests: windows open far away from every screen and never take the keyboard.
pub fn away() -> bool {
    std::env::var_os("GROUNDSWELL_AWAY").is_some()
}

/// Everything is made up, for pictures.
pub fn demo() -> bool {
    std::env::args().any(|a| a == "--demo")
}

/// Starts one of them from the bar.
pub fn start(args: &[&str]) {
    let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(args).spawn());
    if let Err(e) = started {
        eprintln!("{args:?} did not start: {e}");
    }
}

/// The process behind one of the words in `ALL`.
pub fn main(word: &str, rest: Vec<String>, cx: &mut App) {
    match word {
        "--files" => open("Files", "folder", files::size(), cx, move |window, cx| cx.new(|cx| files::Files::new(rest.iter().find(|a| !a.starts_with("--")).cloned(), window, cx)).into()),
        "--tasks" => open("Tasks", "gauge", size(px(980.), px(660.)), cx, |window, cx| cx.new(|cx| tasks::Tasks::new(window, cx)).into()),
        _ => open("Cleaner", "trash", size(px(980.), px(660.)), cx, |window, cx| cx.new(|cx| clean::Clean::new(window, cx)).into()),
    }
}

/// Opens a window with our own title bar around `body`. The process ends with it.
fn open(title: &'static str, symbol: &'static str, size: Size<Pixels>, cx: &mut App, body: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static) {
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
        cx.new(|_| Frame { title, symbol, body })
    });
    cx.on_window_closed(|cx, _| cx.quit()).detach();
    cx.spawn(async move |cx| {
        let window = match window.await {
            Ok(w) => w,
            Err(e) => {
                eprintln!("{title} could not be opened: {e}");
                return cx.update(|cx| cx.quit());
            }
        };
        if away() {
            let h = cx.update(|cx| sheet::settle(window, true, cx));
            if let Some(h) = h {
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
}

/// Height of the title bar.
pub const TOP: f32 = 42.0;

impl Render for Frame {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(ground())
            .font_family("Inter")
            .text_size(pt(13.))
            .text_color(ink(TEXT))
            .when(!window.is_maximized(), |d| d.border_1().border_color(ink(0.08)))
            .child(
                div()
                    .h(px(TOP))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(div().flex_1().h_full().pl(px(14.)).flex().items_center().gap(px(9.)).window_control_area(WindowControlArea::Drag).child(icon(self.symbol, 17., blue())).child(div().font_weight(FontWeight::SEMIBOLD).child(self.title)))
                    .child(b("min", WindowControlArea::Min))
                    .child(b("max", WindowControlArea::Max))
                    .child(b("close", WindowControlArea::Close)),
            )
            .child(div().flex_1().min_h_0().child(self.body.clone()))
    }
}

/// Opens a file with the program for it, or a folder, or a page.
pub fn launch(what: &str) {
    crate::sys::apps::open(what, false);
}

/// Shows a window of the same kind that is open already, instead of a second one.
pub fn show_other(title: &str) -> bool {
    let title = wide(title);
    unsafe {
        match FindWindowW(None, title.ptr()) {
            Ok(h) => {
                crate::sys::apps::show(h.0 as isize);
                true
            }
            Err(_) => false,
        }
    }
}
