//! What a right click on the bar offers.

use super::*;
use crate::hub::{Group, Hub, Panel};
use crate::keep::Pin;

const WIDE: f32 = 306.0;
const ROW: f32 = 34.0;
const EDGE: f32 = 7.0;
const LINE: f32 = 11.0;
/// More windows than this are scrolled.
const MOST: usize = 8;

pub struct Menu {
    hub: Entity<Hub>,
    /// The program, or none for the bar itself.
    target: Option<String>,
}

pub fn size(hub: &Hub, target: &Option<String>) -> (f32, f32) {
    let (rows, lines) = match target {
        None => (12, 2),
        Some(id) => match hub.group(id).map_or(0, |g| g.windows.len()) {
            0 => (3, 0),
            n => (n.min(MOST) + 4, 2),
        },
    };
    (WIDE, rows as f32 * ROW + lines as f32 * LINE + EDGE * 2.0)
}

fn row(id: impl Into<ElementId>, symbol: Option<&str>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(ROW))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(9.))
        .cursor_pointer()
        .hover(|s| s.bg(ink(0.08)))
        .active(|s| s.bg(ink(0.13)))
        .children(symbol.map(|s| icon(s, 17., ink(SOFT))))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// A switch in the form of a line.
fn check(id: &'static str, symbol: &str, label: &'static str, on: bool) -> Stateful<Div> {
    row(id, Some(symbol), label).when(on, |d| d.child(icon("check", 17., blue())))
}

fn line() -> Div {
    div().flex_none().h(px(LINE)).px(px(10.)).flex().items_center().child(div().w_full().h(px(1.)).bg(ink(0.08)))
}

impl Menu {
    pub fn new(hub: Entity<Hub>, target: Option<String>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&hub, |this, hub, cx| {
            // The program ended and is not pinned, so there is nothing left to offer.
            if this.target.as_ref().is_some_and(|id| hub.read(cx).group(id).is_none()) && sheet::is_open(&hub, &Panel::Menu(this.target.clone()), cx) {
                close(&this.hub, cx);
            }
            cx.notify();
        })
        .detach();
        Self { hub, target }
    }

    /// Does something with the hub and closes the menu.
    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Hub, &mut Context<Hub>) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.hub.update(cx, |h, cx| f(h, cx));
            close(&this.hub, cx);
        })
    }

    fn program(&self, g: Group, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        let n = g.windows.len();
        if n > 0 {
            let rows = g.windows.iter().map(|w| {
                let h = w.hwnd;
                row(("window", h as usize), Some("max"), w.title.clone()).on_click(self.act(cx, move |hub, _| hub.show_window(h)))
            });
            let rows = rows.collect::<Vec<_>>();
            out.push(div().id("windows").flex_none().max_h(px(ROW * MOST as f32)).flex().flex_col().overflow_y_scroll().children(rows).into_any_element());
            out.push(line().into_any_element());
        }
        let open = g.open.clone().unwrap_or_default();
        let (start, admin) = (open.clone(), open.clone());
        out.push(row("open", Some("plus"), if n > 0 { "New window" } else { "Open" }).on_click(self.act(cx, move |h, _| h.launch(&start, false))).into_any_element());
        out.push(row("admin", Some("shield"), "Run as administrator").on_click(self.act(cx, move |h, _| h.launch(&admin, true))).into_any_element());
        let (pinned, pin) = (g.pinned, Pin { id: g.id.clone(), name: g.name.clone(), open });
        out.push(row("pin", Some("pin"), if pinned { "Unpin from bar" } else { "Pin to bar" }).on_click(self.act(cx, move |h, cx| if pinned { h.unpin(&pin.id, cx) } else { h.pin(pin.clone(), cx) })).into_any_element());
        if n > 0 {
            let all: Vec<isize> = g.windows.iter().map(|w| w.hwnd).collect();
            let label = if n > 1 { "Close all windows" } else { "Close window" };
            out.push(line().into_any_element());
            out.push(row("close", Some("close"), label).on_click(self.act(cx, move |h, _| all.iter().for_each(|w| h.close_window(*w)))).into_any_element());
        }
        out
    }

    fn bar(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let (boot, key, e, t, alt) = (hub.starts_with_windows, hub.keep.win_key, hub.keep.win_e, hub.keep.win_t, hub.keep.alt_tab);
        vec![
            row("look", Some("sliders"), "Make it yours").on_click(cx.listener(|this, _, _, cx| {
                let Some((x, monitor)) = this.hub.read(cx).open.as_ref().map(|o| (o.x, o.monitor)) else { return };
                toggle(&this.hub, Panel::Look, x, monitor, cx);
            })).into_any_element(),
            row("shots", Some("screenshot"), "Screenshots").on_click(cx.listener(|this, _, _, cx| {
                let Some((x, monitor)) = this.hub.read(cx).open.as_ref().map(|o| (o.x, o.monitor)) else { return };
                toggle(&this.hub, Panel::Shots, x, monitor, cx);
            })).into_any_element(),
            row("files", Some("folder"), "Files").on_click(self.act(cx, |h, _| h.launch("groundswell:--files", false))).into_any_element(),
            row("find", Some("search"), "Find files").on_click(self.act(cx, |h, _| h.launch("groundswell:--files --find=", false))).into_any_element(),
            row("tasks", Some("gauge"), "Tasks").on_click(self.act(cx, |h, _| h.launch("groundswell:--tasks", false))).into_any_element(),
            row("clean", Some("trash"), "Cleaner").on_click(self.act(cx, |h, _| h.launch("groundswell:--clean", false))).into_any_element(),
            line().into_any_element(),
            check("boot", "power", "Start with Windows", boot).on_click(self.act(cx, move |h, cx| h.start_with_windows(!boot, cx))).into_any_element(),
            check("key", "windows", "Windows key opens the menu", key).on_click(self.act(cx, move |h, cx| h.use_win_key(!key, cx))).into_any_element(),
            check("explore", "folder", "Files instead of File Explorer", e).on_click(self.act(cx, move |h, cx| h.use_win_e(!e, cx))).into_any_element(),
            check("manage", "gauge", "Tasks instead of Task Manager", t).on_click(self.act(cx, move |h, cx| h.use_win_t(!t, cx))).into_any_element(),
            check("switch", "grid", "Alt+Tab shows our previews", alt).on_click(self.act(cx, move |h, cx| h.use_alt_tab(!alt, cx))).into_any_element(),
            row("tray", Some("expand"), "Show the Windows taskbar").on_click(cx.listener(|this, _, _, cx| {
                close(&this.hub, cx);
                sheet::reveal(&this.hub, cx);
            })).into_any_element(),
            line().into_any_element(),
            row("quit", Some("close"), "Quit Groundswell").on_click(|_, _, cx| cx.quit()).into_any_element(),
        ]
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = match &self.target {
            None => self.bar(cx),
            Some(id) => match self.hub.read(cx).group(id) {
                Some(g) => self.program(g, cx),
                None => vec![],
            },
        };
        div().size_full().p(px(EDGE)).flex().flex_col().text_size(pt(13.)).text_color(ink(TEXT)).children(rows)
    }
}
