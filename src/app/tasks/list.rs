//! The list of programs: what is in it, in which order, and what can be done with them.

use super::feed::News;
use super::*;
use crate::sys::disk::{bytes, count};
use crate::sys::files::rank;
use crate::sys::apps;
use std::cmp::Ordering;
use std::time::Duration;

const ROW: f32 = 36.0;
/// The columns with numbers.
const NUMBER: f32 = 96.0;
const COLUMNS: [(By, &str); 4] = [(By::Cpu, "Processor"), (By::Memory, "Memory"), (By::Disk, "Disk"), (By::Gpu, "Graphics")];

#[derive(Clone, Copy, Default)]
pub struct Sum {
    pub cpu: f32,
    pub memory: u64,
    pub disk: f32,
    pub gpu: f32,
    pub parts: usize,
    /// Whether any of them has a window.
    pub seen: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Kind {
    Programs,
    Background,
    Windows,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Row {
    Head(Kind, usize),
    One { what: What, deep: bool, gone: bool },
}

impl Row {
    fn what(&self) -> Option<What> {
        match self {
            Self::One { what, .. } => Some(*what),
            Self::Head(..) => None,
        }
    }
}

/// The order of two lines. Equal ones stay in the order of their names, then of their age, so
/// that nothing trades places without a reason.
fn order(by: By, down: bool, a: (&Sum, &str, Key), b: (&Sum, &str, Key)) -> Ordering {
    // What looks the same is the same.
    let o = match by {
        By::Name => a.1.cmp(b.1),
        By::Cpu => ((a.0.cpu * 1000.) as u32).cmp(&((b.0.cpu * 1000.) as u32)),
        By::Memory => (a.0.memory >> 20).cmp(&(b.0.memory >> 20)),
        By::Disk => ((a.0.disk / 1e5) as u32).cmp(&((b.0.disk / 1e5) as u32)),
        By::Gpu => ((a.0.gpu * 1000.) as u32).cmp(&((b.0.gpu * 1000.) as u32)),
    };
    (if down { o.reverse() } else { o }).then_with(|| b.0.memory.cmp(&a.0.memory).then(Ordering::Equal)).then_with(|| a.1.cmp(b.1)).then_with(|| a.2.born.cmp(&b.2.born)).then_with(|| a.2.pid.cmp(&b.2.pid))
}

/// A part of the whole, as short as it can be said.
pub fn percent(v: f32) -> String {
    let v = v * 100.;
    if v < 0.05 { "0 %".into() } else if v < 9.95 { format!("{v:.1} %") } else { format!("{v:.0} %") }
}

pub fn rate(v: f32) -> String {
    if v < 1000. { "0".into() } else { format!("{}/s", bytes(v as u64)) }
}

impl Tasks {
    /// Adds up what belongs together.
    pub fn count(&mut self) {
        self.at = self.procs.iter().enumerate().map(|(i, p)| (p.key, i)).collect();
        self.sums.clear();
        for p in &self.procs {
            let s = self.sums.entry(p.lead).or_default();
            s.cpu += p.cpu;
            s.memory += p.memory;
            s.disk += p.disk;
            s.gpu += p.gpu;
            s.parts += 1;
            s.seen |= self.windows.contains_key(&p.key.pid);
        }
    }

    fn proc(&self, key: Key) -> Option<&Proc> {
        self.at.get(&key).map(|i| &self.procs[*i])
    }

    /// What people call it.
    pub fn title(&self, what: What) -> String {
        let Some(p) = self.proc(what.key) else { return String::new() };
        let plain = p.name.strip_suffix(".exe").or(p.name.strip_suffix(".EXE")).unwrap_or(&p.name);
        let a = self.about.get(&what.key);
        if p.name.eq_ignore_ascii_case("svchost.exe") {
            if what.all && self.sums.get(&what.key).is_some_and(|s| s.parts > 1) {
                return "Services of Windows".into();
            }
            if let Some(a) = a.filter(|a| !a.services.is_empty()) {
                return a.services.join(", ");
            }
        }
        a.and_then(|a| a.title.clone()).unwrap_or_else(|| plain.to_string())
    }

    fn kind(&self, lead: Key) -> Kind {
        if self.sums.get(&lead).is_some_and(|s| s.seen) {
            return Kind::Programs;
        }
        let path = self.about.get(&lead).map_or("", |a| a.path.as_str());
        let low = path.to_lowercase();
        if !low.contains('\\') || low.strip_prefix(procs::windows_folder()).is_some_and(|r| r.starts_with('\\')) { Kind::Windows } else { Kind::Background }
    }

    fn numbers(&self, what: What) -> Sum {
        if what.all {
            return self.sums.get(&what.key).copied().unwrap_or_default();
        }
        self.proc(what.key).map(|p| Sum { cpu: p.cpu, memory: p.memory, disk: p.disk, gpu: p.gpu, parts: 1, seen: self.windows.contains_key(&p.key.pid) }).unwrap_or_default()
    }

    /// Makes the list anew.
    pub fn arrange(&mut self, cx: &App) {
        let typed = self.search.read(cx).text().trim().to_string();
        let answers = |what: What| {
            let Some(p) = self.proc(what.key) else { return false };
            typed.is_empty() || rank(&self.title(what), &typed).is_some_and(|r| r < 3) || rank(&p.name, &typed).is_some_and(|r| r < 3) || p.key.pid.to_string() == typed
        };
        let mut parts: HashMap<Key, Vec<Key>> = HashMap::new();
        for p in &self.procs {
            parts.entry(p.lead).or_default().push(p.key);
        }
        let sorted = |of: Vec<What>| {
            let mut all: Vec<(Sum, String, What)> = of.into_iter().map(|w| (self.numbers(w), self.title(w).to_lowercase(), w)).collect();
            all.sort_by(|a, b| order(self.by, self.down, (&a.0, &a.1, a.2.key), (&b.0, &b.1, b.2.key)));
            all.into_iter().map(|a| a.2).collect::<Vec<_>>()
        };
        let mut by_kind: [Vec<What>; 3] = Default::default();
        for (lead, own) in &parts {
            let one = What { key: *lead, all: true };
            if answers(one) || own.iter().any(|k| answers(What { key: *k, all: false })) {
                by_kind[self.kind(*lead) as usize].push(one);
            }
        }
        let mut rows = vec![];
        for (kind, all) in [Kind::Programs, Kind::Background, Kind::Windows].into_iter().zip(by_kind) {
            if all.is_empty() {
                continue;
            }
            rows.push(Row::Head(kind, all.len()));
            for one in sorted(all) {
                rows.push(Row::One { what: one, deep: false, gone: false });
                let own = &parts[&one.key];
                // A search opens what it found something in.
                let found = !typed.is_empty() && !answers(one);
                if own.len() > 1 && (found || self.open.contains(&one.key)) {
                    let inner = own.iter().map(|k| What { key: *k, all: false }).filter(|w| !found || answers(*w)).collect();
                    rows.extend(sorted(inner).into_iter().map(|what| Row::One { what, deep: true, gone: false }));
                }
            }
        }
        self.rows = rows;
        self.waiting = 0;
    }

    /// Keeps the list as it is while someone aims at a line. Only the numbers change, and what
    /// ended is marked.
    pub fn hold(&mut self) {
        let mut here = HashSet::new();
        for r in &mut self.rows {
            if let Row::One { what, gone, .. } = r {
                *gone = if what.all { !self.sums.contains_key(&what.key) } else { !self.at.contains_key(&what.key) };
                if what.all {
                    here.insert(what.key);
                }
            }
        }
        self.waiting = self.sums.keys().filter(|k| !here.contains(k)).count();
    }

    pub fn step(&mut self, by: isize, cx: &mut Cx) {
        let all: Vec<usize> = (0..self.rows.len()).filter(|i| self.rows[*i].what().is_some()).collect();
        let now = self.chosen.and_then(|c| all.iter().position(|i| self.rows[*i].what() == Some(c)));
        let next = now.map_or(0, |n| (n as isize + by).clamp(0, all.len() as isize - 1) as usize);
        if let Some(i) = all.get(next) {
            self.choose(self.rows[*i].what(), cx);
            // The first one brings its heading with it.
            self.scroll.scroll_to_item(if next == 0 { 0 } else { *i }, ScrollStrategy::Nearest);
        }
    }

    fn choose(&mut self, what: Option<What>, cx: &mut Cx) {
        if self.chosen != what {
            self.chosen = what;
            self.leaving = None;
            self.said = None;
        }
        cx.notify();
    }

    /// Opens or closes what is chosen, or turns it round.
    pub fn fold(&mut self, open: Option<bool>, cx: &mut Cx) {
        let Some(what) = self.chosen else { return };
        let Some(lead) = self.proc(what.key).map(|p| p.lead) else { return };
        let is = self.open.contains(&lead);
        let open = open.unwrap_or(!is);
        if open == is || self.sums.get(&lead).is_none_or(|s| s.parts < 2) {
            return;
        }
        if open {
            self.open.insert(lead);
            self.opened = Some((lead, Instant::now()));
        } else {
            self.open.remove(&lead);
            self.choose(Some(What { key: lead, all: true }), cx);
        }
        self.arrange(cx);
        cx.notify();
    }

    fn sort(&mut self, by: By, cx: &mut Cx) {
        (self.by, self.down) = if self.by == by { (by, !self.down) } else { (by, by != By::Name) };
        self.arrange(cx);
        cx.notify();
    }

    /// Everything that is meant. The one that starts the others comes first, so that it cannot
    /// start them again.
    fn members(&self, what: What) -> Vec<Key> {
        if !what.all {
            return vec![what.key];
        }
        let mut all: Vec<Key> = self.procs.iter().filter(|p| p.lead == what.key && p.key != what.key).map(|p| p.key).collect();
        all.insert(0, what.key);
        all
    }

    fn asked_windows(&self, what: What) -> Vec<isize> {
        self.members(what).iter().filter_map(|k| self.windows.get(&k.pid)).flatten().copied().collect()
    }

    /// The first step: windows are asked to close, as their own button does.
    pub fn leave(&mut self, what: What, cx: &mut Cx) {
        self.menu = None;
        self.said = None;
        self.chosen = Some(what);
        if self.right(what.key) == Right::Yes {
            let windows = self.asked_windows(what);
            if windows.is_empty() || self.demo {
                self.leaving = Some(Leaving::Sure(what));
            } else {
                windows.iter().for_each(|w| apps::close(*w));
                self.leaving = Some(Leaving::Asked(what, Instant::now(), self.title(what)));
                self.feed.again();
            }
        }
        cx.notify();
    }

    /// The second step.
    fn force(&mut self, what: What, cx: &mut Cx) {
        self.leaving = None;
        if self.demo {
            return cx.notify();
        }
        let title = self.title(what);
        let all: Vec<(Key, String, String)> = self.members(what).into_iter().filter_map(|k| Some((k, self.proc(k)?.name.to_string(), self.about.get(&k).map(|a| a.path.clone()).unwrap_or_default()))).collect();
        self.feed.ask("end", move || {
            let bad: Vec<String> = all.iter().filter_map(|(k, name, path)| procs::end(*k, name, path).err()).filter(|e| !e.contains("already")).collect();
            Some(match bad.first() {
                None => News::Said(format!("{title} has ended."), false),
                Some(why) if all.len() == 1 => News::Said(format!("{title} could not be ended: {why}."), true),
                Some(why) => News::Said(format!("{} of {} processes of {title} could not be ended: {why}.", bad.len(), all.len()), true),
            })
        });
        cx.notify();
    }

    /// Notices when something that was asked to close has done so.
    pub fn follow(&mut self) {
        match &self.leaving {
            Some(Leaving::Asked(what, _, title)) if !self.at.contains_key(&what.key) => {
                self.said = Some((format!("{title} has closed."), false));
                self.leaving = None;
            }
            Some(Leaving::Sure(what)) if !self.at.contains_key(&what.key) => self.leaving = None,
            _ => {}
        }
        if self.chosen.is_some_and(|c| !self.at.contains_key(&c.key)) {
            self.chosen = None;
            self.menu = None;
        }
    }

    fn change(&mut self, what: What, done: &'static str, f: impl Fn(Key) -> Result<(), String> + Send + 'static) {
        self.menu = None;
        if self.demo {
            return;
        }
        let (title, all) = (self.title(what), self.members(what));
        self.feed.ask("change", move || {
            Some(match all.iter().filter_map(|k| f(*k).err()).find(|e| !e.contains("already")) {
                None => News::Said(format!("{title} {done}"), false),
                Some(why) => News::Said(format!("{title} could not be changed: {why}."), true),
            })
        });
    }

    fn menu_for(&mut self, what: What, at: Point<Pixels>, cx: &mut Cx) {
        self.choose(Some(what), cx);
        self.menu = Some(Menu { what, at, manner: None, deeper: false });
        if !self.demo {
            let key = what.key;
            self.feed.ask("manner", move || Some(News::Manner(key, procs::manner(key))));
        }
    }

    pub fn popup(&mut self, cx: &mut Cx) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let (what, manner, right) = (m.what, m.manner, self.right(m.what.key));
        let able = right == Right::Yes;
        let path = self.about.get(&what.key).map(|a| a.path.clone()).filter(|p| p.contains(":\\"));
        let mut out: Vec<AnyElement> = vec![];
        if m.deeper {
            out.push(line("back", "back", "Priority", true).on_click(cx.listener(|this, _, _, cx| {
                this.menu.iter_mut().for_each(|m| m.deeper = false);
                cx.notify();
            })).into_any_element());
            out.push(gap().into_any_element());
            for (i, (name, _)) in procs::PRIORITIES.iter().enumerate().rev() {
                let on = manner.is_some_and(|m| m.priority == Some(i));
                let l = line(("priority", i), "gauge", *name, true).when(on, |d| d.child(icon("check", 16., blue())));
                out.push(l.on_click(cx.listener(move |this, _, _, cx| {
                    this.change(what, "has its new priority.", move |k| procs::set_priority(k, i));
                    cx.notify();
                })).into_any_element());
            }
        } else {
            let end = if what.all { "End task" } else { "End process" };
            let act = |f: fn(&mut Self, What, &mut Cx)| cx.listener(move |this, _, _, cx| f(this, what, cx));
            out.push(line("end", "close", end, able).when(able, |d| d.on_click(act(Self::leave))).into_any_element());
            if let Some(lead) = self.proc(what.key).map(|p| p.lead).filter(|l| !what.all && self.sums.get(l).is_some_and(|s| s.parts > 1)) {
                let may = self.right(lead) == Right::Yes;
                let whole = What { key: lead, all: true };
                out.push(line("end-all", "list", "End the whole program", may).when(may, |d| d.on_click(cx.listener(move |this, _, _, cx| this.leave(whole, cx)))).into_any_element());
            }
            out.push(gap().into_any_element());
            let has = path.is_some();
            let (a, b) = (path.clone().unwrap_or_default(), path.unwrap_or_default());
            out.push(line("place", "folder", "Open file location", has).when(has, |d| d.on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                if !this.demo {
                    procs::reveal(&a);
                }
                cx.notify();
            }))).into_any_element());
            out.push(line("copy", "copy", "Copy path", has).when(has, |d| d.on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(b.clone()));
                this.said = Some(("The path is copied.".into(), false));
                cx.notify();
            }))).into_any_element());
            out.push(gap().into_any_element());
            let now = manner.and_then(|m| m.priority).map(|p| procs::PRIORITIES[p].0);
            out.push(line("priority", "gauge", "Priority", able).children(now.map(note)).when(able, |d| d.child(icon("right", 14., ink(FAINT))).on_click(cx.listener(|this, _, _, cx| {
                this.menu.iter_mut().for_each(|m| m.deeper = true);
                cx.notify();
            }))).into_any_element());
            let calm = manner.is_some_and(|m| m.calm);
            out.push(line("calm", "leaf", "Efficiency mode", able).when(calm, |d| d.child(icon("check", 16., blue()))).when(able, |d| d.on_click(cx.listener(move |this, _, _, cx| {
                this.change(what, if calm { "runs normally again." } else { "now saves energy." }, move |k| procs::set_calm(k, !calm));
                cx.notify();
            }))).into_any_element());
            if !able {
                out.push(gap().into_any_element());
                out.push(div().px(px(9.)).py(px(4.)).text_size(pt(12.)).text_color(ink(SOFT)).child(Self::reason(right)).into_any_element());
            }
        }
        let away = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        Some(popup(self.menu.as_ref()?.at, out, away).into_any_element())
    }

    fn reason(right: Right) -> &'static str {
        match right {
            Right::Yes => "",
            Right::Admin => "Only an administrator can change or end this.",
            Right::Vital => "Windows needs this to keep running.",
        }
    }

    fn titles(&self, cx: &mut Cx) -> Div {
        let l = &self.load;
        let arrow = |by: By| (self.by == by).then(|| icon(if self.down { "down" } else { "expand" }, 12., blue()));
        let head = |id: &'static str, by: By| div().id(id).h_full().flex().rounded(px(9.)).cursor_pointer().hover(|s| s.bg(ink(0.05))).on_click(cx.listener(move |this, _, _, cx| this.sort(by, cx)));
        let total = |by: By| match by {
            By::Cpu => percent(l.cpu),
            By::Memory => percent(l.memory as f32 / l.memory_all.max(1) as f32),
            By::Disk => percent(l.disks.iter().map(|d| d.busy).fold(0., f32::max)),
            By::Gpu => percent(l.gpu.map_or(0., |g| g.0)),
            By::Name => String::new(),
        };
        let number = |(by, name): (By, &'static str)| {
            head(name, by)
                .w(px(NUMBER))
                .flex_none()
                .flex_col()
                .justify_center()
                .items_end()
                .pr(px(8.))
                .child(div().text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).child(total(by)))
                .child(div().flex().items_center().gap(px(3.)).children(arrow(by)).child(note(name)))
        };
        let hint = if self.waiting > 0 { format!("Name  ·  {} new when you leave the list", self.waiting) } else { "Name".into() };
        div()
            .flex_none()
            .h(px(50.))
            .mx(px(PAD))
            .pr(px(10.))
            .pb(px(4.))
            .flex()
            .child(head("name", By::Name).flex_1().items_end().pl(px(12.)).pb(px(6.)).child(div().flex().items_center().gap(px(4.)).child(note(hint)).children(arrow(By::Name))))
            .children(self.columns().map(number).collect::<Vec<_>>())
    }

    /// The graphics card only has a column if Windows can count it.
    fn columns(&self) -> impl Iterator<Item = (By, &'static str)> + use<> {
        let gpu = self.load.gpu.is_some();
        COLUMNS.into_iter().filter(move |c| c.0 != By::Gpu || gpu)
    }

    pub fn programs(&mut self, cx: &mut Cx) -> Div {
        let body = if !self.ready {
            div().flex_1().flex().items_center().justify_center().child(note("Looking at what is running")).into_any_element()
        } else if self.rows.is_empty() {
            div().flex_1().flex().flex_col().items_center().justify_center().gap(px(10.)).child(icon("search", 26., ink(0.3))).child(note("Nothing that runs is called that")).into_any_element()
        } else {
            let list = uniform_list("programs", self.rows.len(), cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| range.map(|i| this.row(i, cx)).collect::<Vec<_>>())).track_scroll(&self.scroll).size_full().pr(px(10.));
            let handle = self.scroll.0.borrow().base_handle.clone();
            div()
                .id("list")
                .relative()
                .flex_1()
                .min_h_0()
                .ml(px(PAD))
                .mr(px(PAD))
                .on_hover(cx.listener(|this, on: &bool, _, cx| {
                    this.over = *on;
                    if !on {
                        this.arrange(cx);
                        cx.notify();
                    }
                }))
                .child(list)
                .child(scroller(&handle, &self.held))
                .into_any_element()
        };
        div().flex_1().min_h_0().flex().flex_col().child(self.titles(cx)).child(body).child(self.foot(cx))
    }

    fn row(&mut self, i: usize, cx: &mut Cx) -> AnyElement {
        let (what, deep, gone) = match self.rows.get(i) {
            Some(Row::One { what, deep, gone }) => (*what, *deep, *gone),
            Some(Row::Head(kind, n)) => {
                let name = match kind {
                    Kind::Programs => "Programs",
                    Kind::Background => "In the background",
                    Kind::Windows => "Windows",
                };
                return div().h(px(ROW)).w_full().px(px(12.)).pb(px(6.)).flex().items_end().gap(px(7.)).child(title(name)).child(note(count(*n as u64)).text_color(ink(FAINT))).into_any_element();
            }
            None => return div().h(px(ROW)).into_any_element(),
        };
        let path = self.about.get(&what.key).map(|a| a.path.clone()).unwrap_or_default();
        let picture = self.picture(&path);
        let s = self.numbers(what);
        let on = self.chosen == Some(what);
        let folds = what.all && s.parts > 1;
        let open = folds && self.open.contains(&what.key);
        let gpu = self.load.gpu.is_some();
        // How much of what there is, for the ground behind the number.
        let number = |text: String, part: f32, rest: bool| {
            let part = part.clamp(0., 1.).sqrt();
            div().w(px(NUMBER)).h_full().flex_none().py(px(3.)).pl(px(4.)).child(div().size_full().pr(px(8.)).flex().items_center().justify_end().rounded(px(7.)).whitespace_nowrap().text_color(ink(if rest { 0.36 } else { 0.62 + 0.33 * part })).when(part > 0.1, |d| d.bg(blue().opacity(0.30 * part))).child(text))
        };
        let memory = s.memory as f32 / self.load.memory_all.max(1) as f32;
        let all = What { all: true, ..what };
        let fold = div().id(("fold", i)).w(px(24.)).h_full().flex_none().flex().items_center().justify_center().when(folds, |d| {
            d.cursor_pointer().child(icon(if open { "down" } else { "right" }, 13., ink(SOFT))).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.choose(Some(all), cx);
                this.fold(None, cx);
            }))
        });
        let image = match picture {
            Some(p) => img(p).size(px(20.)).flex_none().into_any_element(),
            None => div().size(px(20.)).flex_none().flex().items_center().justify_center().child(icon("windows", 14., ink(0.26))).into_any_element(),
        };
        let row = div()
            .id(("row", i))
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .rounded(px(9.))
            .when(on, |d| d.bg(ink(0.09)))
            .when(!on, |d| d.hover(|s| s.bg(ink(0.045))))
            .when(gone, |d| d.opacity(0.35))
            .child(if deep { div().w(px(46.)).flex_none() } else { div().h_full().child(fold) })
            .child(image)
            .child(
                div().flex_1().min_w_0().pl(px(10.)).pr(px(8.)).flex().items_center().gap(px(8.)).child(div().min_w_0().truncate().child(self.title(what))).when(folds, |d| d.child(note(s.parts.to_string()).flex_none().text_color(ink(FAINT)))).when(gone, |d| d.child(note("ended").flex_none())),
            )
            .child(number(percent(s.cpu), s.cpu, s.cpu < 0.0005))
            .child(number(bytes(s.memory), memory, false))
            .child(number(rate(s.disk), s.disk / 5e8, s.disk < 1000.))
            .when(gpu, |d| d.child(number(percent(s.gpu), s.gpu, s.gpu < 0.0005)))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                this.choose(Some(what), cx);
                if e.click_count() == 2 && what.all {
                    this.fold(None, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.menu_for(what, e.position, cx)));
        // What was just opened comes in softly.
        let lead = self.proc(what.key).map(|p| p.lead);
        match self.opened {
            Some((key, at)) if deep && Some(key) == lead && at.elapsed() < Duration::from_millis(170) => {
                row.with_animation(("arrive", what.key.pid as usize), Animation::new(Duration::from_millis(170)).with_easing(ease_out_quint()), |d, t| d.opacity(t).top(px(-6. * (1. - t)))).into_any_element()
            }
            _ => row.into_any_element(),
        }
    }

    /// About what is chosen, and what can be done with it.
    fn foot(&mut self, cx: &mut Cx) -> Div {
        let base = div().flex_none().h(px(64.)).mt(px(6.)).px(px(PAD)).flex().items_center().gap(px(12.)).border_t_1().border_color(ink(0.06));
        let words = |big: String, small: String, colour: Hsla| div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(big)).child(note(small).truncate().text_color(colour));
        // A question is about what was asked, whatever is chosen by now.
        let asked = match &self.leaving {
            Some(Leaving::Sure(w) | Leaving::Asked(w, ..)) => Some(*w),
            None => None,
        };
        let Some(what) = asked.or(self.chosen) else {
            if let Some((text, bad)) = &self.said {
                return base.child(icon(if *bad { "shield" } else { "check" }, 18., if *bad { ember() } else { blue() })).child(div().flex_1().min_w_0().truncate().child(text.clone()));
            }
            let l = &self.load;
            return base.when(self.ready, |d| d.child(note(format!("{} processes  ·  {} threads", count(l.processes as u64), count(l.threads as u64)))));
        };
        let (name, right) = (self.title(what), self.right(what.key));
        let picture = self.about.get(&what.key).map(|a| a.path.clone()).and_then(|p| self.picture(&p));
        let base = base.children(picture.map(|p| img(p).size(px(26.)).flex_none()));
        let off = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.leaving = None;
            cx.notify();
        });
        let parts = if what.all { self.sums.get(&what.key).map_or(1, |s| s.parts) } else { 1 };
        let force = cx.listener(move |this, _: &ClickEvent, _, cx| this.force(what, cx));
        // The button that ends something stands where the one before it did not.
        match &self.leaving {
            Some(Leaving::Sure(_)) => {
                let how = if parts > 1 { format!("All {parts} processes end at once. What is not saved is lost.") } else { "It ends at once. What is not saved is lost.".into() };
                return base.child(words(format!("End {name}?"), how, ink(SOFT))).child(danger("force", "End it").on_click(force)).child(chip("keep", "Keep it", false).on_click(off));
            }
            Some(Leaving::Asked(_, at, _)) => {
                let long = at.elapsed() > Duration::from_secs(2);
                let all = if parts > 1 { format!("By force, all {parts} processes end, and what is not saved is lost.") } else { "By force, what is not saved is lost.".into() };
                let how = if long { format!("It is still there, and may be asking you something. {all}") } else { "Its windows were asked to close.".into() };
                return base.child(words(name, how, ink(SOFT))).when(long, |d| d.child(danger("force", "End by force").on_click(force))).child(chip("keep", "Leave it", false).on_click(off));
            }
            None => {}
        }
        let Some(p) = self.proc(what.key) else { return base };
        let mut small = format!("{}  ·  process {}  ·  {} threads  ·  running for {}", p.name, p.key.pid, p.threads, procs::since(p.key.born));
        let mut colour = ink(SOFT);
        if right != Right::Yes {
            small = Self::reason(right).into();
        }
        if let Some((text, bad)) = &self.said {
            small = text.clone();
            colour = if *bad { ember() } else { blue() };
        }
        let end = if what.all { "End task" } else { "End process" };
        base.child(words(name, small, colour))
            .child(button("more", "dots", 32.).on_click(cx.listener(move |this, e: &ClickEvent, _, cx| this.menu_for(what, e.position(), cx))))
            .child(if right == Right::Yes { chip("end", end, false).on_click(cx.listener(move |this, _, _, cx| this.leave(what, cx))).into_any_element() } else { dull(end).into_any_element() })
    }
}