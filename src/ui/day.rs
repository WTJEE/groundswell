//! The day at a glance: time, music, timers, what was copied, what is planned.

use super::input::{InputEvent, TextInput};
use super::living::{Kind, Living};
use super::quick::{after_close, grip};
use super::*;
use crate::day::{DAYS, MONTHS, appointment, date, days, short, span, weekday};
use crate::dust;
use crate::hub::Hub;
use crate::keep::Task;
use crate::sys::media;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

pub const SIZE: (f32, f32) = (430., 790.);
const HEAD: f32 = 150.;
const COVER: f32 = 68.;
const ROW: f32 = 36.;

type Cx<'a> = Context<'a, Day>;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Clipboard,
    Tasks,
}

pub struct Day {
    hub: Entity<Hub>,
    head: Entity<Living>,
    /// For music without a cover, drawn when it is first needed.
    record: Option<Arc<RenderImage>>,
    tab: Tab,
    /// The day whose plans are listed, and one that lies in the week or month on show.
    chosen: i64,
    around: i64,
    whole_month: bool,
    timer: Entity<TextInput>,
    /// The last entry was no length of time.
    unclear: bool,
    task: Entity<TextInput>,
    plan: Entity<TextInput>,
    /// Where the song will go on, in parts of its length, while the line is dragged.
    seek: Option<f32>,
    held: Rc<Cell<bool>>,
}

fn small_date(day: i64) -> String {
    let (_, m, d) = date(day);
    format!("{d} {}", MONTHS[m as usize - 1])
}

fn age(since: Instant) -> String {
    match since.elapsed().as_secs() / 60 {
        0 => "now".into(),
        m @ 1..60 => format!("{m} min"),
        m @ 60..1440 => format!("{} h", m / 60),
        m => format!("{} d", m / 1440),
    }
}

fn is_link(text: &str) -> bool {
    let t = text.trim();
    !t.contains(char::is_whitespace) && ["http://", "https://", "www."].iter().any(|s| t.starts_with(s))
}

/// The first words of a text on one line.
fn line(text: &str) -> String {
    let short: String = text.trim().chars().take(160).collect();
    let short = short.split_whitespace().collect::<Vec<_>>().join(" ");
    short.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").to_string()
}

/// A field to type in, with a symbol in front.
fn field(symbol: &str, input: &Entity<TextInput>) -> Div {
    let focus = input.clone();
    card()
        .h(px(ROW))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .text_size(px(12.5))
        .text_color(ink(TEXT))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus.read(cx).focus.clone(), cx))
        .child(icon(symbol, 16., ink(SOFT)))
        .child(input.clone())
}

fn first_of_month(day: i64) -> i64 {
    let (y, m, _) = date(day);
    days(y, m, 1)
}

impl Day {
    pub fn new(hub: Entity<Hub>, _: &mut Window, cx: &mut Cx) -> Self {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            if let Some(r) = this.record.take() {
                cx.drop_image(r, None);
            }
        })
        .detach();
        let today = hub.read(cx).today();
        Self {
            head: cx.new(|cx| Living::new(Kind::Head, HEAD, HEAD, cx)),
            record: None,
            tab: Tab::Clipboard,
            chosen: today,
            around: today,
            whole_month: false,
            timer: Self::input("Timer: 1h 30", Self::set_timer, cx),
            unclear: false,
            task: Self::input("Add something to do", Self::add_task, cx),
            plan: Self::input("Add to today: lunch 13:00", Self::add_plan, cx),
            seek: None,
            held: Default::default(),
            hub,
        }
    }

    fn input(hint: &str, enter: fn(&mut Self, String, &mut Cx), cx: &mut Cx) -> Entity<TextInput> {
        let input = cx.new(|cx| TextInput::new(hint, false, cx));
        cx.subscribe(&input, move |this, input, e, cx| match e {
            InputEvent::Enter => {
                let text = input.read(cx).text().trim().to_string();
                if !text.is_empty() {
                    enter(this, text, cx);
                }
            }
            InputEvent::Escape => close(&this.hub, cx),
            InputEvent::Changed => {
                this.unclear = false;
                cx.notify();
            }
        })
        .detach();
        input
    }

    fn set_timer(&mut self, text: String, cx: &mut Cx) {
        match span(&text) {
            Some(s) => {
                self.timer.update(cx, |i, cx| i.set_text("", cx));
                self.hub.update(cx, |hub, cx| hub.start_timer("Timer", s, cx));
            }
            None => self.unclear = true,
        }
        cx.notify();
    }

    fn add_task(&mut self, text: String, cx: &mut Cx) {
        self.task.update(cx, |i, cx| i.set_text("", cx));
        self.tasks(cx, |t| t.insert(0, Task { text, done: false }));
    }

    fn tasks(&self, cx: &mut Cx, change: impl FnOnce(&mut Vec<Task>)) {
        self.hub.update(cx, |hub, cx| {
            change(&mut hub.keep.tasks);
            hub.save();
            cx.notify();
        });
    }

    fn add_plan(&mut self, text: String, cx: &mut Cx) {
        if let Some((text, at)) = appointment(&text) {
            self.plan.update(cx, |i, cx| i.set_text("", cx));
            let day = self.chosen;
            self.hub.update(cx, |hub, cx| hub.plan(day, at, text, cx));
        }
    }

    fn choose(&mut self, day: i64, cx: &mut Cx) {
        if self.chosen != day {
            self.chosen = day;
            // The field says which day it adds to; what was typed already stays.
            let typed = self.plan.read(cx).text().to_string();
            let to = if day == self.hub.read(cx).today() { "today".into() } else { small_date(day) };
            self.plan = Self::input(&format!("Add to {to}: lunch 13:00"), Self::add_plan, cx);
            self.plan.update(cx, |i, cx| i.set_text(&typed, cx));
        }
        self.around = day;
        cx.notify();
    }

    fn header(&self, cx: &mut Cx) -> Div {
        let [y, m, d, hour, minute, _] = self.hub.read(cx).clock;
        let greeting = match hour {
            5..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        };
        let name = DAYS[weekday(days(y as i32, m, d))];
        div()
            .relative()
            .h(px(116.))
            .flex_none()
            .child(div().absolute().right(px(-2.)).top(px(-14.)).size(px(HEAD)).child(self.head.clone()))
            .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).child(greeting))
            .child(note(format!("{name}, {d} {}", MONTHS[m as usize - 1])).mt(px(1.)))
            .child(div().mt(px(8.)).text_size(px(46.)).line_height(px(52.)).font_weight(FontWeight::BOLD).text_color(white()).child(format!("{hour}:{minute:02}")))
    }

    fn drag(&mut self, at: f32, done: bool, cx: &mut Cx) {
        self.seek = (!done).then_some(at);
        if done {
            self.hub.update(cx, |hub, cx| {
                if let Some(m) = &mut hub.media {
                    // The player answers a moment later.
                    (m.position, m.at) = (at as f64 * m.length, Instant::now());
                    _ = hub.player.send(media::Do::Seek(m.position));
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    fn player(&mut self, scale: f32, cx: &mut Cx) -> Option<Div> {
        let hub = self.hub.read(cx);
        let m = hub.media.as_ref()?;
        let (title, artist, playing, length) = (m.title.clone(), m.artist.clone(), m.playing, m.length);
        let at = self.seek.map_or(m.now(), |s| s as f64 * length);
        let picture = match hub.cover.clone() {
            Some(c) => c,
            None => self.record.get_or_insert_with(|| dust::record(COVER, scale, 0.)).clone(),
        };
        let part = if length > 0. { (at / length) as f32 } else { 0. };
        let send = |id: &'static str, symbol: &str, size: f32, order: fn() -> media::Do| {
            let hub = self.hub.clone();
            button(id, symbol, size).on_click(move |_, _, cx| {
                hub.update(cx, |hub, cx| {
                    _ = hub.player.send(order());
                    if hub.demo && matches!(order(), media::Do::Toggle)
                        && let Some(m) = &mut hub.media
                    {
                        (m.position, m.at, m.playing) = (m.now(), Instant::now(), !m.playing);
                        cx.notify();
                    }
                });
            })
        };
        let line = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(11.))
            .text_color(ink(SOFT))
            .child(div().w(px(32.)).flex_none().child(short(at)))
            .child(
                div()
                    .id("seek")
                    .relative()
                    .flex_1()
                    .h(px(16.))
                    .cursor_pointer()
                    .child(div().absolute().left_0().right_0().top(px(6.)).h(px(4.)).rounded_full().bg(ink(0.14)))
                    .child(div().absolute().left_0().top(px(6.)).h(px(4.)).w(relative(part)).rounded_full().bg(blue()))
                    .child(div().absolute().left(relative(part)).ml(px(-5.)).top(px(3.)).size(px(10.)).rounded_full().bg(white()))
                    .child(grip(&self.held, &cx.entity(), Self::drag)),
            )
            .child(div().w(px(32.)).flex_none().text_right().child(short(length)));
        Some(
            card()
                .h(px(92.))
                .flex_none()
                .p(px(12.))
                .flex()
                .items_center()
                .gap(px(13.))
                .child(img(picture).size(px(COVER)).flex_none().rounded(px(9.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .h_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).truncate().child(title))
                                        .child(note(artist).truncate()),
                                )
                                .child(send("back", "prev", 30., || media::Do::Back))
                                .child(send("toggle", if playing { "pause" } else { "play" }, 36., || media::Do::Toggle))
                                .child(send("next", "next", 30., || media::Do::Next)),
                        )
                        // A live stream has no end to jump to.
                        .children((length > 0.).then_some(line)),
                ),
        )
    }

    fn timer_row(&self, cx: &mut Cx) -> Div {
        let row = card().relative().overflow_hidden().h(px(46.)).flex_none().px(px(12.)).flex().items_center().gap(px(8.)).child(icon("clock", 17., ink(SOFT)));
        if let Some(t) = &self.hub.read(cx).timer {
            let left = t.left();
            let part = (left / t.length.as_secs_f64().max(1.)) as f32;
            return row
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(ink(SOFT)).child(t.label.clone()))
                .child(div().mr(px(6.)).text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(TEXT)).child(short(left.ceil())))
                .child(chip("stop", "Stop", false).on_click(cx.listener(|this, _, _, cx| this.hub.update(cx, |hub, cx| hub.stop_timer(cx)))))
                .child(div().absolute().left_0().bottom_0().h(px(2.)).w(relative(part)).bg(blue()));
        }
        let start = |id: &'static str, label: &'static str, minutes: u32, on: bool, cx: &mut Cx| {
            chip(id, label, on).on_click(cx.listener(move |this, _, _, cx| this.hub.update(cx, |hub, cx| hub.start_timer(if on { "Focus" } else { "Timer" }, minutes * 60, cx))))
        };
        let colour: Hsla = if self.unclear { rgb(0xFFB08A).into() } else { ink(TEXT) };
        row.child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(colour).child(self.timer.clone()))
            .child(start("five", "5 min", 5, false, cx))
            .child(start("fifteen", "15 min", 15, false, cx))
            .child(start("focus", "Focus 25", 25, true, cx))
    }

    fn tabs(&self, cx: &mut Cx) -> Div {
        let hub = self.hub.read(cx);
        let counts = [(Tab::Clipboard, "Clipboard", hub.clips.len()), (Tab::Tasks, "To do", hub.keep.tasks.iter().filter(|t| !t.done).count())];
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                card().flex_1().h(px(34.)).p(px(3.)).flex().gap(px(3.)).children(counts.map(|(tab, name, n)| {
                    let on = self.tab == tab;
                    div()
                        .id(name)
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(7.))
                        .rounded(px(CORNER - 3.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink(if on { TEXT } else { SOFT }))
                        .map(|d| if on { d.bg(ink(0.13)) } else { d.hover(|s| s.bg(ink(0.06))) })
                        .child(name)
                        .when(n > 0, |d| d.child(div().font_weight(FontWeight::NORMAL).text_color(ink(SOFT)).child(n.to_string())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.tab = tab;
                            cx.notify();
                        }))
                })),
            )
            .child(button("notifications", "bell", 34.).bg(ink(0.045)).on_click(cx.listener(|this, _, _, cx| after_close(&this.hub, cx, |hub| hub.windows_shortcut(b'N')))))
    }

    fn remove(id: impl Into<ElementId>) -> Stateful<Div> {
        button(id, "close", 26.).occlude()
    }

    fn list(&self, cx: &mut Cx) -> Div {
        let hub = self.hub.read(cx);
        let row = |id: (&'static str, usize)| div().id(id).h(px(ROW)).flex_none().px(px(6.)).flex().items_center().gap(px(10.)).rounded(px(CORNER)).cursor_pointer().hover(|s| s.bg(ink(0.06)));
        let words = |text: String, a: f32| div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(ink(a)).child(text);
        let mark = |symbol: &str| div().size(px(26.)).flex_none().flex().items_center().justify_center().rounded(px(8.)).bg(ink(0.07)).child(icon(symbol, 14., ink(0.78)));
        let (rows, empty): (Vec<AnyElement>, _) = match self.tab {
            Tab::Clipboard => {
                let clips: Vec<_> = hub.clips.iter().map(|(text, at)| (text.clone(), *at)).collect();
                let rows = clips.into_iter().enumerate().map(|(i, (text, at))| {
                    let (copied, gone) = (text.clone(), text.clone());
                    row(("clip", i))
                        .child(mark(if is_link(&text) { "link" } else { "text" }))
                        .child(words(line(&text), TEXT))
                        .child(note(age(at)).flex_none().text_color(ink(FAINT)))
                        .child(Self::remove(("forget", i)).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.hub.update(cx, |hub, cx| {
                                hub.clips.retain(|c| c.0 != gone);
                                cx.notify();
                            });
                        })))
                        .on_click(cx.listener(move |this, _, _, cx| this.hub.update(cx, |hub, cx| hub.copy(&copied, cx))))
                        .into_any_element()
                });
                (rows.collect(), "What you copy shows up here until you restart.")
            }
            Tab::Tasks => {
                let tasks = hub.keep.tasks.clone();
                let rows = tasks.into_iter().enumerate().map(|(i, t)| {
                    let done = t.done;
                    let tick = div().size(px(20.)).ml(px(3.)).mr(px(3.)).flex_none().flex().items_center().justify_center().rounded_full().border(px(1.5));
                    row(("task", i))
                        .child(if done { tick.border_color(blue()).bg(blue()).child(icon("check", 13., rgb(0x061022).into())) } else { tick.border_color(ink(0.34)) })
                        .child(words(t.text, if done { FAINT } else { TEXT }).when(done, |d| d.line_through()))
                        .child(Self::remove(("drop", i)).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.tasks(cx, |t| _ = (i < t.len()).then(|| t.remove(i)));
                        })))
                        .on_click(cx.listener(move |this, _, _, cx| this.tasks(cx, |t| t.iter_mut().skip(i).take(1).for_each(|t| t.done = !done))))
                        .into_any_element()
                });
                (rows.collect(), "Nothing to do. Enjoy it.")
            }
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(self.tab == Tab::Tasks, |d| d.child(field("plus", &self.task)))
            .child(
                div()
                    .id(if self.tab == Tab::Clipboard { "clips" } else { "tasks" })
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when(rows.is_empty(), |d| d.child(note(empty).p(px(8.))))
                    .children(rows),
            )
    }

    /// Moves the week or the month on show.
    fn turn(&mut self, by: i64, cx: &mut Cx) {
        self.around = if self.whole_month {
            let first = first_of_month(self.around);
            if by > 0 { first_of_month(first + 31) } else { first_of_month(first - 1) }
        } else {
            self.around + 7 * by
        };
        cx.notify();
    }

    fn calendar(&self, cx: &mut Cx) -> Div {
        let hub = self.hub.read(cx);
        let today = hub.today();
        let (year, month, _) = date(self.around);
        let (from, weeks) = if self.whole_month { (first_of_month(self.around), 6) } else { (self.around, 1) };
        let from = from - weekday(from) as i64;
        let (whole, high) = (self.whole_month, if self.whole_month { 32. } else { 38. });
        let planned: Vec<i64> = hub.keep.plans.iter().map(|p| p.day).collect();
        let cell = |day: i64, cx: &mut Cx| {
            let (_, m, d) = date(day);
            let (now, chosen, dot) = (day == today, day == self.chosen, planned.contains(&day));
            let colour: Hsla = if now { rgb(0x061022).into() } else { ink(if whole && m != month { 0.30 } else { TEXT }) };
            div().flex_1().flex().justify_center().child(
                div()
                    .id(("day", day as usize))
                    .relative()
                    .w(px(38.))
                    .h(px(high - 2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(11.))
                    .border(px(1.5))
                    .border_color(if chosen && !now { blue() } else { transparent_black() })
                    .map(|d| if now { d.bg(blue()) } else { d.hover(|s| s.bg(ink(0.08))) })
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour)
                    .child(d.to_string())
                    .when(dot, |c| c.child(div().absolute().bottom(px(2.)).left(px(15.5)).size(px(4.)).rounded_full().bg(if now { colour } else { blue() })))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(day, cx))),
            )
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("month")
                            .h(px(28.))
                            .px(px(8.))
                            .ml(px(-8.))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .hover(|s| s.bg(ink(0.08)))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink(TEXT))
                            .child(format!("{} {year}", MONTHS[month as usize - 1]))
                            .child(icon(if whole { "expand" } else { "down" }, 13., ink(SOFT)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.whole_month = !this.whole_month;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .when(self.chosen != today || !(from..from + 7 * weeks).contains(&today), |d| {
                        d.child(chip("today", "Today", false).h(px(26.)).mr(px(4.)).on_click(cx.listener(move |this, _, _, cx| this.choose(today, cx))))
                    })
                    .child(button("earlier", "back", 28.).on_click(cx.listener(|this, _, _, cx| this.turn(-1, cx))))
                    .child(button("later", "right", 28.).on_click(cx.listener(|this, _, _, cx| this.turn(1, cx)))),
            )
            .child(div().h(px(20.)).flex().items_center().children(DAYS.map(|d| div().flex_1().text_center().text_size(px(11.)).text_color(ink(SOFT)).child(&d[..3]))))
            .children((0..weeks).map(|w| div().h(px(high)).flex().items_center().children((0..7).map(|d| cell(from + w * 7 + d, cx)).collect::<Vec<_>>())).collect::<Vec<_>>())
    }

    fn plans(&self, cx: &mut Cx) -> Div {
        let plans: Vec<_> = self.hub.read(cx).keep.plans.iter().enumerate().filter(|(_, p)| p.day == self.chosen).map(|(i, p)| (i, p.clone())).collect();
        let rows: Vec<_> = plans
            .into_iter()
            .map(|(i, p)| {
                div()
                    .h(px(32.))
                    .flex_none()
                    .pl(px(12.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .bg(ink(0.045))
                    .child(div().w(px(3.)).h(px(16.)).flex_none().rounded_full().bg(blue()))
                    .child(div().w(px(46.)).flex_none().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(SOFT)).child(p.at.map_or("All day".into(), |a| format!("{}:{:02}", a / 60, a % 60))))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(ink(TEXT)).child(p.text.clone()))
                    .child(Self::remove(("cancel", i)).on_click(cx.listener(move |this, _, _, cx| {
                        this.hub.update(cx, |hub, cx| {
                            // The list may have changed since it was drawn.
                            if hub.keep.plans.get(i) == Some(&p) {
                                hub.keep.plans.remove(i);
                                hub.save();
                                cx.notify();
                            }
                        });
                    })))
            })
            .collect();
        let empty = if self.chosen == self.hub.read(cx).today() { "Nothing planned today.".into() } else { format!("Nothing planned on {}.", small_date(self.chosen)) };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            // Three lines beside the week; next to a whole month there is as much as is left.
            .map(|d| if self.whole_month { d.flex_1().min_h_0() } else { d.flex_none().h(px(104. + 8. + ROW)) })
            .child(div().id("plans").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.)).when(rows.is_empty(), |d| d.child(note(empty).p(px(6.)))).children(rows))
            .child(field("plus", &self.plan))
    }
}

impl Render for Day {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let root = div().size_full().p(px(PAD)).flex().flex_col().gap(px(10.)).child(self.header(cx)).children(self.player(window.scale_factor(), cx)).child(self.timer_row(cx));
        // The whole month takes the place of the lists, so that the panel keeps its size.
        let root = if self.whole_month { root } else { root.child(self.tabs(cx)).child(self.list(cx)) };
        root.child(self.calendar(cx)).child(self.plans(cx))
    }
}
