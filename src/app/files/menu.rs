//! What opens above the list: menus, the question before deleting for good, and the preview.

use super::*;
use crate::app::demo;
use crate::sys::folder::By;

const WIDE: f32 = 248.0;

pub enum Line {
    /// Symbol, words, the key for it, what it does, and whether it can be done now.
    Row(&'static str, String, &'static str, Act, bool),
    /// Something that is on or off.
    Check(&'static str, &'static str, Act, bool),
    /// Something with a size: its name, how large it is, and what makes it smaller and larger.
    Size(&'static str, String, Act, Act),
    Rule,
}

pub struct Open {
    at: Point<Pixels>,
    lines: Vec<Line>,
    picked: Option<usize>,
}

impl Open {
    pub fn new(at: Point<Pixels>, lines: Vec<Line>) -> Self {
        Self { at, lines, picked: None }
    }

    fn act(&self, i: usize) -> Option<Act> {
        match self.lines.get(i)? {
            Line::Row(.., act, true) | Line::Check(.., act, _) => Some(act.clone()),
            _ => None,
        }
    }
}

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
            all.push(row("grid", "Open with…", "", Act::OpenWith));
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
        all.push(row("windows", "More options", "", Act::More));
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
            row("windows", "More options", "", Act::More),
        ]
    }

    /// For a place at the side.
    pub fn place_menu(&self, path: &Path) -> Vec<Line> {
        let mut all = vec![row("folder", "Open", "", Act::Go(path.into())), row("plus", "Open in a new tab", "", Act::GoTab(path.into()))];
        if self.store.pinned.iter().any(|p| p == path) {
            all.extend([Line::Rule, self.pin_line(path)]);
        }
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
                    if m.act(at).is_some() {
                        m.picked = Some(at);
                        break;
                    }
                }
            }
            "enter" | "space" => match m.picked.and_then(|i| m.act(i)) {
                Some(act) => self.act(act, window, cx),
                None => self.menu = None,
            },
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
            let menu = panel().w(px(WIDE + 24. * (self.store.text as f32 / 100. - 1.))).p(px(6.)).text_size(pt(13.)).occlude().children(lines);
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
