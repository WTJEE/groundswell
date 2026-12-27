//! What is known about files and folders, and what can be set: our own page of properties.

use crate::app::glyph::For;
use super::menu::panel;
use super::*;
use crate::app::parts::switch;
use crate::sys::{ask, disk, weigh};
use std::os::windows::fs::MetadataExt;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_FLAGS_AND_ATTRIBUTES, GetCompressedFileSizeW, GetFileAttributesW, SetFileAttributesW};
use windows::core::PCWSTR;

/// What a thread found out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    made: u64,
    changed: u64,
    opened: u64,
    flags: u32,
    /// All files that were asked about, without what is in folders.
    size: u64,
    disk: u64,
    files: u32,
    /// The folders right in the one that was asked about.
    below: Vec<PathBuf>,
}

pub struct About {
    paths: Vec<PathBuf>,
    /// Which of them are folders.
    folders: Vec<PathBuf>,
    /// It is one, and a folder.
    dir: bool,
    /// Nobody counts what is so far away.
    far: bool,
    /// Where it is in the list.
    item: Option<(Arc<Folder>, usize)>,
    turn: u64,
    facts: Option<Facts>,
}

/// What the file takes on the disk.
fn on_disk(path: &Path, size: u64) -> u64 {
    let mut high = 0;
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(disk::verbatim(path).as_ptr()), Some(&mut high)) };
    if low == u32::MAX { size } else { (high as u64) << 32 | low as u64 }
}

fn facts(paths: &[PathBuf]) -> Facts {
    let mut f = Facts::default();
    for p in paths {
        let Ok(m) = std::fs::symlink_metadata(folder::real(p)) else { continue };
        if !m.is_dir() {
            f.files += 1;
            f.size += m.len();
            f.disk += on_disk(p, m.len());
        }
        if let [_] = paths {
            (f.made, f.changed, f.opened, f.flags) = (m.creation_time(), m.last_write_time(), m.last_access_time(), m.file_attributes());
            if m.is_dir() {
                _ = disk::list(&disk::verbatim(p), &mut disk::room(), |e| {
                    if e.folder && !e.link {
                        f.below.push(p.join(String::from_utf16_lossy(e.name)));
                    }
                });
            }
        }
    }
    f
}

/// Sets or takes one mark of a file and leaves all others.
fn mark(path: &Path, flag: FILE_FLAGS_AND_ATTRIBUTES, on: bool) -> windows::core::Result<()> {
    let path = disk::verbatim(path);
    unsafe {
        let now = GetFileAttributesW(PCWSTR(path.as_ptr()));
        if now == u32::MAX {
            return Err(windows::core::Error::from_thread());
        }
        let new = if on { now | flag.0 } else { now & !flag.0 };
        SetFileAttributesW(PCWSTR(path.as_ptr()), if new == 0 { FILE_ATTRIBUTE_NORMAL } else { FILE_FLAGS_AND_ATTRIBUTES(new) })
    }
}

/// 12345678 as "12 345 678".
fn long(n: u64) -> String {
    kinds::count(n as usize)
}

fn many(n: u32, one: &str) -> String {
    format!("{} {one}{}", kinds::count(n as usize), if n == 1 { "" } else { "s" })
}

impl Files {
    /// Each path with whether it is a folder, and whether it only stands for another place.
    /// `item` is the first of them in the list.
    pub fn about(&mut self, all: Vec<(PathBuf, bool, bool)>, item: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_look(cx);
        self.undos += 1;
        let folders: Vec<PathBuf> = all.iter().filter(|p| p.1 && !p.2).map(|p| p.0.clone()).collect();
        let far = !super::super::demo() && folders.iter().any(|f| !weigh::near(f));
        let dir = all.len() == 1 && all[0].1;
        let item = item.filter(|_| all.len() == 1).map(|i| (self.tab().folder.clone(), i));
        self.about = Some(About { paths: all.into_iter().map(|p| p.0).collect(), folders: folders.clone(), dir, far, item, turn: self.undos, facts: None });
        window.focus(&self.focus, cx);
        self.ask_facts();
        if !super::super::demo() && !folders.is_empty() {
            self.weigher.want(folders, false);
        }
        cx.notify();
    }

    fn ask_facts(&self) {
        let Some(a) = &self.about else { return };
        let (paths, turn, tx) = (a.paths.clone(), a.turn, self.tx.clone());
        if super::super::demo() {
            let f = self.tab().folder.clone();
            let size = paths.iter().filter_map(|p| self.tab().at(p)).map(|i| f.items[i as usize]).filter(|i| !i.is(DIR)).map(|i| i.size).sum();
            let time = paths.first().and_then(|p| self.tab().at(p)).map_or(0, |i| f.items[i as usize].time);
            let below = demo::read(&paths[0]).map(|f| (0..f.items.len()).filter(|i| f.items[*i].is(DIR)).map(|i| f.path(i)).collect()).unwrap_or_default();
            _ = tx.try_send(Word::About(turn, Facts { made: time.saturating_sub(9 << 41), changed: time, opened: time, size, disk: size.div_ceil(4096) * 4096, files: (paths.len() - a.folders.len()) as u32, below, ..Default::default() }));
            return;
        }
        thread("facts", move || _ = tx.send_blocking(Word::About(turn, facts(&paths))));
    }

    pub fn about_facts(&mut self, turn: u64, facts: Facts) {
        if let Some(a) = self.about.as_mut().filter(|a| a.turn == turn) {
            a.facts = Some(facts);
        }
    }

    pub fn shut_about(&mut self, cx: &mut Context<Self>) {
        if self.about.take().is_some() {
            // The list goes on counting where it was.
            self.weigh(false);
        }
        cx.notify();
    }

    fn set_mark(&mut self, flag: FILE_FLAGS_AND_ATTRIBUTES, on: bool, cx: &mut Context<Self>) {
        let Some(a) = &self.about else { return };
        let [path] = &a.paths[..] else { return };
        if super::super::demo() {
            return self.say("It would be changed now".into(), false, cx);
        }
        let (path, turn, tx) = (path.clone(), a.turn, self.tx.clone());
        thread("mark", move || {
            if let Err(e) = mark(&path, flag, on) {
                _ = tx.send_blocking(Word::Trouble(e.message().trim().trim_end_matches('.').into()));
            }
            _ = tx.send_blocking(Word::About(turn, facts(&[path])));
        });
    }

    pub fn about_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.about.as_ref()?;
        let one = if let [one] = &a.paths[..] { Some(one.clone()) } else { None };
        let ext = one.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dir = a.dir;
        let f = a.facts.clone().unwrap_or_default();
        let ready = a.facts.is_some();
        // Files are known at once, and folders while they are counted.
        let mut sum = weigh::Weight { size: f.size, disk: f.disk, files: f.files, sure: ready, ..Default::default() };
        for w in a.folders.iter().map(|p| weigh::known(p).unwrap_or_default()) {
            sum += w;
            sum.sure &= w.sure;
        }
        if !dir {
            sum.folders += a.folders.len() as u32;
        }
        let mut big: Vec<(PathBuf, u64)> = f.below.iter().filter_map(|p| Some((p.clone(), weigh::known(p)?.size))).filter(|p| p.1 > 0).collect();
        big.sort_by_key(|b| std::cmp::Reverse(b.1));
        big.truncate(4);

        let name = one.as_ref().map_or_else(|| kinds::items(a.paths.len()), |p| plain(p));
        let kind: String = if dir { "Folder".into() } else if one.is_some() { kinds::name(&ext).into() } else { "Together".into() };
        let sign = one.as_ref().map_or("", |p| self.sign(p));
        let drive = one.as_ref().and_then(|p| self.drives.iter().find(|d| d.path == *p)).map(|d| d.loose);
        let what = match drive {
            Some(loose) => For::Drive(loose),
            None if dir || one.is_none() => For::Folder(sign),
            None => For::file(&ext),
        };
        let item = a.item.clone().filter(|_| !dir);
        let own = item.and_then(|(f, i)| self.gallery.icon(&f, i, true));
        let icon_large = own.or_else(|| self.gallery.glyph(what, 60.));
        let head = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .children(icon_large.map(|p| picture(p, 0.).size(px(60.)).flex_none()))
            .child(div().flex_1().min_w_0().child(div().line_clamp(2).text_size(pt(17.)).font_weight(FontWeight::BOLD).child(name)).child(note(kind).pt(px(2.)).text_size(pt(12.5))))
            .child(button("about-shut", "close", 30.).on_click(cx.listener(|this, _, _, cx| this.shut_about(cx))));

        let small = |t: String| note(t).text_size(pt(12.));
        let words = if sum.sure { format!("{} bytes, {} on the disk", long(sum.size), kinds::size(sum.disk)) } else if a.far { "Folders on other computers are not counted".into() } else { "Counting…".into() };
        let mut inside = vec![];
        if dir || one.is_none() {
            inside.push(many(sum.files, "file"));
            inside.push(many(sum.folders, "folder"));
        }
        if sum.part && sum.sure {
            inside.push("some are closed to you".into());
        }
        let weight = card()
            .px(px(16.))
            .py(px(13.))
            .flex()
            .flex_col()
            .child(div().text_size(pt(27.)).line_height(relative(1.25)).font_weight(FontWeight::BOLD).text_color(if sum.sure { ink(TEXT) } else { ink(0.62) }).child(if ready || sum.size > 0 { kinds::size(sum.size) } else { "…".into() }))
            .child(small(words))
            .when(!inside.is_empty(), |d| d.child(small(inside.join(", ")).pt(px(2.))))
            .children((!big.is_empty()).then(|| {
                let most = big[0].1.max(1) as f32;
                div().pt(px(12.)).flex().flex_col().gap(px(3.)).children(big.into_iter().enumerate().map(|(i, (path, size))| {
                    let label = plain(&path);
                    div()
                        .id(("big", i))
                        .relative()
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(0.05)))
                        .child(div().absolute().left_0().top_0().h_full().w(relative((size as f32 / most).max(0.02))).rounded(px(8.)).bg(blue().opacity(0.17)))
                        .child(div().relative().flex_1().min_w_0().truncate().text_size(pt(12.5)).child(label))
                        .child(div().relative().flex_none().text_size(pt(12.)).text_color(ink(SOFT)).child(kinds::size(size)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.shut_about(cx);
                            this.act(Act::Go(path.clone()), window, cx);
                        }))
                }).collect::<Vec<_>>())
            }));

        let line = |label: &'static str, value: String| div().min_h(px(26.)).flex().items_start().gap(px(12.)).text_size(pt(12.5)).child(div().w(px(82.)).flex_none().text_color(ink(FAINT)).child(label)).child(div().flex_1().min_w_0().child(value));
        let mut lines: Vec<AnyElement> = vec![];
        let place = a.paths[0].parent().map(|p| p.to_string_lossy().to_string());
        lines.extend(place.map(|p| line("Where", p).into_any_element()));
        if one.is_some() {
            for (label, t) in [("Made", f.made), ("Changed", f.changed), ("Opened", f.opened)] {
                lines.push(line(label, if ready { kinds::when(t) } else { String::new() }).into_any_element());
            }
        }
        let has = |a: FILE_FLAGS_AND_ATTRIBUTES| f.flags & a.0 != 0;
        let row = |id: &'static str, label: &'static str, flag: FILE_FLAGS_AND_ATTRIBUTES, cx: &mut Context<Self>| {
            let on = has(flag);
            let s = switch(id, on, ready).when(ready, |d| d.on_click(cx.listener(move |this, _, _, cx| this.set_mark(flag, !on, cx))));
            div().h(px(34.)).flex().items_center().text_size(pt(12.5)).child(div().flex_1().child(label)).child(s)
        };
        let marks = one.as_ref().filter(|_| drive.is_none()).map(|_| {
            // Windows gives this mark another meaning on folders.
            let only = (!dir).then(|| row("read-only", "Read only", FILE_ATTRIBUTE_READONLY, cx));
            card().px(px(14.)).py(px(4.)).flex().flex_col().children(only).child(row("hidden", "Hidden", FILE_ATTRIBUTE_HIDDEN, cx))
        });
        let who = one.clone().map(|p| chip("about-who", "Permissions…", false).on_click(cx.listener(move |this, _, _, cx| {
            let p = p.clone();
            this.outside("Permissions", cx, move |h, say| ask::permissions(h, p, say));
        })));
        let all = a.paths.clone();
        let copy = chip("about-copy", "Copy the path", false).on_click(cx.listener(move |this, _, _, cx| {
            let text = all.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\r\n");
            this.say("Copied the path".into(), false, cx);
            thread("copy", move || _ = paste::set_text(&text));
        }));
        let feet = div().pt(px(4.)).flex().gap(px(8.)).child(copy).children(who).child(div().flex_1()).child(chip("about-done", "Done", true).on_click(cx.listener(|this, _, _, cx| this.shut_about(cx))));
        let high = f32::from(window.viewport_size().height) - 90.;
        let body = div().id("about-body").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(14.)).child(weight).child(div().px(px(4.)).flex().flex_col().children(lines)).children(marks);
        let panel = panel().w(px(440.)).max_h(px(high)).p(px(20.)).flex().flex_col().gap(px(16.)).occlude().child(head).child(body).child(feet);
        Some(panel.with_animation("about-in", Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()), |d, t| d.opacity(t).mt(px(14. * (1. - t)))).into_any_element())
    }

    /// Counts the folders that are in sight, unless somebody does not want to know.
    pub fn weigh(&mut self, anew: bool) {
        let t = self.tab();
        if super::super::demo() || !self.store.sizes || self.about.is_some() || t.deep() || t.fresh || t.state != State::Ready || !t.folder.items.iter().any(|i| i.is(DIR)) {
            return;
        }
        let path = t.path.clone();
        self.weigher.want(vec![path], anew);
    }
}

#[cfg(test)]
mod tests {
    use super::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, Path, facts, mark};
    use crate::sys::safe::tests::Yard;

    #[test]
    fn marks_come_and_go_alone() {
        let y = Yard::new("about");
        let f = y.file(r"a\1");
        let hidden = |p: &Path| facts(&[p.into()]).flags & FILE_ATTRIBUTE_HIDDEN.0 != 0;
        let locked = |p: &Path| facts(&[p.into()]).flags & FILE_ATTRIBUTE_READONLY.0 != 0;
        mark(&f, FILE_ATTRIBUTE_READONLY, true).unwrap();
        mark(&f, FILE_ATTRIBUTE_HIDDEN, true).unwrap();
        assert!(hidden(&f) && locked(&f));
        mark(&f, FILE_ATTRIBUTE_READONLY, false).unwrap();
        assert!(hidden(&f) && !locked(&f));
        mark(&f, FILE_ATTRIBUTE_HIDDEN, false).unwrap();
        assert!(!hidden(&f));
        assert!(mark(&y.0.join("nothing"), FILE_ATTRIBUTE_HIDDEN, true).is_err());
    }

    #[test]
    fn many_files_are_added_up() {
        let y = Yard::new("facts");
        let all = [y.file("1"), y.file("2"), y.0.join("gone")];
        let f = facts(&all);
        assert_eq!((f.files, f.size, f.made), (2, 2 * std::fs::metadata(&all[0]).unwrap().len(), 0));
        assert!(f.disk > 0);
        y.file(r"deep\3");
        assert_eq!(facts(std::slice::from_ref(&y.0)).below, [y.0.join("deep")]);
    }
}
