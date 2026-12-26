//! The second page: folders by size, level by level, and the largest files.

use super::*;
use crate::sys::space::{self, Stop, Tree, Way};
use crate::sys::{bin, procs, safe};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Mutex;

const ROW: f32 = 38.0;
const VIEWS: [(&str, &str); 2] = [("folder", "Folders"), ("file", "Largest files")];

/// Something in the list.
#[derive(Clone, PartialEq)]
enum Item {
    Folder(u32),
    /// Its folder, name and size.
    File(u32, String, u64),
}

/// What is about to go to the bin.
#[derive(Clone)]
pub struct Target {
    item: (u32, Option<String>),
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub files: u32,
}

#[derive(Default)]
pub struct Space {
    pub root: Option<PathBuf>,
    pub tree: Option<Tree>,
    way: Way,
    scanning: Option<Stop>,
    /// Which scan this is. Answers to an older one are not wanted.
    turn: u64,
    /// The folder that is shown.
    at: u32,
    /// The largest files instead.
    view: usize,
    items: Vec<Item>,
    picked: Option<usize>,
    /// Folders that went to the bin since the scan.
    gone: HashSet<u32>,
    moving: bool,
    said: Option<(String, bool)>,
    scroll: UniformListScrollHandle,
}

impl Space {
    pub fn stop(&self) {
        self.scanning.iter().for_each(|s| s.store(true, Relaxed));
    }

    fn size(&self, i: &Item) -> u64 {
        match i {
            Item::Folder(f) => self.tree.as_ref().map_or(0, |t| t.size(*f)),
            Item::File(_, _, size) => *size,
        }
    }

    fn path(&self, i: &Item) -> Option<PathBuf> {
        let t = self.tree.as_ref()?;
        Some(match i {
            Item::Folder(f) => t.path(*f),
            Item::File(f, name, _) => t.path(*f).join(name),
        })
    }
}

impl Clean {
    pub fn scan(&mut self, root: PathBuf, cx: &mut Cx) {
        if self.demo {
            return cx.notify();
        }
        self.space.stop();
        // The old one goes first, so that there are never two in memory.
        let turn = self.space.turn + 1;
        let stop: Stop = Arc::default();
        self.space = Space { root: Some(root.clone()), scanning: Some(stop.clone()), turn, view: self.space.view, ..Default::default() };
        cx.notify();
        let way = Arc::new(Mutex::new(Way::default()));
        let tell = way.clone();
        let done = work("space", move || {
            space::scan(&root, &stop, |w| {
                if let Ok(mut t) = tell.lock() {
                    *t = w;
                }
            })
        });
        cx.spawn(async move |this, cx| {
            let tree = loop {
                match done.try_recv() {
                    Ok(tree) => break tree,
                    Err(e) if !e.is_empty() => return,
                    _ => {}
                }
                cx.background_executor().timer(BEAT).await;
                let on = this.update(cx, |this, cx| {
                    if this.space.turn == turn {
                        this.space.way = way.lock().map(|w| w.clone()).unwrap_or_default();
                        cx.notify();
                    }
                    this.space.turn == turn
                });
                if !on.unwrap_or(false) {
                    return;
                }
            };
            _ = this.update(cx, |this, cx| {
                if this.space.turn == turn {
                    (this.space.tree, this.space.scanning) = (Some(tree), None);
                    this.space.way = Way::default();
                    this.enter(0, cx);
                }
            });
        })
        .detach();
    }

    fn choose_folder(&mut self, cx: &mut Cx) {
        if self.demo {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(p) = paths.into_iter().next()
            {
                _ = this.update(cx, |this, cx| this.scan(p, cx));
            }
        })
        .detach();
    }

    /// Shows a folder of the tree. Its own files are read now, because nobody kept them.
    pub fn enter(&mut self, folder: u32, cx: &mut Cx) {
        self.space.at = folder;
        self.space.picked = None;
        self.space.said = None;
        self.list_items(vec![]);
        self.space.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
        let Some(path) = self.space.tree.as_ref().map(|t| t.path(folder)).filter(|_| !self.demo) else { return };
        let (turn, read) = (self.space.turn, work("files", move || space::files(&path)));
        cx.spawn(async move |this, cx| {
            let Ok(files) = read.recv().await else { return };
            _ = this.update(cx, |this, cx| {
                if (this.space.turn, this.space.at) == (turn, folder) {
                    this.list_items(files);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn list_items(&mut self, files: Vec<(String, u64)>) {
        let s = &mut self.space;
        let Some(t) = &s.tree else { return };
        let mut items: Vec<Item> = t.folders(s.at).filter(|f| !s.gone.contains(f)).map(Item::Folder).collect();
        items.extend(files.into_iter().map(|(n, size)| Item::File(s.at, n, size)));
        items.sort_by_cached_key(|i| std::cmp::Reverse(s.size(i)));
        s.items = items;
    }

    fn shown(&self) -> usize {
        if self.space.view == 1 { self.space.tree.as_ref().map_or(0, |t| t.big.len()) } else { self.space.items.len() }
    }

    fn item(&self, i: usize) -> Option<Item> {
        if self.space.view == 1 {
            return self.space.tree.as_ref()?.big.get(i).map(|b| Item::File(b.folder, b.name.clone(), b.size));
        }
        self.space.items.get(i).cloned()
    }

    /// Whether the key meant something here.
    pub fn browse(&mut self, key: &str, cx: &mut Cx) -> bool {
        let n = self.shown();
        let now = self.space.picked;
        match key {
            "up" | "down" if n > 0 => {
                let next = now.map_or(0, |p| if key == "up" { p.saturating_sub(1) } else { (p + 1).min(n - 1) });
                self.space.picked = Some(next);
                self.space.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            }
            "enter" | "right" => match now.and_then(|p| self.item(p)) {
                Some(Item::Folder(f)) => self.enter(f, cx),
                Some(_) | None => return false,
            },
            "backspace" | "left" if self.space.view == 0 => {
                let up = self.space.tree.as_ref().and_then(|t| t.trail(self.space.at).iter().rev().nth(1).copied());
                match up {
                    Some(up) => self.enter(up, cx),
                    None => return false,
                }
            }
            "delete" => match now.and_then(|p| self.item(p)) {
                Some(i) => self.ask_for(i, cx),
                None => return false,
            },
            _ => return false,
        }
        cx.notify();
        true
    }

    fn ask_for(&mut self, item: Item, cx: &mut Cx) {
        let (Some(path), Some(t)) = (self.space.path(&item), &self.space.tree) else { return };
        let size = self.space.size(&item);
        if let Item::Folder(f) = &item
            && !t.is_whole(*f)
        {
            // Nobody knows how much it holds, and so nobody knows whether the bin has room.
            self.space.said = Some((format!("“{}” stays. Not everything in it could be read, so its size is not known.", t.name(*f)), true));
            return cx.notify();
        }
        let target = match item {
            Item::Folder(f) => Target { item: (f, None), name: t.name(f), path, size, files: t.files(f) },
            Item::File(f, name, _) => Target { item: (f, Some(name.clone())), name, path, size, files: 1 },
        };
        self.space.said = None;
        self.ask = Some(Ask::One(target));
        cx.notify();
    }

    pub fn recycle(&mut self, cx: &mut Cx) {
        let Some(Ask::One(t)) = self.ask.take() else { return };
        cx.notify();
        if self.demo || self.space.moving {
            return;
        }
        self.space.moving = true;
        let (turn, path, owner) = (self.space.turn, t.path.clone(), if super::super::away() { 0 } else { self.owner });
        let done = work("recycle", move || {
            let _held = crate::sys::sweep::at_work();
            bin::put(&path, t.size, owner)
        });
        cx.spawn(async move |this, cx| {
            let Ok(done) = done.recv().await else { return };
            _ = this.update(cx, |this, cx| {
                this.space.moving = false;
                if this.space.turn != turn {
                    return;
                }
                match done {
                    Ok(()) => {
                        let (folder, name) = &t.item;
                        if let Some(tree) = &mut this.space.tree {
                            tree.forget(*folder, name.as_deref(), t.size, t.files);
                        }
                        if name.is_none() {
                            this.space.gone.insert(*folder);
                        }
                        let gone = |i: &Item| match (i, name) {
                            (Item::Folder(f), None) => f == folder,
                            (Item::File(f, n, _), Some(name)) => f == folder && n == name,
                            _ => false,
                        };
                        this.space.items.retain(|i| !gone(i));
                        this.space.picked = None;
                        this.space.said = Some((format!("“{}” is in the Recycle Bin.", t.name), false));
                    }
                    Err(why) => this.space.said = Some((format!("“{}” stays. {why}", t.name), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn browsing(&mut self, cx: &mut Cx) -> AnyElement {
        let base = div().flex_1().min_h_0().flex().flex_col().gap(px(12.));
        let s = &self.space;
        let folder = chip("folder", "Choose a folder", s.root.is_none()).on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)));
        if s.root.is_none() {
            return base.child(self.drive_cards(cx)).child(Self::hello("drive", "Where did the space go?", "Choose a drive above, or a folder. Its folders are then listed by size, and you can open them level by level.", folder.into_any_element())).into_any_element();
        }
        let drives = self.drives.iter().enumerate().map(|(i, d)| {
            let root = d.root.clone();
            let on = s.root.as_deref() == Some(std::path::Path::new(&d.root));
            chip(("drive", i), d.root.trim_end_matches('\\').to_string(), false).when(on, |c| c.text_color(blue())).on_click(cx.listener(move |this, _, _, cx| this.scan(root.clone().into(), cx)))
        });
        let drives = drives.collect::<Vec<_>>();
        let bar = div().flex_none().px(px(PAD)).flex().items_center().gap(px(7.)).children(drives).child(folder).child(div().flex_1()).when(s.tree.is_some(), |d| {
            d.child(tabs("view", &VIEWS, s.view, cx, |this, i, _, cx| {
                this.space.view = i;
                this.space.picked = None;
                this.space.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }))
        });
        if s.tree.is_none() {
            return base.child(bar).child(self.scanning(cx)).into_any_element();
        }
        let n = self.shown();
        let handle = s.scroll.0.borrow().base_handle.clone();
        let list = if n == 0 {
            div().flex_1().flex().items_center().justify_center().child(note(if s.view == 1 { "No file here is larger than a megabyte" } else { "Nothing is in here" })).into_any_element()
        } else {
            let list = uniform_list("space", n, cx.processor(|this: &mut Self, r: Range<usize>, _, cx| r.map(|i| this.space_row(i, cx)).collect::<Vec<_>>())).track_scroll(&s.scroll).size_full().pr(px(10.));
            div().relative().flex_1().min_h_0().mx(px(PAD)).child(list).child(scroller(&handle, &self.held)).into_any_element()
        };
        base.child(bar).when(s.view == 0, |d| d.child(self.trail(cx))).child(list).child(self.space_foot(cx)).into_any_element()
    }

    /// The numbers while the disk is read.
    fn scanning(&self, cx: &mut Cx) -> Div {
        let w = &self.space.way;
        let mut top = w.top.clone();
        top.sort_by_key(|t| std::cmp::Reverse(t.1));
        let most = top.first().map_or(1, |t| t.1.max(1));
        let rows = top.into_iter().take(12).map(|(name, size)| {
            div().h(px(34.)).flex_none().flex().items_center().gap(px(12.)).child(icon("folder", 16., ink(SOFT))).child(div().w(px(230.)).flex_none().truncate().child(name)).child(div().flex_1().child(meter(size as f32 / most as f32, blue().opacity(0.75), 6.))).child(div().w(px(80.)).flex_none().text_right().text_color(ink(SOFT)).child(bytes(size)))
        });
        let rows = rows.collect::<Vec<_>>();
        let root = self.space.root.as_ref().map(|r| r.to_string_lossy().to_string()).unwrap_or_default();
        let stop = chip("stop", "Stop", false).on_click(cx.listener(|this, _, _, _| this.space.stop()));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().overflow_hidden().px(px(PAD + 12.)).flex().flex_col().children(rows))
            .child(Self::foot().child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(format!("{} in {}", bytes(w.size), files(w.files)))).child(note(format!("Reading {root}. Nothing is changed.")).truncate())).child(stop))
    }

    /// Where the list is, and the way back.
    fn trail(&self, cx: &mut Cx) -> Div {
        let Some(t) = &self.space.tree else { return div() };
        let mut trail = t.trail(self.space.at);
        // Long ways lose their middle.
        let cut = trail.len() > 5;
        if cut {
            trail.drain(1..trail.len() - 3);
        }
        let last = trail.len() - 1;
        let mut out: Vec<AnyElement> = vec![];
        for (n, i) in trail.into_iter().enumerate() {
            if n > 0 {
                out.push(icon("right", 12., ink(FAINT)).into_any_element());
            }
            if n == 1 && cut {
                out.push(note("…").into_any_element());
                out.push(icon("right", 12., ink(FAINT)).into_any_element());
            }
            let step = div().id(("step", i as usize)).h(px(28.)).px(px(7.)).flex().items_center().max_w(px(if n == 0 { 420. } else { 220. })).rounded(px(8.)).child(div().truncate().child(t.name(i)));
            out.push(if n == last { step.font_weight(FontWeight::SEMIBOLD).into_any_element() } else { step.text_color(ink(SOFT)).cursor_pointer().hover(|s| s.bg(ink(0.07))).on_click(cx.listener(move |this, _, _, cx| this.enter(i, cx))).into_any_element() });
        }
        let at = self.space.at;
        div().flex_none().px(px(PAD + 5.)).flex().items_center().gap(px(2.)).children(out).child(div().flex_1()).child(note(format!("{} in {}", bytes(t.size(at)), files(t.files(at) as u64))).flex_none())
    }

    fn space_row(&self, i: usize, cx: &mut Cx) -> AnyElement {
        let (s, Some(t), Some(item)) = (&self.space, &self.space.tree, self.item(i)) else { return div().h(px(ROW)).into_any_element() };
        let size = s.size(&item);
        let most = self.item(0).map_or(1, |f| s.size(&f).max(1));
        let (symbol, name, folder) = match &item {
            Item::Folder(f) => ("folder", t.name(*f), Some(*f)),
            Item::File(_, n, _) => ("file", n.clone(), None),
        };
        let about = match &item {
            Item::Folder(f) if t.is_closed(*f) => "Closed to you".into(),
            Item::Folder(f) => files(t.files(*f) as u64) + if t.is_whole(*f) { "" } else { " or more" },
            Item::File(f, ..) if s.view == 1 => t.trail(*f).iter().skip(1).map(|i| t.name(*i)).collect::<Vec<_>>().join("\\"),
            _ => String::new(),
        };
        let on = s.picked == Some(i);
        let (show, bin) = (item.clone(), item);
        let wide = s.view == 1;
        let actions = div()
            .w(px(66.))
            .flex_none()
            .flex()
            .gap(px(2.))
            .when(!on, |d| d.opacity(0.).group_hover("space", |s| s.opacity(1.)))
            .child(button(("show", i), "outside", 30.).tooltip(|_, cx| tip("Show in its folder", cx)).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = this.space.path(&show).filter(|_| !this.demo) {
                    procs::reveal(&p.to_string_lossy());
                }
            })))
            .child(button(("bin", i), "trash", 30.).tooltip(|_, cx| tip("Move to the Recycle Bin", cx)).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.ask_for(bin.clone(), cx);
            })));
        div()
            .id(("space", i))
            .group("space")
            .h(px(ROW))
            .w_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(9.))
            .when(on, |d| d.bg(ink(0.09)))
            .when(!on, |d| d.hover(|s| s.bg(ink(0.045))))
            .when(folder.is_some(), |d| d.cursor_pointer())
            .child(icon(symbol, 17., if folder.is_some() { blue() } else { ink(SOFT) }))
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(10.)).child(div().truncate().when(wide, |d| d.flex_none().max_w(relative(0.5))).child(name)).child(note(about).min_w_0().truncate().when(!wide, |d| d.flex_none()).text_color(ink(FAINT))))
            .child(actions)
            .child(div().w(px(150.)).flex_none().child(meter(size as f32 / most as f32, blue().opacity(0.75), 6.)))
            .child(div().w(px(76.)).flex_none().text_right().whitespace_nowrap().child(bytes(size)))
            .on_click(cx.listener(move |this, _, _, cx| match folder {
                Some(f) => this.enter(f, cx),
                None => {
                    this.space.picked = Some(i);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn space_foot(&self, cx: &mut Cx) -> Div {
        let s = &self.space;
        let Some(t) = &s.tree else { return Self::foot() };
        let root = t.root.clone();
        let again = chip("again", "Read again", false).on_click(cx.listener(move |this, _, _, cx| this.scan(root.clone(), cx)));
        let text = match &s.said {
            _ if s.moving => note("Moving to the Recycle Bin").into_any_element(),
            Some((text, bad)) => note(text.clone()).text_color(if *bad { ember() } else { blue() }).into_any_element(),
            None => {
                let time = t.time.as_secs_f32();
                let mut says = format!("{}, read in {}", files(t.files(0) as u64), if time < 1. { "under a second".into() } else { format!("{time:.1} s") });
                // On a whole drive it is known how much there should be.
                let used = self.drives.iter().find(|d| std::path::Path::new(&d.root) == t.root).map(|d| d.total - d.free);
                let unseen = used.unwrap_or(0).saturating_sub(t.size(0));
                if t.cut {
                    says = format!("Stopped early. {} seen so far, and there is more", files(t.files(0) as u64));
                } else if unseen > 1 << 30 {
                    says += &format!("  ·  {} more is not shown to you", bytes(unseen));
                } else if t.closed > 0 {
                    says += &format!("  ·  {} folders are closed to you", count(t.closed as u64));
                }
                note(says).into_any_element()
            }
        };
        let test = safe::only().is_some().then(|| note("Test folder").text_color(ink(FAINT)));
        Self::foot().child(div().flex_1().min_w_0().child(text)).children(test).child(again)
    }
}
