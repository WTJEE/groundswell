//! What is in the folder: as a list with columns, or as pictures side by side.

use super::gallery::{ICONS, fitted};
use crate::app::glyph::For;
use super::menu;
use super::*;
use crate::app::away;
use crate::sys::drag;
use crate::sys::folder::{By, HIDDEN, Line};
use crate::sys::inside::Needle;
use std::ops::Range;

/// Room left and right of the rows.
const EDGE: f32 = 10.0;
/// The scroll bar and the area where it can be gripped.
const BAR: f32 = 14.0;

/// Our own files on their way to somewhere.
pub struct Drag;

/// What the pointer carries.
struct Ghost(SharedString, Point<Pixels>);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.1.x + px(12.)).pt(self.1.y + px(10.)).child(
            div()
                .px(px(12.))
                .h(px(30.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .bg(blue())
                .text_color(rgb(0x061022))
                .text_size(pt(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon("copy", 15., rgb(0x061022).into()))
                .child(div().max_w(px(220.)).truncate().child(self.0.clone())),
        )
    }
}

/// How a place looks while files are held above it.
fn lit(s: StyleRefinement) -> StyleRefinement {
    s.bg(blue().opacity(0.26))
}

impl Files {
    /// Lets files be dropped here, and shows it.
    pub fn target<E: InteractiveElement>(&self, el: E, to: PathBuf, cx: &mut Context<Self>) -> E {
        self.takes_others(self.takes_own(el, to.clone(), cx), to, cx).drag_over::<Drag>(|s, _, _, _| lit(s)).drag_over::<ExternalPaths>(|s, _, _, _| lit(s))
    }

    /// Lets files of this window be dropped here.
    fn takes_own<E: InteractiveElement>(&self, el: E, to: PathBuf, cx: &mut Context<Self>) -> E {
        el.on_drop(cx.listener(move |this, _: &Drag, window, cx| {
            let paths = std::mem::take(&mut this.dragged);
            this.drop_into(&paths, &to, window.modifiers(), false, cx);
        }))
    }

    /// Lets files of other programs be dropped here.
    fn takes_others<E: InteractiveElement>(&self, el: E, to: PathBuf, cx: &mut Context<Self>) -> E {
        el.on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
            // The window hears of no keys while another program drags.
            let (control, shift) = drag::keys();
            this.drop_into(paths.paths(), &to, Modifiers { control, shift, ..Default::default() }, true, cx);
        }))
    }

    /// Lets the selection be dragged away by this element.
    fn handle<E: StatefulInteractiveElement>(&self, el: E, cx: &mut Context<Self>) -> E {
        let me = cx.entity();
        el.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.on_name = true)).on_drag(Drag, move |_, at, _, cx| {
            let label = me.update(cx, |this, _| {
                (this.hold, this.off) = (None, None);
                this.dragged = Arc::new(this.tab().paths());
                match &this.dragged[..] {
                    [one] => plain(one),
                    all => kinds::items(all.len()),
                }
            });
            cx.new(|_| Ghost(label.into(), at))
        })
    }

    /// Files that leave the window go on to other programs.
    pub fn leaving(&mut self, e: &DragMoveEvent<Drag>, window: &mut Window, cx: &mut Context<Self>) {
        let (at, room) = (e.event.position, window.viewport_size());
        if at.x >= px(0.) && at.y >= px(0.) && at.x < room.width && at.y < room.height || away() || super::super::demo() {
            return;
        }
        cx.stop_active_drag(window);
        if let Some(why) = crate::sys::act::refused(&*self.dragged) {
            return self.say(why, true, cx);
        }
        let (paths, from, view) = (std::mem::take(&mut self.dragged).to_vec(), self.window, window.window_handle());
        cx.spawn(async move |_, cx| {
            // From here on Windows keeps the mouse for itself. For GPUI the button comes up now,
            // and far away, so that nothing counts as clicked.
            let up = MouseUpEvent { button: MouseButton::Left, position: point(px(-1e4), px(-1e4)), modifiers: Modifiers::default(), click_count: 1 };
            _ = view.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseUp(up), cx));
            _ = drag::begin(from, paths, false).recv().await;
        })
        .detach();
    }

    fn row_height(&self) -> f32 {
        (18. + 12. * self.store.text as f32 / 100.).round()
    }

    /// Width and height of an item among pictures.
    fn cell(&self) -> (f32, f32) {
        let p = self.store.picture;
        (p + 24., (p * 0.8).round() + 20. + 32. * self.store.text as f32 / 100.)
    }

    fn line_height(&self) -> f32 {
        if self.grid() { self.cell().1 } else { self.row_height() }
    }

    fn base(&self) -> ScrollHandle {
        self.tab().scroll.0.borrow().base_handle.clone()
    }

    /// How many lines there is room for.
    pub fn page(&self) -> usize {
        ((f32::from(self.base().bounds().size.height) / self.line_height()) as usize).max(2) - 1
    }

    /// The item at the top.
    pub fn first_row(&self) -> usize {
        let line = (-f32::from(self.base().offset().y) / self.line_height()).round().max(0.) as usize;
        line * if self.grid() { self.columns } else { 1 }
    }

    fn lines(&self) -> usize {
        self.tab().rows.shown.len().div_ceil(if self.grid() { self.columns } else { 1 })
    }

    pub fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wide = f32::from(window.viewport_size().width) - self.side_width(window) - BAR - 2. * EDGE;
        self.columns = ((wide / self.cell().0) as usize).max(1);
        // What is left over is shared by all.
        self.cell_width = (wide / self.columns as f32).floor();
        let t = self.tab();
        let empty = t.rows.shown.is_empty();
        let body = if empty {
            self.nothing(cx).into_any_element()
        } else if self.grid() {
            uniform_list(("grid", t.id as usize), self.lines(), cx.processor(|this, lines: Range<usize>, window, cx| this.cells(lines, window, cx))).track_scroll(&t.scroll).size_full().into_any_element()
        } else {
            uniform_list(("list", t.id as usize), t.rows.shown.len(), cx.processor(move |this, rows: Range<usize>, window, cx| this.rows(rows, wide, window, cx))).track_scroll(&t.scroll).size_full().into_any_element()
        };
        let here = t.path.clone();
        let area = div()
            .id("area")
            .flex_1()
            .min_h_0()
            .relative()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed_ground))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
                if !std::mem::take(&mut this.on_name) {
                    this.tab_mut().pick_none();
                    this.menu = Some(menu::Open::new(e.position, this.ground_menu()));
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                if e.modifiers.control {
                    let up = e.delta.pixel_delta(px(20.)).y > px(0.);
                    let by = if up { 1 } else { -1 };
                    this.act(if this.grid() { Act::Picture(by * 16) } else { Act::Text(by * 5) }, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(body)
            .children(self.bar(cx))
            .children(self.band());
        // Between finds there is no folder to drop them into.
        let area = if self.tab().deep() { area } else { self.takes_own(area, here.clone(), cx) };
        let narrow = !self.grid() && !empty;
        div().size_full().flex().flex_col().children(narrow.then(|| self.heads(wide, cx))).child(self.takes_others(area, here, cx).drag_over::<ExternalPaths>(|s, _, _, _| s.bg(blue().opacity(0.07))))
    }

    /// The columns there is room for: date, kind and size.
    fn widths(&self, wide: f32) -> [f32; 3] {
        let mut w = self.store.columns.map(|c| c * self.store.text as f32 / 100.);
        // Many finds have the same name, and only the folder tells them apart.
        if self.tab().deep() {
            w[1] = w[1].max((wide * 0.34).min(520.));
        }
        for i in [1, 0, 2] {
            if wide - w.iter().sum::<f32>() < 200. {
                w[i] = 0.;
            }
        }
        w
    }

    /// Of a row with a line of a file in it: the name, the line and the folder.
    fn shares(wide: f32) -> [f32; 3] {
        let (name, folder) = ((wide * 0.25).clamp(150., 300.), if wide < 620. { 0. } else { (wide * 0.22).min(320.) });
        [name, wide - name - folder - 18., folder]
    }

    fn heads(&self, wide: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sort = self.sort_of(self.tab());
        let head = |by: By, label: &'static str, cx: &mut Context<Self>| {
            let on = sort.by == by;
            div()
                .id(label)
                .h_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_color(ink(if on { TEXT } else { FAINT }))
                .hover(|s| s.text_color(ink(TEXT)))
                .child(label)
                .when(on, |d| d.child(icon(if sort.down { "down" } else { "expand" }, 12., blue())))
                .on_click(cx.listener(move |this, _, window, cx| this.act(Act::Sort(by), window, cx)))
        };
        let kind = if self.tab().deep() { "Folder" } else { "Kind" };
        let w = self.widths(wide);
        // As wide as the rows, whatever the frame of the window takes.
        let all = div().flex_none().h(px(28.)).ml(px(EDGE)).w(px(wide)).px(px(9.)).flex().items_center().text_size(pt(12.));
        if self.tab().inside() {
            let [name, line, folder] = Self::shares(wide);
            let word = |w: f32, text: &'static str| div().w(px(w)).flex_none().text_color(ink(FAINT)).child(text);
            return all.child(div().w(px(name)).flex_none().h_full().flex().child(head(By::Name, "Name", cx))).child(word(line, "Line")).children((folder > 0.).then(|| word(folder, "Folder")));
        }
        all
            .child(div().flex_1().min_w_0().h_full().child(head(By::Name, "Name", cx)))
            .children([(By::Date, "Changed"), (By::Kind, kind), (By::Size, "Size")].into_iter().enumerate().filter(|(i, _)| w[*i] > 0.).map(|(i, (by, label))| {
                let grip = div().id(("edge", i)).absolute().left(px(-10.)).top_0().h_full().w(px(12.)).cursor(CursorStyle::ResizeColumn).on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.hold = Some(Hold::Edge(i, e.position.x, this.store.columns[i]));
                    cx.stop_propagation();
                }));
                div().relative().w(px(w[i])).pl(px(4.)).h_full().flex().when(by == By::Size, |d| d.justify_end()).child(grip).child(head(by, label, cx))
            }).collect::<Vec<_>>())
    }

    /// What every item can do, whatever it looks like.
    fn item(&self, el: Stateful<Div>, i: u32, row: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.tab();
        let (on, cursor, dir) = (t.picked.has(i), t.cursor == Some(i), t.folder.items[i as usize].is(DIR));
        let el = el
            .rounded(px(7.))
            .border_1()
            .border_color(if cursor && t.picked.len() != 1 { blue().opacity(0.5) } else { transparent_black() })
            .map(|d| if on { d.bg(blue().opacity(0.20)) } else { d.hover(|s| s.bg(ink(0.045))) })
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| this.pressed(row, e, window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| {
                let t = this.tab();
                if let Some(i) = t.rows.shown.get(row).filter(|i| t.folder.items[**i as usize].is(DIR)) {
                    this.new_tab(t.folder.path(*i as usize), false, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.on_name = true;
                let t = this.tab_mut();
                let Some(i) = t.rows.shown.get(row).copied() else { return };
                if !t.picked.has(i) {
                    t.pick_one(i);
                }
                this.menu = Some(menu::Open::new(e.position, this.item_menu()));
                cx.notify();
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                let m = e.modifiers();
                if let Some(i) = this.off.take() {
                    let t = this.tab_mut();
                    let f = t.folder.clone();
                    t.picked.set(&f, i, false);
                    return cx.notify();
                }
                if m.control || m.shift {
                    return;
                }
                if e.click_count() == 2 {
                    return this.act(Act::Open, window, cx);
                }
                // One of several was clicked and not dragged away.
                let t = this.tab_mut();
                if let Some(i) = t.rows.shown.get(row).copied().filter(|_| t.picked.len() > 1) {
                    t.pick_one(i);
                    cx.notify();
                }
            }));
        if dir { self.target(el, t.folder.path(i as usize), cx) } else { el }
    }

    fn pressed(&mut self, row: usize, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let on_name = self.on_name;
        self.off = None;
        let t = self.tab_mut();
        let Some(i) = t.rows.shown.get(row).copied() else { return };
        if e.modifiers.shift {
            t.pick_to(row, e.modifiers.control);
        } else if e.modifiers.control {
            let (f, off) = (t.folder.clone(), t.picked.has(i).then_some(i));
            t.picked.set(&f, i, true);
            (t.cursor, t.anchor) = (Some(i), Some(i));
            t.chosen();
            self.off = off;
        } else if !t.picked.has(i) || !on_name {
            t.pick_one(i);
        }
        self.look_moved(cx);
        cx.notify();
    }

    /// Where the pointer is in the list, as if it were not scrolled.
    fn within(&self, p: Point<Pixels>) -> Point<Pixels> {
        let base = self.base();
        p - base.bounds().origin - base.offset()
    }

    /// The mouse went down somewhere in the list; if it was on no name, a frame begins.
    fn pressed_ground(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if std::mem::take(&mut self.on_name) || self.tab().rows.shown.is_empty() {
            return;
        }
        let at = self.within(e.position);
        let on_item = self.row_at(at).is_some();
        let t = self.tab_mut();
        if !on_item && !e.modifiers.control && !e.modifiers.shift {
            t.pick_none();
        }
        let before = if e.modifiers.control { t.picked.clone() } else { Picked::default() };
        self.hold = Some(Hold::Band { from: at, to: at, before });
        cx.notify();
    }

    fn row_at(&self, p: Point<Pixels>) -> Option<usize> {
        let (columns, w) = if self.grid() { (self.columns, self.cell_width) } else { (1, f32::MAX) };
        let column = ((f32::from(p.x) - EDGE) / w).floor();
        let row = (f32::from(p.y) / self.line_height()).floor() * columns as f32 + column;
        (column >= 0. && column < columns as f32 && row >= 0. && row < self.tab().rows.shown.len() as f32).then_some(row as usize)
    }

    pub fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.hold.is_none() {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        let at = self.within(e.position);
        let (grid, columns, cell, line, text) = (self.grid(), self.columns, self.cell_width, self.line_height(), self.store.text as f32 / 100.);
        let base = self.base();
        match &mut self.hold {
            Some(Hold::Band { from, to, before }) => {
                *to = at;
                let t = &mut self.tabs[self.now];
                let n = t.rows.shown.len();
                let span = |a: Pixels, b: Pixels, each: f32, most: usize| {
                    let (a, b) = (f32::from(a.min(b)).max(0.), f32::from(a.max(b)).max(0.));
                    (a / each) as usize..(((b / each) as usize) + 1).min(most)
                };
                // A mere click is no frame yet.
                if (from.x - to.x).abs() + (from.y - to.y).abs() < px(5.) {
                    return;
                }
                self.off = None;
                t.chosen();
                let lines = span(from.y, to.y, line, n.div_ceil(if grid { columns } else { 1 }));
                let across = if grid { span(from.x - px(EDGE), to.x - px(EDGE), cell, columns) } else { 0..1 };
                t.picked = before.clone();
                for l in lines {
                    for r in across.clone().map(|c| if grid { l * columns + c } else { l }).filter(|r| *r < n) {
                        t.picked.set(&t.folder, t.rows.shown[r], true);
                        t.cursor = Some(t.rows.shown[r]);
                    }
                }
                // Near the edge the list comes along.
                let (b, y) = (base.bounds(), e.position.y);
                let by = if y < b.top() + px(16.) { px(24.) } else if y > b.bottom() - px(16.) { px(-24.) } else { px(0.) };
                if by != px(0.) {
                    let most = base.max_offset().y.abs();
                    base.set_offset(point(px(0.), (base.offset().y + by).clamp(-most, px(0.))));
                }
            }
            Some(Hold::Bar(grip)) => {
                let (b, most) = (base.bounds(), base.max_offset().y.abs());
                let (_, thumb) = grips(b.size.height, most, px(0.));
                let way = (b.size.height - thumb).max(px(1.));
                let part = ((e.position.y - b.top() - *grip) / way).clamp(0., 1.);
                base.set_offset(point(px(0.), -most * part));
            }
            Some(Hold::Edge(3, from, was)) => self.store.side = (*was + f32::from(e.position.x - *from)).clamp(140., 400.),
            Some(Hold::Edge(i, from, was)) => self.store.columns[*i] = (*was - f32::from(e.position.x - *from) / text).clamp(60., 400.),
            None => {}
        }
        cx.notify();
    }

    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        self.on_name = false;
        match self.hold.take() {
            Some(Hold::Edge(..)) => self.keep(cx),
            Some(_) => {}
            None => return,
        }
        cx.notify();
    }

    fn band(&self) -> Option<Div> {
        let Some(Hold::Band { from, to, .. }) = &self.hold else { return None };
        let by = self.base().offset();
        let (a, b) = (point(from.x.min(to.x), from.y.min(to.y)) + by, point(from.x.max(to.x), from.y.max(to.y)) + by);
        (b.x - a.x + b.y - a.y > px(5.)).then(|| div().absolute().left(a.x).top(a.y).w(b.x - a.x).h(b.y - a.y).rounded(px(5.)).bg(blue().opacity(0.14)).border_1().border_color(blue().opacity(0.55)))
    }

    /// The scroll bar, when there is more than fits.
    fn bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let base = self.base();
        // The list may be shown for the first time, so this counts by itself.
        let most = px(self.lines() as f32 * self.line_height()) - base.bounds().size.height;
        if most <= px(0.) || base.bounds().size.height <= px(0.) {
            return None;
        }
        let held = matches!(self.hold, Some(Hold::Bar(_)));
        let (top, long) = grips(base.bounds().size.height, most, base.offset().y);
        Some(
            div()
                .id("bar")
                .group("bar")
                .absolute()
                .right_0()
                .top_0()
                .h_full()
                .w(px(BAR))
                .child(div().absolute().right(px(4.)).top(top).h(long).w(px(6.)).rounded_full().bg(if held { ink(0.45) } else { ink(0.16) }).group_hover("bar", |s| s.bg(ink(0.36))))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let y = e.position.y - this.base().bounds().top();
                    // Beside the thumb, it comes to the pointer.
                    this.hold = Some(Hold::Bar(if y >= top && y <= top + long { y - top } else { long / 2. }));
                    cx.stop_propagation();
                    cx.notify();
                })),
        )
    }

    fn is_cut(&self, f: &Folder, i: usize, number: u32) -> bool {
        self.cut.as_ref().is_some_and(|(all, n)| *n == number && all.contains(&f.path(i)))
    }

    fn rows(&mut self, rows: Range<usize>, wide: f32, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let w = self.widths(wide);
        let high = self.row_height();
        let number = if self.cut.is_some() { paste::number() } else { 0 };
        let (deep, f, shown) = (self.tab().deep(), self.tab().folder.clone(), self.tab().rows.shown.clone());
        let needle = self.tab().find.as_ref().and_then(|f| f.needle.clone());
        let out = rows
            .filter_map(|row| Some((row, *shown.get(row)?)))
            .map(|(row, i)| {
                if let Some(line) = f.lines.get(i as usize) {
                    let el = self.line(&f, i, row, wide, high, needle.as_deref(), line, cx);
                    return div().pl(px(EDGE)).child(self.item(el, i, row, cx)).into_any_element();
                }
                let (at, it) = (i as usize, f.items[i as usize]);
                let dir = it.is(DIR);
                let dim = it.is(HIDDEN) || self.is_cut(&f, at, number);
                let path = dir.then(|| f.path(at));
                let picture = match &path {
                    Some(p) => self.gallery.glyph(For::Folder(self.sign(p)), ICONS.0),
                    None => self.gallery.icon(&f, at, false),
                };
                let picture = div().size(px(ICONS.0)).flex_none().children(picture.map(|p| crate::ui::picture(p, 0.).size_full()));
                let weight = path.as_ref().filter(|_| self.store.sizes && w[2] > 0.).and_then(|p| weigh::known(p));
                let naming = self.naming(i);
                let name = match naming {
                    Some(field) => div().flex_1().min_w_0().child(field).into_any_element(),
                    None => div().min_w_0().truncate().child(f.name(at).to_string()).into_any_element(),
                };
                let fact = |i: usize, text: String| div().flex_none().w(px(w[i])).pl(px(4.)).truncate().text_size(pt(12.)).text_color(ink(SOFT)).child(text);
                let title = div().id(("name", row)).min_w_0().h_full().flex().items_center().gap(px(10.)).pr(px(10.)).when(dim, |d| d.opacity(0.5)).child(picture).child(name);
                let title = if self.naming(i).is_some() { title.flex_1() } else { self.handle(title, cx) };
                let el = div()
                    .id(("row", row))
                    .h(px(high))
                    .w(px(wide))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().h_full().flex().child(title))
                    .when(w[0] > 0., |d| d.child(fact(0, kinds::when(it.time))))
                    .when(w[1] > 0., |d| d.child(fact(1, if deep { f.below(at).to_string() } else if dir { "Folder".into() } else { kinds::name(f.ext(at)).into() })))
                    .when(w[2] > 0., |d| d.child(match weight {
                        // Still growing.
                        Some(w) if !w.sure => fact(2, kinds::size(w.size)).text_color(blue().opacity(0.75)),
                        Some(w) => fact(2, format!("{}{}", kinds::size(w.size), if w.part { "+" } else { "" })),
                        None => fact(2, if dir { String::new() } else { kinds::size(it.size) }),
                    }.text_right()));
                div().pl(px(EDGE)).child(self.item(el, i, row, cx)).into_any_element()
            })
            .collect();
        self.gallery.end();
        out
    }

    /// A line of a file with the word in it marked.
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, f: &Folder, i: u32, row: usize, wide: f32, high: f32, needle: Option<&Needle>, line: &Line, cx: &mut Context<Self>) -> Stateful<Div> {
        let at = i as usize;
        let [name, middle, folder] = Self::shares(wide);
        let picture = div().size(px(ICONS.0)).flex_none().children(self.gallery.icon(f, at, false).map(|p| crate::ui::picture(p, 0.).size_full()));
        let label = match self.naming(i) {
            Some(field) => div().flex_1().min_w_0().child(field).into_any_element(),
            None => div().min_w_0().truncate().child(f.name(at).to_string()).into_any_element(),
        };
        let title = div().id(("name", row)).min_w_0().max_w_full().h_full().flex().items_center().gap(px(10.)).pr(px(12.)).child(picture).child(label);
        let title = if self.naming(i).is_some() { title.flex_1() } else { self.handle(title, cx) };
        let marks = needle.map(|n| n.all(&line.text)).unwrap_or_default().into_iter().map(|r| (r, HighlightStyle { color: Some(rgb(0xCFE2FF).into()), background_color: Some(blue().opacity(0.30)), ..Default::default() }));
        let text = StyledText::new(SharedString::from(line.text.clone())).with_highlights(marks);
        div()
            .id(("row", row))
            .h(px(high))
            .w(px(wide))
            .px(px(8.))
            .flex()
            .items_center()
            .child(div().w(px(name)).flex_none().h_full().flex().child(title))
            .child(
                div()
                    .w(px(middle))
                    .flex_none()
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .font_family("Consolas")
                    .text_size(pt(12.))
                    .child(div().flex_none().min_w(px(38.)).text_right().text_color(ink(FAINT)).child(kinds::count(line.number as usize)))
                    .child(div().min_w_0().flex_1().truncate().text_color(ink(0.84)).child(text)),
            )
            .when(folder > 0., |d| d.child(div().w(px(folder)).flex_none().truncate().text_size(pt(12.)).text_color(ink(SOFT)).child(f.below(at).to_string())))
    }

    fn cells(&mut self, lines: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (w, h, side, columns) = (self.cell_width, self.cell().1, self.store.picture, self.columns);
        let scale = window.scale_factor();
        let number = if self.cut.is_some() { paste::number() } else { 0 };
        let (f, shown) = (self.tab().folder.clone(), self.tab().rows.shown.clone());
        let out = lines
            .map(|line| {
                let cells: Vec<_> = (line * columns..((line + 1) * columns).min(shown.len()))
                    .map(|row| {
                        let i = shown[row];
                        let at = i as usize;
                        let it = f.items[at];
                        let dir = it.is(DIR);
                        let dim = it.is(HIDDEN) || self.is_cut(&f, at, number);
                        let icon = (side * 0.55).min(ICONS.1);
                        let picture = match if dir { None } else { self.gallery.inside(&f, at, side) } {
                            Some((p, size)) => fitted(p, size, (side, side * 0.8), scale, 6.).into_any_element(),
                            None => {
                                let (picture, icon) = if dir { (self.gallery.glyph(For::Folder(self.sign(&f.path(at))), (side * 0.72).round()), (side * 0.72).round()) } else { (self.gallery.icon(&f, at, true), icon) };
                                div().size(px(icon)).flex_none().children(picture.map(|p| crate::ui::picture(p, 0.).size_full())).into_any_element()
                            }
                        };
                        let name = match self.naming(i) {
                            Some(field) => div().w_full().child(field).into_any_element(),
                            None => div().max_w_full().text_center().line_clamp(2).text_size(pt(12.)).line_height(relative(1.25)).child(f.name(at).to_string()).into_any_element(),
                        };
                        let inner = div().id(("cell-name", row)).w_full().flex().flex_col().items_center().gap(px(6.)).when(dim, |d| d.opacity(0.5));
                        let inner = inner.child(div().h(px((side * 0.8).round())).w_full().flex().items_center().justify_center().child(picture)).child(name);
                        let inner = if self.naming(i).is_some() { inner } else { self.handle(inner, cx) };
                        let el = div().id(("cell", row)).w(px(w - 6.)).h(px(h - 6.)).p(px(6.)).overflow_hidden().child(inner);
                        self.item(el, i, row, cx).m(px(3.))
                    })
                    .collect();
                div().h(px(h)).pl(px(EDGE)).flex().children(cells).into_any_element()
            })
            .collect();
        self.gallery.end();
        out
    }

    /// The field for a new name, on the item that gets one.
    fn naming(&self, i: u32) -> Option<impl IntoElement + use<>> {
        let r = self.rename.as_ref().filter(|r| r.item == i && r.tab == self.tab().id)?;
        Some(div().w_full().px(px(5.)).rounded(px(5.)).bg(rgb(0x05070A)).border_1().border_color(if r.trouble.is_some() { rgb(0xE5604D).into() } else { blue() }).child(r.input.clone()).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
    }

    /// Instead of a list: why there is none.
    fn nothing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.tab();
        let (everywhere, missing) = t.find.as_ref().map_or((false, false), |f| (f.everywhere, !f.missing.is_empty()));
        let find = t.find.as_ref().filter(|_| t.deep());
        let (inside, seen) = (t.inside(), find.map(|f| f.seen.left_out()).unwrap_or_default());
        let wanted = find.map(|f| folder::Wanted::new(&f.typed)).filter(|_| !inside);
        // Nobody keeps the sizes and dates of all files on all drives.
        let nameless = everywhere && wanted.as_ref().is_some_and(|w| w.text.is_empty() && w.filter.exts.is_empty() && w.filter.facts());
        let filtered = wanted.is_some_and(|w| !w.filter.none());
        let (symbol, head, more): (&str, String, String) = match &t.state {
            State::Reading => ("folder", "Reading…".into(), String::new()),
            _ if everywhere && missing && !matches!(t.state, State::Trouble(_)) => ("search", "Getting to know your files".into(), "The names on your drives are collected once. That takes a minute or two, and from then on every search is done at once.".into()),
            State::Part | State::Ready if nameless => ("search", "Add a part of the name".into(), "Everywhere, sizes and dates are looked up for the names that fit: “report size:>10mb” or “ext:pdf date:week”. In this folder and below they work alone, too.".into()),
            State::Part if inside => ("search", "Reading the files below…".into(), String::new()),
            State::Ready if inside => ("search", "Nothing found".into(), if seen.is_empty() { "No file in here or in the folders below has this in it.".into() } else { format!("No file in here or in the folders below has this in it. Left out: {seen}.") }),
            State::Part if everywhere => ("search", String::new(), String::new()),
            State::Part if t.deep() => ("search", "Looking through the folders below…".into(), String::new()),
            State::Part => ("folder", "Reading…".into(), String::new()),
            State::Trouble(Trouble::Missing) => ("folder", "This folder does not exist".into(), "It may have been moved, renamed or deleted.".into()),
            State::Trouble(Trouble::Denied) => ("lock", "You may not look in here".into(), "Windows keeps this folder closed for your account.".into()),
            State::Trouble(Trouble::Away) => ("disk", "This drive is not there".into(), "It opens by itself as soon as it is connected.".into()),
            State::Trouble(Trouble::File) => ("file", "This is a file, not a folder".into(), String::new()),
            State::Trouble(Trouble::Other(why)) => ("info", "This folder cannot be read".into(), why.clone()),
            State::Ready if t.deep() && filtered => ("search", "Nothing found".into(), "Nothing with this name fits the filter, too.".into()),
            State::Ready if t.deep() && everywhere => ("search", "Nothing found".into(), "No file or folder on your drives has a name like this.".into()),
            State::Ready if t.deep() => ("search", "Nothing found".into(), "No name in here or in the folders below contains this.".into()),
            State::Ready if t.find.as_ref().is_some_and(|f| f.inside) && t.folder.items.is_empty() => ("search", "Nothing to read in here".into(), "Type at least two letters to look into the files below.".into()),
            State::Ready if !t.typed.is_empty() => ("search", "Nothing with this name in here".into(), "Press Enter to look through the folders below, too.".into()),
            State::Ready if !t.folder.items.is_empty() => ("eye", "Everything in here is hidden".into(), "Press Ctrl+H to see it.".into()),
            State::Ready => ("folder", "This folder is empty".into(), "Drop files here, or press Ctrl+Shift+N for a new folder.".into()),
        };
        let gone = matches!(t.state, State::Trouble(Trouble::Missing | Trouble::Denied | Trouble::Away));
        let up = t.path.parent().is_some() && gone;
        div()
            .size_full()
            .pb(px(40.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(icon(symbol, 40., ink(0.22)))
            .child(div().pt(px(6.)).text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).text_color(ink(0.8)).child(head))
            .when(!more.is_empty(), |d| d.child(note(more).max_w(px(420.)).text_center()))
            .when(up, |d| d.child(div().pt(px(10.)).child(chip("up-there", "Go to the folder above", false).on_click(cx.listener(|this, _, window, cx| this.act(Act::Up, window, cx))))))
    }
}

/// Where the thumb of the scroll bar begins, and how long it is.
fn grips(high: Pixels, most: Pixels, offset: Pixels) -> (Pixels, Pixels) {
    let long = (high * (high / (high + most))).max(px(36.)).min(high);
    ((high - long) * (-offset / most.max(px(1.))).clamp(0., 1.), long)
}
