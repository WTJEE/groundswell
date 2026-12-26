//! The places beside the list.

use super::menu;
use super::*;

const ROW: f32 = 30.0;

impl Files {
    fn spot(&self, id: impl Into<ElementId>, symbol: &'static str, name: String, path: PathBuf, cx: &mut Context<Self>) -> Stateful<Div> {
        let here = self.tab().path.as_os_str().eq_ignore_ascii_case(&path);
        let (go, tab, menu_path) = (path.clone(), path.clone(), path.clone());
        let el = div()
            .id(id)
            .min_h(px(ROW))
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .map(|d| if here { d.bg(ink(0.09)).text_color(ink(TEXT)) } else { d.text_color(ink(0.8)).hover(|s| s.bg(ink(0.05))) })
            .child(icon(symbol, 17., if here { blue() } else { ink(SOFT) }))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .on_click(cx.listener(move |this, _, window, cx| this.act(Act::Go(go.clone()), window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.act(Act::GoTab(tab.clone()), window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.menu = Some(menu::Open::new(e.position, this.place_menu(&menu_path)));
                cx.notify();
            }));
        self.target(el, path, cx)
    }

    /// As wide as the owner made it, but never most of a small window.
    pub fn side_width(&self, window: &Window) -> f32 {
        self.store.side.min((f32::from(window.viewport_size().width) * 0.32).max(140.))
    }

    pub fn side(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let head = |t: &'static str| title(t).text_size(pt(11.5)).text_color(ink(FAINT)).px(px(10.)).pt(px(16.)).pb(px(5.));
        let mut all: Vec<AnyElement> = vec![];
        for (i, p) in self.places.iter().enumerate() {
            all.push(self.spot(("place", i), p.symbol, p.name.clone(), p.path.clone(), cx).into_any_element());
        }
        if !self.store.pinned.is_empty() {
            all.push(head("Pinned").into_any_element());
        }
        for (i, p) in self.store.pinned.iter().enumerate() {
            all.push(self.spot(("pinned", i), "folder", plain(p), p.clone(), cx).into_any_element());
        }
        if !self.drives.is_empty() {
            all.push(head("Drives").into_any_element());
        }
        for (i, d) in self.drives.iter().enumerate() {
            let used = if d.total == 0 { 0. } else { 1. - d.free as f32 / d.total as f32 };
            let bar = div().h(px(3.)).w_full().rounded_full().bg(ink(0.10)).child(div().h_full().w(relative(used)).rounded_full().bg(if used > 0.92 { rgb(0xE5604D).into() } else { blue() }));
            let el = self.spot(("drive", i), if d.loose { "stick" } else { "disk" }, d.name.clone(), d.path.clone(), cx);
            let free = div().pl(px(37.)).pr(px(10.)).pb(px(8.)).flex().flex_col().gap(px(5.)).child(note(format!("{} free of {}", kinds::size(d.free), kinds::size(d.total))).text_size(pt(11.)).text_color(ink(FAINT)).truncate()).child(bar);
            all.push(div().flex_none().child(el).child(free).into_any_element());
        }
        let grip = div().id("side-edge").absolute().right(px(-3.)).top_0().h_full().w(px(7.)).cursor(CursorStyle::ResizeColumn).on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, _| {
            this.hold = Some(Hold::Edge(3, e.position.x, this.side_width(window)));
        }));
        div()
            .relative()
            .flex_none()
            .w(px(self.side_width(window)))
            .h_full()
            .border_r_1()
            .border_color(ink(0.05))
            .child(div().id("places").size_full().px(px(8.)).pt(px(2.)).pb(px(12.)).flex().flex_col().gap(px(1.)).overflow_y_scroll().children(all))
            .child(grip)
    }
}
