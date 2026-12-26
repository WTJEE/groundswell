//! Finds what can go and what takes the space. Deletes nothing without a button that says how
//! much, and a question after it that says what.

mod demo;
mod sweep;
mod space;

use super::parts::*;
use crate::sys;
use crate::sys::disk::{bytes, count};
use crate::sys::space::Drive;
use crate::ui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

type Cx<'a> = Context<'a, Clean>;

const PAGES: [(&str, &str); 2] = [("broom", "Clean up"), ("drive", "What takes space")];

/// What waits for a yes.
enum Ask {
    /// The parts, by the place of their group and their own, and how much they hold.
    Groups(Vec<(usize, usize)>, u64),
    /// How much, how many, and whether that is more than what was asked about before.
    Bin(u64, u64, bool),
    One(space::Target),
}

pub struct Clean {
    page: usize,
    demo: bool,
    drives: Vec<Drive>,
    sweep: sweep::Sweep,
    space: space::Space,
    ask: Option<Ask>,
    focus: FocusHandle,
    held: Rc<Cell<Option<Pixels>>>,
    owner: isize,
}

/// Does something slow on a thread of its own.
fn work<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> async_channel::Receiver<T> {
    let (tell, told) = async_channel::bounded(1);
    sys::thread(name, move || _ = tell.send_blocking(f()));
    told
}

fn files(n: u64) -> String {
    if n == 1 { "1 file".into() } else { format!("{} files", count(n)) }
}

/// How often numbers change while something is going on.
const BEAT: Duration = Duration::from_millis(160);

impl Clean {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let demo = super::demo();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.on_release(|this, _| {
            this.sweep.stop();
            this.space.stop();
        })
        .detach();
        let owner = sheet::hwnd(window).map_or(0, |h| h.0 as isize);
        let mut this = Self { page: 0, demo, drives: vec![], sweep: Default::default(), space: Default::default(), ask: None, focus, held: Rc::default(), owner };
        if demo {
            demo::fill(&mut this);
            this.enter(0, cx);
        } else {
            this.look_at_drives(cx);
        }
        this
    }

    fn look_at_drives(&self, cx: &mut Cx) {
        if self.demo {
            return;
        }
        let drives = work("drives", || match sys::safe::only() {
            // A test knows no other place than its own folder.
            Some(only) => vec![Drive { root: only.to_string_lossy().to_string(), name: "Test folder".into(), total: 100 << 20, free: 30 << 20 }],
            None => sys::space::drives(),
        });
        cx.spawn(async move |this, cx| {
            let Ok(drives) = drives.recv().await else { return };
            _ = this.update(cx, |this, cx| {
                this.drives = drives;
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, page: usize, window: &mut Window, cx: &mut Cx) {
        self.page = page;
        self.ask = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let k = e.keystroke.key.as_str();
        if self.ask.is_some() {
            // No key says yes, so that nobody does by accident.
            if k == "escape" {
                self.ask = None;
                cx.notify();
            }
            return cx.stop_propagation();
        }
        if e.keystroke.modifiers.control && let Some(i) = ["1", "2"].iter().position(|n| *n == k) {
            self.show(i, window, cx);
            return cx.stop_propagation();
        }
        if self.page == 1 && self.browse(k, cx) {
            cx.stop_propagation();
        }
    }

    /// The drives with how full they are. A click looks at what takes the space on one.
    fn drive_cards(&self, cx: &mut Cx) -> Div {
        let one = |(i, d): (usize, &Drive)| {
            let part = 1. - d.free as f32 / d.total.max(1) as f32;
            let full = part > 0.9;
            let letter = d.root.trim_end_matches('\\').to_string();
            let root = d.root.clone();
            card()
                .id(("drive", i))
                .flex_1()
                .min_w(px(190.))
                .max_w(px(360.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(9.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(0.07)))
                .child(div().flex().items_center().gap(px(8.)).child(icon("drive", 17., if full { ember() } else { blue() })).child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(letter)).child(note(d.name.clone()).flex_1().min_w_0().truncate().text_color(ink(FAINT))).child(note(format!("{:.0} %", part * 100.)).flex_none()))
                .child(meter(part, if full { ember() } else { blue() }, 6.))
                .child(note(format!("{} free of {}", bytes(d.free), bytes(d.total))).text_color(if full { ember() } else { ink(SOFT) }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = 1;
                    this.scan(root.clone().into(), cx);
                }))
        };
        div().flex_none().px(px(PAD)).flex().flex_wrap().gap(px(10.)).children(self.drives.iter().enumerate().map(one).collect::<Vec<_>>())
    }

    /// An empty page that says what it is for.
    fn hello(symbol: &str, big: &'static str, small: &'static str, button: AnyElement) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(icon(symbol, 34., blue()))
            .child(div().pt(px(4.)).text_size(pt(17.)).font_weight(FontWeight::SEMIBOLD).child(big))
            .child(div().max_w(px(430.)).text_center().text_color(ink(SOFT)).child(small))
            .child(div().pt(px(8.)).child(button))
    }

    fn foot() -> Div {
        div().flex_none().h(px(64.)).px(px(PAD)).flex().items_center().gap(px(12.)).border_t_1().border_color(ink(0.06))
    }

    fn cancel(&self, cx: &mut Cx) -> AnyElement {
        chip("cancel", "Cancel", false)
            .on_click(cx.listener(|this, _, _, cx| {
                this.ask = None;
                cx.notify();
            }))
            .into_any_element()
    }

    fn asking(&self, cx: &mut Cx) -> Option<AnyElement> {
        let text = |s: String| div().child(s).into_any_element();
        let cancel = self.cancel(cx);
        Some(match self.ask.as_ref()? {
            Ask::Groups(which, size) => {
                let mut groups: Vec<usize> = which.iter().map(|w| w.0).collect();
                groups.dedup();
                let rows = groups.iter().map(|i| {
                    let g = &self.sweep.groups[*i];
                    let name = g.place.as_ref().map_or_else(|| g.name.to_string(), |p| format!("{}, {p}", g.name));
                    div().flex().justify_between().gap(px(12.)).child(div().flex().items_center().gap(px(9.)).child(icon(g.symbol, 16., ink(SOFT))).child(name)).child(div().text_color(ink(TEXT)).child(bytes(self.sweep.size(*i)))).into_any_element()
                });
                let list = card().p(px(12.)).flex().flex_col().gap(px(9.)).children(rows.collect::<Vec<_>>()).into_any_element();
                let body = vec![list, text("These files are deleted for good, not moved to the Recycle Bin: there they would still take the same space. Whatever is in use stays.".into())];
                let (which, label) = (which.clone(), format!("Delete {}", bytes(*size)));
                let yes = danger("yes", label.clone()).on_click(cx.listener(move |this, _, _, cx| this.clean(which.clone(), cx)));
                question("broom", format!("{label}?"), body, vec![cancel, yes.into_any_element()]).into_any_element()
            }
            Ask::Bin(size, n, more) => {
                let things = if *n == 1 { "One thing is".to_string() } else { format!("{} things are", count(*n)) };
                let since = if *more { "More was thrown away in the meantime. " } else { "" };
                let body = vec![text(format!("{since}{things} in it, {} in all, from every drive. After this, none of it can be brought back.", bytes(*size)))];
                let yes = danger("yes", format!("Empty it, {}", bytes(*size))).on_click(cx.listener(|this, _, _, cx| this.empty_bin(cx)));
                question("trash", "Empty the Recycle Bin?", body, vec![cancel, yes.into_any_element()]).into_any_element()
            }
            Ask::One(t) => {
                let what = if t.files == 1 { bytes(t.size) } else { format!("{} in {}", bytes(t.size), files(t.files as u64)) };
                let place = div().text_size(pt(12.)).text_color(ink(SOFT)).child(t.path.to_string_lossy().to_string()).into_any_element();
                let body = vec![place, text(format!("{what}. You can bring it back from there. The space is only free once the Recycle Bin is emptied."))];
                let yes = danger("yes", format!("Move {} to the bin", bytes(t.size))).on_click(cx.listener(|this, _, _, cx| this.recycle(cx)));
                question("trash", format!("Move “{}” to the Recycle Bin?", t.name), body, vec![cancel, yes.into_any_element()]).into_any_element()
            }
        })
    }
}

impl Render for Clean {
    fn render(&mut self, _: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let body = if self.page == 0 { self.sweeping(cx) } else { self.browsing(cx) };
        let ask = self.asking(cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(div().flex_none().px(px(PAD)).pt(px(4.)).pb(px(14.)).flex().child(tabs("page", &PAGES, self.page, cx, Self::show)))
            .child(body)
            .children(ask)
    }
}
