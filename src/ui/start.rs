//! The menu: programs, files and the way out.

use crate::app::glyph;
use super::input::{InputEvent, TextInput};
use super::living::{Kind, Living};
use super::grown as px;
use super::*;
use crate::hub::{Hub, Panel};
use crate::keep::Pin;
use crate::sys::desk::{self, Leave};
use crate::sys::files::{self, Hit, rank};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const FOOT: f32 = 58.0;
const ICON: f32 = 40.0;

/// Something the arrow keys can reach.
#[derive(Clone)]
enum Entry {
    App(Pin),
    File(Hit),
    /// All files with this name.
    More(String),
    Web(String),
}

/// One line of the scrolling area, holding a range of the entries.
enum Line {
    Title(&'static str),
    Grid(Range<usize>),
    Pairs(Range<usize>),
    One(usize),
}

pub struct Start {
    hub: Entity<Hub>,
    input: Entity<TextInput>,
    hills: Entity<Living>,
    /// The last question to the file finder. Each one has its own number.
    question: u64,
    picked: Option<usize>,
    /// The program whose choices are shown.
    choices: Option<usize>,
    /// The ways out are shown, and the one that waits for its second click.
    power: bool,
    sure: Option<Leave>,
    scroll: ScrollHandle,
    /// The first lines come in one after the other.
    born: std::time::Instant,
}

impl Start {
    pub fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Search programs, files and the web", false, cx));
        window.focus(&input.read(cx).focus.clone(), cx);
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&input, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Changed => this.typed(cx),
            InputEvent::Enter => this.enter(cx),
            InputEvent::Escape => close(&this.hub, cx),
        })
        .detach();
        if !hub.read(cx).demo {
            let recent = cx.background_executor().spawn(async { files::recent(6) });
            cx.spawn(async move |this, cx| {
                let recent = recent.await;
                _ = this.update(cx, |this, cx| {
                    this.hub.update(cx, |h, cx| {
                        h.recent = recent;
                        cx.notify();
                    })
                });
            })
            .detach();
        }
        let (wide, k) = (hub.read(cx).menu().0, hub.read(cx).zoom(&Panel::Start));
        let hills = cx.new(|cx| Living::new(Kind::Hills, wide - 24. * k, 104. * k, cx));
        Self { hub, input, hills, question: 0, picked: None, choices: None, power: false, sure: None, scroll: ScrollHandle::new(), born: std::time::Instant::now() }
    }

    /// Programs beside each other. A wider menu shows more of them.
    fn columns(&self, cx: &App) -> usize {
        let hub = self.hub.read(cx);
        ((hub.menu().0 / hub.zoom(&Panel::Start) - PAD * 2.) / 100.).round().max(3.) as usize
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        // Numbers go on when the menu opens again, so that no old answer fits a new question.
        static LAST: AtomicU64 = AtomicU64::new(1);
        self.question = LAST.fetch_add(1, Relaxed);
        let query = self.query(cx);
        self.picked = (!query.is_empty()).then_some(0);
        self.choices = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        _ = self.hub.read(cx).finder.send((self.question, query));
        cx.notify();
    }

    fn content(&self, cx: &App) -> (Vec<Entry>, Vec<Line>) {
        let hub = self.hub.read(cx);
        let query = self.query(cx);
        let columns = self.columns(cx);
        let (mut entries, mut lines) = (vec![], vec![]);
        if query.is_empty() {
            let mut section = |name, add: Vec<Entry>, grid: bool| {
                let columns = if grid { columns } else { 2 };
                if add.is_empty() {
                    return;
                }
                lines.push(Line::Title(name));
                let (from, to) = (entries.len(), entries.len() + add.len());
                entries.extend(add);
                lines.extend((from..to).step_by(columns).map(|i| {
                    let part = i..(i + columns).min(to);
                    if grid { Line::Grid(part) } else { Line::Pairs(part) }
                }));
            };
            section("Pinned", hub.keep.pins.iter().flatten().cloned().map(Entry::App).collect(), true);
            section("Recent", hub.recent.iter().cloned().map(Entry::File).collect(), false);
            section("All programs", hub.apps.iter().cloned().map(|a| Entry::App(a.into())).collect(), true);
            return (entries, lines);
        }
        let pins = hub.keep.pins.iter().flatten().filter(|p| !hub.apps.iter().any(|a| a.id.eq_ignore_ascii_case(&p.id))).cloned();
        let mut apps: Vec<(u8, usize, Pin)> = hub.apps.iter().cloned().map(Pin::from).chain(pins).filter_map(|p| Some((rank(&p.name, &query)?, p.name.len(), p))).collect();
        apps.sort_by_key(|a| (a.0, a.1));
        // Few letters may stand for a program, as in "vsc". In more of them that is mere chance.
        let sure = if query.chars().count() < 5 { apps.len() } else { apps.partition_point(|a| a.0 < 3) };
        let loose = apps.split_off(sure);
        let files = if hub.files.0 == self.question { &hub.files.1[..] } else { &[] };
        entries.extend(apps.into_iter().take(7).map(|a| Entry::App(a.2)));
        entries.extend(files.iter().cloned().map(Entry::File));
        entries.extend(loose.into_iter().take(3).map(|a| Entry::App(a.2)));
        entries.push(Entry::More(query.clone()));
        entries.push(Entry::Web(query));
        lines.extend((0..entries.len()).map(Line::One));
        (entries, lines)
    }

    fn enter(&mut self, cx: &mut Context<Self>) {
        let entries = self.content(cx).0;
        if let Some(e) = self.picked.and_then(|i| entries.get(i)) {
            self.open(e, false, cx);
        }
    }

    fn open(&self, e: &Entry, elevated: bool, cx: &mut App) {
        let what = match e {
            Entry::App(p) => p.open.clone(),
            Entry::File(h) => h.path.clone(),
            Entry::More(q) => format!("groundswell:--files --find={q}"),
            Entry::Web(q) => format!("https://www.google.com/search?q={}", files::encoded(q)),
        };
        self.hub.read(cx).launch(&what, elevated);
        close(&self.hub, cx);
    }

    /// Arrow keys, before the text field sees them. Left and right belong to it once it has text.
    fn arrows(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let empty = self.query(cx).is_empty();
        let key = match e.keystroke.key.as_str() {
            k @ ("up" | "down") => k,
            k @ ("left" | "right") if empty && self.picked.is_some() => k,
            _ => return,
        };
        cx.stop_propagation();
        let columns = self.columns(cx);
        let (entries, lines) = self.content(cx);
        let range = |l: &Line| match l {
            Line::Title(_) => None,
            Line::Grid(r) | Line::Pairs(r) => Some(r.clone()),
            Line::One(i) => Some(*i..*i + 1),
        };
        // Where each line of entries stands among all lines, and how many columns it has.
        let rows: Vec<(usize, Range<usize>, usize)> = lines.iter().enumerate().filter_map(|(at, l)| Some((at, range(l)?, match l { Line::Grid(_) => columns, Line::Pairs(_) => 2, _ => 1 }))).collect();
        let Some(row) = self.picked.and_then(|p| rows.iter().position(|r| r.1.contains(&p))) else {
            self.picked = (!entries.is_empty()).then_some(0);
            return cx.notify();
        };
        let now = self.picked.unwrap_or(0);
        let next = match key {
            "left" => now.saturating_sub(1),
            "right" => (now + 1).min(entries.len() - 1),
            _ => {
                let to = if key == "up" { row.saturating_sub(1) } else { (row + 1).min(rows.len() - 1) };
                // The line below may have other columns; stay above the same place.
                let place = (now - rows[row].1.start) * rows[to].2 / rows[row].2;
                if to == row { now } else { (rows[to].1.start + place).min(rows[to].1.end - 1) }
            }
        };
        self.picked = Some(next);
        self.choices = None;
        if let Some(r) = rows.iter().find(|r| r.1.contains(&next)) {
            // The first line brings its title along.
            self.scroll.scroll_to_item(if r.0 == 1 { 0 } else { r.0 });
        }
        cx.notify();
    }

    fn picture(&self, e: &Entry, size: f32, cx: &App) -> AnyElement {
        let hub = self.hub.read(cx);
        if let Entry::File(h) = e
            && let Some(what) = glyph::For::document(&h.path)
        {
            return glyph::icon(what, px(size)).into_any_element();
        }
        let (pair, symbol) = match e {
            Entry::App(p) => (hub.icon(&p.id, Some(&p.open)), "windows"),
            Entry::File(h) => (hub.icon(&h.path, Some(&h.path)), "file"),
            Entry::More(_) => (None, "search"),
            Entry::Web(_) => (None, "globe"),
        };
        if let Entry::App(p) = e
            && let Some(s) = crate::app::symbol(&p.id)
        {
            return crate::app::tile(s, size).into_any_element();
        }
        match pair {
            Some((small, big)) => img(if size > 30. { big } else { small }).size(px(size)).flex_none().into_any_element(),
            None => div().size(px(size)).flex_none().flex().items_center().justify_center().rounded(px(size * 0.26)).bg(ink(0.07)).child(icon(symbol, size * 0.56, ink(SOFT))).into_any_element(),
        }
    }

    /// What every entry has in common, whatever it looks like.
    fn entry(&self, i: usize, e: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let (opened, picked) = (e.clone(), self.picked == Some(i));
        let cell = div()
            .id(("entry", i))
            .flex()
            .items_center()
            .rounded(px(10.))
            .cursor_pointer()
            .border_1()
            .border_color(if picked { blue().opacity(0.55) } else { transparent_black() })
            .when(picked, |d| d.bg(blue().opacity(0.13)))
            .hover(|s| s.bg(ink(0.07)))
            .active(|s| s.bg(ink(0.11)))
            .on_click(cx.listener(move |this, _, _, cx| this.open(&opened, false, cx)));
        if !matches!(e, Entry::App(_)) {
            return cell;
        }
        cell.on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| {
            this.choices = if this.choices == Some(i) { None } else { Some(i) };
            cx.notify();
        }))
    }

    fn line(&self, line: &Line, entries: &[Entry], cx: &mut Context<Self>) -> AnyElement {
        match line {
            Line::Title(t) => title(*t).pt(px(12.)).pb(px(6.)).px(px(6.)).into_any_element(),
            Line::Grid(r) => {
                let columns = self.columns(cx);
                let cells = r.clone().map(|i| {
                    let label = div().w_full().px(px(4.)).truncate().text_center().text_size(pt(12.)).text_color(ink(0.86)).child(name(&entries[i]));
                    self.entry(i, &entries[i], cx).w(relative(1. / columns as f32)).h(px(86.)).flex_col().justify_center().gap(px(8.)).child(self.picture(&entries[i], ICON, cx)).child(label)
                });
                div().flex().children(cells.collect::<Vec<_>>()).into_any_element()
            }
            Line::Pairs(r) => {
                let cells = r.clone().map(|i| {
                    let label = div().flex_1().min_w_0().truncate().text_size(pt(13.)).child(name(&entries[i]));
                    self.entry(i, &entries[i], cx).w(relative(0.5)).h(px(42.)).px(px(8.)).gap(px(10.)).child(self.picture(&entries[i], 24., cx)).child(label)
                });
                div().flex().children(cells.collect::<Vec<_>>()).into_any_element()
            }
            Line::One(i) => {
                let e = &entries[*i];
                let kind = match e {
                    Entry::App(_) => "Program".to_string(),
                    Entry::File(h) => above(&h.path),
                    Entry::More(_) => "Opens Files".to_string(),
                    Entry::Web(_) => "Opens your browser".to_string(),
                };
                self.entry(*i, e, cx)
                    .w_full()
                    .h(px(46.))
                    .px(px(10.))
                    .gap(px(12.))
                    .child(self.picture(e, 24., cx))
                    .child(div().flex_1().min_w_0().truncate().text_size(pt(13.5)).child(name(e)))
                    .child(div().max_w(px(200.)).truncate().text_size(pt(12.)).text_color(ink(FAINT)).child(kind))
                    .into_any_element()
            }
        }
    }

    /// Below the program that was clicked with the right button.
    fn choose(&self, pin: &Pin, cx: &mut Context<Self>) -> Div {
        let pinned = self.hub.read(cx).is_pinned(&pin.id);
        let (kept, run) = (pin.clone(), Entry::App(pin.clone()));
        let label = div().flex_1().min_w_0().truncate().text_size(pt(13.)).font_weight(FontWeight::SEMIBOLD).child(pin.name.clone());
        card()
            .my(px(4.))
            .h(px(46.))
            .pl(px(14.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(label)
            .child(chip("choice-pin", if pinned { "Unpin from bar" } else { "Pin to bar" }, false).on_click(cx.listener(move |this, _, _, cx| {
                this.choices = None;
                this.hub.update(cx, |h, cx| if pinned { h.unpin(&kept.id, cx) } else { h.pin(kept.clone(), cx) });
            })))
            .child(chip("choice-admin", "Run as administrator", false).on_click(cx.listener(move |this, _, _, cx| this.open(&run, true, cx))))
    }

    fn foot(&self, cx: &mut Context<Self>) -> Div {
        let row = div().flex_none().h(px(FOOT)).pt(px(8.)).flex().items_center().gap(px(6.));
        if self.power {
            let ways = [("Sleep", Leave::Sleep), ("Sign out", Leave::SignOut), ("Restart", Leave::Restart), ("Shut down", Leave::ShutDown)].map(|(name, how)| {
                let sure = self.sure == Some(how);
                chip(name, if sure { "Click again" } else { name }, sure).w(px(104.)).on_click(cx.listener(move |this, _, _, cx| {
                    if how != Leave::Sleep && this.sure != Some(how) {
                        this.sure = Some(how);
                        return cx.notify();
                    }
                    this.hub.read(cx).leave(how);
                    close(&this.hub, cx);
                }))
            });
            return row.child(div().flex_1()).children(ways).child(button("power-back", "close", 34.).on_click(cx.listener(|this, _, _, cx| {
                (this.power, this.sure) = (false, None);
                cx.notify();
            })));
        }
        let user = if self.hub.read(cx).demo { "Ada Nowak".to_string() } else { desk::user() };
        let first: String = user.chars().take(1).flat_map(char::to_uppercase).collect();
        row.child(div().size(px(32.)).flex_none().flex().items_center().justify_center().rounded_full().bg(blue()).text_color(rgb(0x061022)).text_size(pt(13.)).font_weight(FontWeight::BOLD).child(first))
            .child(div().flex_1().min_w_0().pl(px(6.)).truncate().text_size(pt(13.5)).font_weight(FontWeight::SEMIBOLD).child(user))
            .child(button("settings", "gear", 34.).on_click(cx.listener(|this, _, _, cx| {
                this.hub.read(cx).launch("ms-settings:", false);
                close(&this.hub, cx);
            })))
            .child(button("lock", "lock", 34.).on_click(cx.listener(|this, _, _, cx| {
                this.hub.read(cx).leave(Leave::Lock);
                close(&this.hub, cx);
            })))
            .child(button("power", "power", 34.).on_click(cx.listener(|this, _, _, cx| {
                this.power = true;
                cx.notify();
            })))
    }
}

/// The last two folders of a path.
fn above(path: &str) -> String {
    let mut parts = path.rsplit('\\').skip(1);
    let last = parts.next().unwrap_or_default();
    parts.next().map_or_else(|| format!("{last}\\"), |p| format!("{p}\\{last}"))
}

fn name(e: &Entry) -> String {
    match e {
        Entry::App(p) => p.name.clone(),
        Entry::File(h) => h.name.clone(),
        Entry::More(q) => format!("All files with “{q}”"),
        Entry::Web(q) => format!("Search the web for “{q}”"),
    }
}

impl Render for Start {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _zoom = zoom(self.hub.read(cx).zoom(&Panel::Start));
        let age = self.born.elapsed().as_secs_f32();
        let moving = age < 0.6;
        if moving {
            window.request_animation_frame();
        }
        let (entries, lines) = self.content(cx);
        let chosen = self.choices.and_then(|i| match entries.get(i) {
            Some(Entry::App(p)) => Some((i, p.clone())),
            _ => None,
        });
        let mut rows = vec![];
        for l in &lines {
            let row = self.line(l, &entries, cx);
            let below = chosen.as_ref().filter(|(i, _)| match l {
                Line::Grid(r) => r.contains(i),
                Line::One(o) => o == i,
                _ => false,
            });
            // Both in one element, so that the lines keep their numbers.
            let there = if moving { flow::arrive(age, rows.len()) } else { 1. };
            rows.push(div().flex_none().when(moving, |d| d.relative().top(px(26. * (1. - there))).opacity(there)).child(row).children(below.map(|(_, p)| self.choose(p, cx))));
        }
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .px(px(PAD))
            .pt(px(PAD))
            .text_color(ink(TEXT))
            .capture_key_down(cx.listener(Self::arrows))
            .child(div().absolute().left(px(12.)).bottom(px(2.)).opacity(0.75).child(self.hills.clone()))
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(CORNER))
                    .bg(ink(0.07))
                    .text_size(pt(14.))
                    .child(icon("search", 18., ink(SOFT)))
                    .child(div().flex_1().min_w_0().child(self.input.clone())),
            )
            .child(div().id("programs").flex_1().min_h_0().mt(px(6.)).flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll).children(rows))
            .child(self.foot(cx))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn folders_of_a_file() {
        assert_eq!([r"C:\a\b\c.txt", r"C:\a\c.txt", r"C:\c.txt"].map(super::above), [r"a\b", r"C:\a", r"C:\"]);
    }
}
