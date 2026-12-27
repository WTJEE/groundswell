//! What opens above the list: menus, the question before deleting for good, and the preview.

use super::*;
use crate::app::{away, demo};
use crate::dust;
use crate::sys::ask::Extra;
use crate::sys::folder::By;
use std::sync::mpsc;

const WIDE: f32 = 252.0;

pub enum Line {
    /// Symbol, words, the key for it, what it does, and whether it can be done now.
    Row(&'static str, String, &'static str, Act, bool),
    /// Something that is on or off.
    Check(&'static str, &'static str, Act, bool),
    /// Something with a size: its name, how large it is, and what makes it smaller and larger.
    Size(&'static str, String, Act, Act),
    /// Something of another program, with its own picture.
    Extra(Extra, Option<Arc<RenderImage>>),
    /// Leads to the lines before.
    Back(String),
    /// Nothing to choose, only words.
    Words(&'static str),
    Rule,
}

pub struct Open {
    at: Point<Pixels>,
    lines: Vec<Line>,
    picked: Option<usize>,
    /// The lines that were there before, the first ones first.
    before: Vec<Vec<Line>>,
    /// Which answer it waits for, and who hears what is chosen.
    turn: u64,
    choose: Option<mpsc::Sender<u32>>,
}

impl Open {
    pub fn new(at: Point<Pixels>, lines: Vec<Line>) -> Self {
        Self { at, lines, picked: None, before: vec![], turn: 0, choose: None }
    }

    fn act(&self, i: usize) -> Option<Act> {
        match self.lines.get(i)? {
            Line::Row(.., act, true) | Line::Check(.., act, _) => Some(act.clone()),
            _ => None,
        }
    }

    /// Whether the keyboard stops at this line.
    fn stops(&self, i: usize) -> bool {
        self.act(i).is_some() || matches!(&self.lines[i], Line::Extra(Extra { able: true, .. }, _) | Line::Back(_))
    }

    fn go_back(&mut self) -> bool {
        let Some(lines) = self.before.pop() else { return false };
        (self.lines, self.picked) = (lines, None);
        true
    }
}

/// Stands at the end of a line that leads to more lines.
const MORE: &str = "›";

fn row(symbol: &'static str, label: &str, key: &'static str, act: Act) -> Line {
    Line::Row(symbol, label.into(), key, act, true)
}

impl Files {
    fn pin_line(&self, path: &Path) -> Line {
        if self.store.pinned.iter().any(|p| p == path) { row("pin", "Unpin from the side", "", Act::Unpin(path.into())) } else { row("pin", "Pin to the side", "", Act::Pin(path.into())) }
    }

    /// For what is selected.
    pub fn item_menu(&self) -> Vec<Line> {
        let t = self.tab();
        let first = t.picked.iter().next().map(|i| (t.folder.path(i as usize), t.folder.items[i as usize].is(DIR)));
        let (one, n) = (t.picked.len() == 1, t.picked.len());
        let dir = one && first.as_ref().is_some_and(|f| f.1);
        let mut all = vec![row(if dir { "folder" } else { "outside" }, "Open", "Enter", Act::Open)];
        if dir {
            all.push(row("plus", "Open in a new tab", "Ctrl+Enter", Act::OpenTab));
        } else if one {
            all.push(row("outside", "Open with", MORE, Act::OpenWith));
        }
        if one && t.deep() {
            all.push(row("folder", "Show in its folder", if dir { "" } else { "Ctrl+Enter" }, Act::Whereabouts));
        }
        if one {
            all.push(row("eye", "Preview", "Space", Act::Look));
        }
        all.push(Line::Rule);
        all.push(row("cut", "Cut", "Ctrl+X", Act::Cut));
        all.push(row("copy", "Copy", "Ctrl+C", Act::Copy));
        if let (true, Some((path, _))) = (dir, &first) {
            all.push(Line::Row("paste", "Paste into this folder".into(), "", Act::PasteInto(path.clone()), paste::any() && !demo()));
        }
        all.push(row("link", if one { "Copy the path" } else { "Copy the paths" }, "Ctrl+Shift+C", Act::CopyPath));
        all.push(Line::Rule);
        if one {
            all.push(row("edit", "Rename", "F2", Act::Rename));
        }
        all.push(row("trash", &if one { "Delete".into() } else { format!("Delete {}", kinds::items(n)) }, "Delete", Act::Delete));
        all.push(Line::Rule);
        if let (true, Some((path, _))) = (dir, &first) {
            all.push(self.pin_line(path));
            all.push(row("terminal", "Open in Terminal", "", Act::Terminal));
        }
        all.push(row("info", "Properties", "Alt+Enter", Act::Properties));
        all.push(row("grid", "More options", MORE, Act::More));
        all
    }

    /// For the folder itself.
    pub fn ground_menu(&self) -> Vec<Line> {
        vec![
            row("new-folder", "New folder", "Ctrl+Shift+N", Act::NewFolder),
            Line::Row("paste", "Paste".into(), "Ctrl+V", Act::Paste, paste::any() && !demo()),
            Line::Row("undo", "Undo".into(), "Ctrl+Z", Act::Undo, !self.undo.is_empty()),
            Line::Rule,
            row("check", "Select all", "Ctrl+A", Act::SelectAll),
            row("refresh", "Refresh", "F5", Act::Refresh),
            Line::Rule,
            self.pin_line(&self.tab().path),
            row("link", "Copy the path", "Ctrl+Shift+C", Act::CopyPath),
            row("terminal", "Open in Terminal", "", Act::Terminal),
            row("info", "Properties", "Alt+Enter", Act::Properties),
            row("grid", "More options", MORE, Act::More),
        ]
    }

    /// For a place at the side.
    pub fn place_menu(&self, path: &Path) -> Vec<Line> {
        let mut all = vec![row("folder", "Open", "", Act::Go(path.into())), row("plus", "Open in a new tab", "", Act::GoTab(path.into()))];
        if self.store.pinned.iter().any(|p| p == path) {
            all.extend([Line::Rule, self.pin_line(path)]);
        }
        all.extend([Line::Rule, row("info", "Properties", "", Act::About(path.into()))]);
        all
    }

    pub fn view_menu(&self) -> Vec<Line> {
        let (s, now) = (&self.store, self.sort_of(self.tab()));
        let sort = |by, label| Line::Check(if now.down { "down" } else { "expand" }, label, Act::Sort(by), now.by == by);
        vec![
            Line::Check("list", "List", Act::Grid(false), !s.grid),
            Line::Check("grid", "Pictures", Act::Grid(true), s.grid),
            Line::Rule,
            sort(By::Name, "By name"),
            sort(By::Date, "By date"),
            sort(By::Kind, "By kind"),
            sort(By::Size, "By size"),
            Line::Rule,
            Line::Check("eye", "Hidden files", Act::Hidden, s.hidden),
            Line::Check("disk", "Folder sizes", Act::Sizes, s.sizes),
            Line::Size("Text", format!("{} %", s.text), Act::Text(-5), Act::Text(5)),
            Line::Size("Pictures", format!("{:.0}", s.picture), Act::Picture(-16), Act::Picture(16)),
        ]
    }

    /// Keys while a menu is open. Says whether the menu took it.
    pub fn menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = &mut self.menu else { return false };
        let n = m.lines.len();
        match key {
            "down" | "up" => {
                let by = if key == "down" { 1 } else { n - 1 };
                let mut at = m.picked.unwrap_or(if key == "down" { n - 1 } else { 0 });
                for _ in 0..n {
                    at = (at + by) % n;
                    if m.stops(at) {
                        m.picked = Some(at);
                        break;
                    }
                }
            }
            "enter" | "space" => match m.picked.and_then(|i| m.act(i)) {
                Some(act) => self.act(act, window, cx),
                None => match m.picked {
                    Some(i) => self.choose(i, cx),
                    None => self.menu = None,
                },
            },
            "left" | "backspace" if m.go_back() => {}
            "right" => {
                let more = m.picked.filter(|i| matches!(&m.lines[*i], Line::Extra(x, _) if !x.below.is_empty()) || matches!(m.act(*i), Some(Act::More | Act::OpenWith)));
                match more.map(|i| (i, m.act(i))) {
                    Some((_, Some(act))) => self.act(act, window, cx),
                    Some((i, None)) => self.choose(i, cx),
                    None => {}
                }
            }
            "left" => {}
            "escape" => self.menu = None,
            _ => {
                self.menu = None;
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    /// Asks other programs what they offer for the selected files, or which of them open `file`.
    /// The answer takes the place of the lines in this menu.
    pub fn ask_others(&mut self, mut menu: Open, file: Option<PathBuf>, window: &Window) {
        self.undos += 1;
        let turn = self.undos;
        let (tx, trouble) = (self.tx.clone(), self.tx.clone());
        let side = (18. * window.scale_factor()).round() as u32;
        if demo() {
            _ = tx.try_send(Word::Extras(turn, super::demo::extras(file.is_some())));
        } else {
            let tell: ask::Tell = Box::new(move |all| _ = tx.send_blocking(Word::Extras(turn, all)));
            let say: ask::Say = Box::new(move |why| {
                _ = trouble.send_blocking(Word::Extras(turn, vec![]));
                _ = trouble.send_blocking(Word::Trouble(why));
            });
            menu.choose = Some(match &file {
                Some(f) => ask::programs(self.window, f.clone(), side, tell, say),
                None => {
                    let (mut paths, folder) = (self.tab().paths(), self.tab().path.clone());
                    if paths.is_empty() {
                        paths.push(folder.clone());
                    }
                    ask::extras(self.window, paths, folder, tell, say)
                }
            });
        }
        let title = if file.is_some() { "Open with" } else { "More options" };
        let before = std::mem::replace(&mut menu.lines, vec![Line::Back(title.into()), Line::Rule, Line::Words("Asking the programs…")]);
        menu.before.push(before);
        (menu.turn, menu.picked) = (turn, None);
        self.menu = Some(menu);
    }

    /// The answer is there.
    pub fn others(&mut self, turn: u64, all: Vec<Extra>, cx: &mut Context<Self>) {
        let Some(m) = self.menu.as_mut().filter(|m| m.turn == turn && m.lines.iter().any(|l| matches!(l, Line::Words(_)))) else { return };
        m.lines.truncate(2);
        if all.is_empty() {
            m.lines.push(Line::Words("No program offers more"));
        }
        self.signs.drain(..).for_each(|p| cx.drop_image(p, None));
        m.lines.extend(all.into_iter().map(|x| Self::extra(x, &mut self.signs)));
        cx.notify();
    }

    fn extra(mut x: Extra, signs: &mut Vec<Arc<RenderImage>>) -> Line {
        if x.rule {
            return Line::Rule;
        }
        let sign = x.picture.take().map(|p| dust::picture(p.w, p.h, Arc::try_unwrap(p.bgra).unwrap_or_else(|b| b.to_vec())));
        signs.extend(sign.clone());
        Line::Extra(x, sign)
    }

    /// Takes a line that is no matter of ours.
    fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = &mut self.menu else { return };
        match m.lines.get(i) {
            Some(Line::Back(_)) => _ = m.go_back(),
            Some(Line::Extra(x, _)) if !x.below.is_empty() => {
                let mut lines = vec![Line::Back(x.label.clone()), Line::Rule];
                lines.extend(x.below.clone().into_iter().map(|x| Self::extra(x, &mut self.signs)));
                let before = std::mem::replace(&mut m.lines, lines);
                m.before.push(before);
                m.picked = None;
            }
            Some(Line::Extra(x, _)) => {
                let (id, label, choose) = (x.id, x.label.clone(), m.choose.take());
                self.menu = None;
                match choose.filter(|_| !away()) {
                    Some(c) => _ = c.send(id),
                    None => self.say(format!("“{label}” would run now"), false, cx),
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Does what a line says. With `stay` the menu opens again, because who tries sizes wants
    /// to go on trying.
    fn click(act: &Act, stay: bool, cx: &mut Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let (act, me) = (act.clone(), cx.entity());
        move |_, window, cx| {
            me.update(cx, |this, cx| {
                let at = this.menu.as_ref().map(|m| m.at);
                this.act(act.clone(), window, cx);
                if let (true, Some(at)) = (stay, at) {
                    this.menu = Some(Open::new(at, this.view_menu()));
                }
            })
        }
    }

    fn menu_line(&self, i: usize, l: &Line, picked: bool, cx: &mut Context<Self>) -> AnyElement {
        let base = |on: bool| {
            div().id(("line", i)).h(px(31.)).px(px(9.)).flex().items_center().gap(px(10.)).rounded(px(8.)).when(picked, |d| d.bg(ink(0.09))).map(|d| if on { d.cursor_pointer().hover(|s| s.bg(ink(0.09))) } else { d.opacity(0.35) })
        };
        match l {
            Line::Words(words) => note(*words).px(px(9.)).py(px(8.)).text_size(pt(12.5)).into_any_element(),
            Line::Back(label) => base(true)
                .child(icon("back", 16., ink(0.75)))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(label.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx)))
                .into_any_element(),
            Line::Extra(x, sign) => {
                let sign = div().size(px(18.)).mx(px(-1.)).flex_none().flex().items_center().justify_center().map(|d| match sign {
                    Some(p) => {
                        // Never larger than it was made, and in its own shape.
                        let (s, room) = (p.size(0), 18.);
                        let (w, h) = (s.width.0.max(1) as f32, s.height.0.max(1) as f32);
                        let by = (room / w).min(room / h).min(1.);
                        d.child(picture(p.clone(), 0.).w(px(w * by)).h(px(h * by)))
                    }
                    None if x.on => d.child(icon("check", 15., blue())),
                    None => d,
                });
                let d = base(x.able).child(sign).child(div().flex_1().min_w_0().truncate().child(x.label.clone())).when(!x.below.is_empty(), |d| d.child(div().flex_none().text_color(ink(FAINT)).child(MORE)));
                if x.able { d.on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx))).into_any_element() } else { d.into_any_element() }
            }
            Line::Rule => div().h(px(1.)).mx(px(8.)).my(px(5.)).bg(ink(0.07)).into_any_element(),
            Line::Row(symbol, label, key, act, on) => {
                let d = base(*on).child(icon(symbol, 16., ink(0.75))).child(div().flex_1().min_w_0().truncate().child(label.clone())).child(div().flex_none().text_size(pt(11.)).text_color(ink(FAINT)).child(*key));
                if *on { d.on_click(Self::click(act, false, cx)).into_any_element() } else { d.into_any_element() }
            }
            Line::Check(symbol, label, act, on) => base(true).child(icon(symbol, 16., if *on { blue() } else { ink(0.55) })).child(div().flex_1().child(*label)).when(*on, |d| d.child(icon("check", 15., blue()))).on_click(Self::click(act, true, cx)).into_any_element(),
            Line::Size(label, value, less, more) => div()
                .h(px(36.))
                .pl(px(9.))
                .flex()
                .items_center()
                .child(div().flex_1().child(*label))
                .child(button(("less", i), "min", 28.).on_click(Self::click(less, true, cx)))
                .child(div().w(px(50.)).text_center().text_color(ink(SOFT)).child(value.clone()))
                .child(button(("more", i), "plus", 28.).on_click(Self::click(more, true, cx)))
                .into_any_element(),
        }
    }

    /// Everything above the list. It covers the window, so that a click elsewhere closes it.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut all = vec![];
        let cover = |id: &'static str, dark: f32| div().id(id).absolute().inset_0().occlude().bg(black().opacity(dark));
        if self.look.is_some() {
            let look = self.look_panel(window, cx);
            all.push(deferred(cover("look", 0.45).flex().items_center().justify_center().on_any_mouse_down(cx.listener(|this, _, _, cx| this.shut_look(cx))).child(look)).with_priority(1).into_any_element());
        }
        if let Some(about) = self.about_panel(window, cx) {
            all.push(deferred(cover("about", 0.45).flex().items_center().justify_center().on_any_mouse_down(cx.listener(|this, _, _, cx| this.shut_about(cx))).child(about)).with_priority(1).into_any_element());
        }
        if self.menu.is_none() {
            self.signs.drain(..).for_each(|p| cx.drop_image(p, None));
        }
        if let Some(a) = &self.ask {
            let what = match &a.paths[..] {
                [one] => format!("“{}” will be gone for good.", plain(one)),
                all => format!("{} will be gone for good.", kinds::items(all.len())),
            };
            let panel = panel()
                .w(px(400.))
                .p(px(22.))
                .flex()
                .flex_col()
                .child(div().text_size(pt(16.)).font_weight(FontWeight::BOLD).child("Delete permanently?"))
                .child(note(what).pt(px(8.)).text_size(pt(13.)).line_clamp(3))
                .child(note("It will not be in the Recycle Bin, and nothing can bring it back.").pt(px(4.)).text_size(pt(13.)))
                .child(
                    div()
                        .pt(px(20.))
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(chip("keep", "Keep", false).on_click(cx.listener(|this, _, _, cx| {
                            this.ask = None;
                            cx.notify();
                        })))
                        .child(chip("erase", "Delete", false).bg(rgb(0xD9503C)).hover(|s| s.bg(rgb(0xC8412F))).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(a) = this.ask.take() {
                                this.work(Job::Erase(a.paths), cx);
                            }
                            cx.notify();
                        }))),
                )
                .occlude();
            all.push(deferred(cover("ask", 0.5).flex().items_center().justify_center().child(panel.with_animation("ask-in", Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()), |d, t| d.opacity(t).mt(px(10. * (1. - t)))))).with_priority(2).into_any_element());
        }
        if let Some(m) = &self.menu {
            let lines: Vec<_> = m.lines.iter().enumerate().map(|(i, l)| self.menu_line(i, l, m.picked == Some(i), cx)).collect();
            let wide = if m.before.is_empty() { WIDE } else { WIDE + 28. };
            let menu = panel().w(px(wide + 24. * (self.store.text as f32 / 100. - 1.))).max_h(window.viewport_size().height - px(16.)).p(px(6.)).text_size(pt(13.)).occlude().id("menu-lines").overflow_y_scroll().children(lines.into_iter().map(|l| div().flex_none().child(l)));
            let menu = menu.with_animation("menu-in", Animation::new(Duration::from_millis(120)).with_easing(ease_out_quint()), |d, t| d.opacity(t));
            let shut = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.menu = None;
                cx.notify();
            });
            all.push(deferred(cover("menu", 0.).on_any_mouse_down(shut).child(anchored().position(m.at).snap_to_window_with_margin(px(8.)).child(menu))).with_priority(3).into_any_element());
        }
        all
    }
}

/// The ground of everything that opens above the list.
pub fn panel() -> Div {
    let shadow = BoxShadow { color: black().opacity(0.5), offset: point(px(0.), px(12.)), blur_radius: px(32.), spread_radius: px(0.), inset: false };
    div().rounded(px(14.)).bg(rgb(0x1A1D23)).border_1().border_color(ink(0.09)).shadow(vec![shadow])
}
