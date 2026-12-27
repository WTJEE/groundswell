//! Above the list: tabs, the way to the folder and the tools. Below it: how much there is.

use super::menu;
use super::*;

/// The folders on the way to this one, from the drive on.
fn crumbs(path: &Path) -> Vec<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = path.ancestors().map(|a| (plain(a), a.to_path_buf())).filter(|a| !a.0.is_empty()).collect();
    all.reverse();
    all
}

impl Files {
    fn tool(&self, id: &'static str, symbol: &'static str, tip: &'static str, act: Act, on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let b = button(id, symbol, 32.).tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into());
        if on { b.on_click(cx.listener(move |this, _, window, cx| this.act(act.clone(), window, cx))) } else { b.opacity(0.3).cursor_default() }
    }

    pub fn top(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.tab();
        let wide = f32::from(window.viewport_size().width) - self.side_width(window);
        let grid = self.store.grid;
        let find_wide = (wide * 0.5).clamp(230., 480.);
        let find = t.find.as_ref().map(|f| {
            let (everywhere, inside) = (f.everywhere, f.inside);
            let narrow = find_wide < 340.;
            div()
                .flex_none()
                .w(px(find_wide))
                .h(px(34.))
                .pl(px(10.))
                .pr(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(10.))
                .bg(ink(0.07))
                .child(icon("search", 16., blue()))
                .child(div().flex_1().min_w_0().child(f.input.clone()))
                .child(link("find-what", if inside { "In files" } else { "Names" }).tooltip(move |_, cx| cx.new(|_| Tip(if inside { "Look for names  (Ctrl+F)".into() } else { "Look inside of files  (Ctrl+G)".into() })).into()).on_click(cx.listener(move |this, _, window, cx| this.act(if inside { Act::Find } else { Act::FindInside }, window, cx))))
                .children((!inside && !narrow).then(|| link("find-where", if everywhere { "Everywhere" } else { "This folder" }).tooltip(move |_, cx| cx.new(|_| Tip(if everywhere { "Look in this folder  (Ctrl+F)".into() } else { "Look on all drives  (Ctrl+Shift+F)".into() })).into()).on_click(cx.listener(move |this, _, window, cx| this.act(if everywhere { Act::Find } else { Act::FindAll }, window, cx)))))
                .child(button("find-off", "close", 22.).on_click(cx.listener(|this, _, window, cx| this.shut_find(window, cx))))
        });
        let tools = div()
            .flex_none()
            .h(px(46.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(self.tool("back-tool", "back", "Back", Act::Back, !t.back.is_empty(), cx))
            .child(self.tool("ahead-tool", "right", "Forward", Act::Forward, !t.forward.is_empty(), cx))
            .child(self.tool("up-tool", "up", "Up", Act::Up, t.path.parent().is_some(), cx))
            .child(div().flex_1().min_w_0().px(px(6.)).child(self.path(wide - 330. - if find.is_some() { find_wide - 40. } else { 0. }, cx)))
            .map(|d| match find {
                Some(f) => d.child(f),
                None => d.child(self.tool("find-tool", "search", "Find  (Ctrl+F)", Act::Find, true, cx)),
            })
            .child(self.tool("new-tool", "new-folder", "New folder  (Ctrl+Shift+N)", Act::NewFolder, true, cx))
            .child(self.tool("tab-tool", "plus", "New tab  (Ctrl+T)", Act::NewTab, true, cx))
            .child(self.tool("view-tool", if grid { "list" } else { "grid" }, if grid { "As a list  (Ctrl+1)" } else { "As pictures  (Ctrl+2)" }, Act::Grid(!grid), true, cx))
            .child(button("more-tool", "sliders", 32.).tooltip(|_, cx| cx.new(|_| Tip("View".into())).into()).on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                this.menu = Some(menu::Open::new(e.position(), this.view_menu()));
                cx.notify();
            })));
        div().flex_none().children((self.tabs.len() > 1).then(|| self.strip(cx))).child(tools)
    }

    fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tabs = self.tabs.iter().enumerate().map(|(i, t)| {
            let on = i == self.now;
            let el = div()
                .id(("tab", t.id as usize))
                .group("tab")
                .flex_1()
                .min_w(px(56.))
                .max_w(px(210.))
                .h(px(32.))
                .pl(px(12.))
                .pr(px(5.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .cursor_pointer()
                .map(|d| if on { d.bg(ink(0.10)) } else { d.text_color(ink(SOFT)).hover(|s| s.bg(ink(0.05))) })
                .child(icon("folder", 15., if on { blue() } else { ink(FAINT) }))
                .child(div().flex_1().min_w_0().truncate().text_size(pt(12.5)).child(t.label()))
                .child(button(("shut", t.id as usize), "close", 22.).opacity(if on { 1. } else { 0. }).group_hover("tab", |s| s.opacity(1.)).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_tab(i, window, cx);
                })))
                .on_click(cx.listener(move |this, _, window, cx| if i < this.tabs.len() { this.show_tab(i, window, cx) }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(i, window, cx)));
            self.target(el, t.path.clone(), cx)
        });
        div().id("tabs").px(px(10.)).pt(px(2.)).flex().gap(px(3.)).children(tabs.collect::<Vec<_>>())
    }

    /// The way to the folder, each part of it a button. `room` says how much of it fits.
    fn path(&self, room: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bar = div().id("path").w_full().h(px(34.)).px(px(6.)).flex().items_center().rounded(px(10.)).bg(ink(0.05)).overflow_hidden();
        if let Some((input, _)) = &self.typing {
            return bar.bg(ink(0.09)).px(px(12.)).child(input.clone());
        }
        let all = crumbs(&self.tab().path);
        // The last ones say most, so the first ones make way.
        let size = 7.6 * self.store.text as f32 / 100.;
        let (mut left, mut from) = (room - 30., all.len());
        while from > 0 {
            left -= (all[from - 1].0.chars().count() as f32 * size).min(220.) + 32.;
            if left < 0. && from < all.len() {
                break;
            }
            from -= 1;
        }
        let last = all.len().saturating_sub(1);
        let mut parts: Vec<AnyElement> = vec![];
        if from > 0 {
            parts.push(button("way", "dots", 26.).on_click(cx.listener(|this, _, window, cx| this.act(Act::Path, window, cx))).into_any_element());
            parts.push(icon("right", 11., ink(0.3)).into_any_element());
        }
        for (i, (name, path)) in all.into_iter().enumerate().skip(from) {
            let to = path.clone();
            let el = div()
                .id(("crumb", i))
                .h(px(26.))
                .px(px(8.))
                .max_w(px(236.))
                .min_w_0()
                .flex()
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .text_color(ink(if i == last { TEXT } else { SOFT }))
                .when(i == last, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(|s| s.bg(ink(0.08)).text_color(ink(TEXT)))
                .child(div().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    // On the last one there is nowhere to go.
                    if this.tab().path == to { this.act(Act::Path, window, cx) } else { this.act(Act::Go(to.clone()), window, cx) }
                }));
            parts.push(self.target(el, path, cx).into_any_element());
            if i < last {
                parts.push(icon("right", 11., ink(0.3)).into_any_element());
            }
        }
        bar.cursor(CursorStyle::IBeam).children(parts).on_click(cx.listener(|this, _, window, cx| this.act(Act::Path, window, cx)))
    }

    pub fn foot(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.tab();
        // Answers from everywhere come faster than anybody could stop them.
        let going = t.find.as_ref().is_some_and(|f| f.going && !f.everywhere);
        let everywhere = t.find.as_ref().filter(|f| f.everywhere);
        let n = t.rows.shown.len();
        let inside = t.find.as_ref().filter(|_| t.inside());
        let left_out = inside.map(|f| f.seen.left_out()).filter(|l| !l.is_empty());
        let mut words = if let Some(f) = inside {
            let files = f.seen.files.load(Relaxed);
            let more = if f.seen.full.load(Relaxed) { ", and there are more" } else if going { " so far" } else { "" };
            format!("{} line{}{more} in {} file{}", kinds::count(n), if n == 1 { "" } else { "s" }, kinds::count(files), if files == 1 { "" } else { "s" })
        } else if let Some(f) = everywhere.filter(|_| t.deep()) {
            let more = if n == FIRST { ", the best ones first. Enter shows all" } else if n >= folder::MOST { ", and there are more" } else { "" };
            let wait = if f.missing.is_empty() { String::new() } else { format!("   {} still being read", f.missing.iter().map(|m| m.trim_end_matches('\\')).collect::<Vec<_>>().join(" ")) };
            format!("{} found{more}{wait}", kinds::count(n))
        } else if t.deep() {
            format!("{} found{}", kinds::count(n), if going { " so far" } else if n >= folder::MOST { ", and there are more" } else { "" })
        } else if !t.typed.is_empty() {
            format!("{} of {}. Enter looks in the folders below", kinds::count(n), kinds::items(t.rows.all.len()))
        } else if matches!(t.state, State::Trouble(_)) {
            String::new()
        } else {
            let whole = weigh::known(&t.path).filter(|w| self.store.sizes && w.size > 0);
            kinds::items(n) + &whole.map_or(String::new(), |w| format!(", {}{}", kinds::size(w.size), if w.sure { "" } else { " so far" }))
        };
        if t.picked.len() > 0 {
            words += &format!("   {} selected", kinds::count(t.picked.len()));
            // Folders count with what is in them, if there are not too many to ask.
            let folders: u64 = if self.store.sizes && t.picked.len() < 1000 { t.picked.iter().map(|i| i as usize).filter(|i| t.folder.items[*i].is(DIR)).filter_map(|i| weigh::known(&t.folder.path(i))).map(|w| w.size).sum() } else { 0 };
            if t.picked.bytes + folders > 0 && inside.is_none() {
                words += &format!(", {}", kinds::size(t.picked.bytes + folders));
            }
        }
        let said = self.rename.as_ref().and_then(|r| r.trouble).map(|why| (SharedString::from(why), true, None)).or_else(|| self.note.as_ref().map(|n| (n.text.clone(), n.bad, n.undo)));
        div()
            .flex_none()
            .h(px(32.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(pt(12.))
            .text_color(ink(FAINT))
            .child(div().flex_none().child(words))
            .children(left_out.map(|l| {
                let tip = SharedString::from(format!("Not looked into: {l}"));
                div().id("left-out").min_w_0().truncate().child(format!("Left out: {l}")).tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
            }))
            .when(going, |d| d.child(link("stop", "Stop").on_click(cx.listener(|this, _, _, cx| this.stop_search(cx)))))
            .child(div().flex_1())
            .children(said.map(|(text, bad, undo)| {
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().min_w_0().truncate().text_color(if bad { rgb(0xFF8E7C).into() } else { ink(0.8) }).child(text))
                    .when_some(undo, |d, id| d.child(link("undo", "Undo").on_click(cx.listener(move |this, _, window, cx| this.act(Act::UndoThis(id), window, cx)))))
            }))
    }
}

/// A word that can be clicked.
fn link(id: &'static str, label: &'static str) -> Stateful<Div> {
    div().id(id).flex_none().h(px(28.)).px(px(8.)).flex().items_center().rounded(px(7.)).cursor_pointer().font_weight(FontWeight::SEMIBOLD).text_color(blue()).hover(|s| s.bg(ink(0.07))).child(label)
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(4.)).child(div().px(px(10.)).py(px(6.)).rounded(px(8.)).bg(rgb(0x22252B)).border_1().border_color(ink(0.08)).font_family("Inter").text_size(pt(12.)).text_color(ink(TEXT)).max_w(px(420.)).child(self.0.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, crumbs};

    #[test]
    fn the_way_to_a_folder() {
        let names = |p: &str| crumbs(Path::new(p)).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(names(r"C:\a b\c"), ["C:", "a b", "c"]);
        assert_eq!(names(r"\\server\share\x"), [r"\\server\share", "x"]);
        assert_eq!(crumbs(Path::new(r"C:\a"))[0].1, Path::new(r"C:\"));
    }
}
