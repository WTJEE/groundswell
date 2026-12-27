//! The preview on Space: what is in a file, without opening it.

use crate::app::glyph::For;
use super::kinds::Group;
use super::menu::panel;
use super::*;
use crate::dust;
use crate::sys::folder::{CLOUD, Item, LINK};
use crate::sys::{Pixels as Bits, com_shell, icons};
use std::io::Read;
use std::sync::Mutex;

/// More of a text than this is not read, unless a find is further down.
const MOST: u64 = 200 << 10;
const FAR: u64 = 16 << 20;

/// What a thread found out about the file.
pub enum Part {
    Picture(Bits),
    /// Lines, and whether there is more.
    Text(Vec<SharedString>, bool),
    Nothing,
}

enum Shows {
    Waiting,
    Picture(Arc<RenderImage>, (u32, u32)),
    Text(Arc<Vec<SharedString>>, bool),
    Facts,
}

pub struct Look {
    pub path: PathBuf,
    item: Item,
    turn: u64,
    /// The line somebody was looking for.
    line: Option<u32>,
    shows: Shows,
    /// Set when nobody wants to know any more.
    stop: Arc<AtomicBool>,
    scroll: UniformListScrollHandle,
}

impl Look {
    /// Brings the line into the middle.
    fn reveal(&self) {
        if let (Some(n), Shows::Text(all, _)) = (self.line, &self.shows) {
            self.scroll.scroll_to_item((n as usize - 1).min(all.len().saturating_sub(1)), ScrollStrategy::Center);
        }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// Bytes as lines of text, or nothing if they are something else.
fn lines(bytes: &[u8]) -> Option<Vec<SharedString>> {
    let wide = |b: &[u8], read: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| read([c[0], c[1]])).collect::<Vec<_>>());
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into(),
        all if all.contains(&0) => return None,
        all => match std::str::from_utf8(all) {
            Ok(t) => t.into(),
            // Only the last letter was cut in two.
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&all[..e.valid_up_to()]).into(),
            // An old text in Latin letters.
            Err(_) => all.iter().map(|b| *b as char).collect(),
        },
    };
    Some(text.lines().map(|l| l.chars().take(400).collect::<String>().replace('\t', "    ").replace(|c: char| c.is_control(), "").into()).collect())
}

fn read_text(path: &Path, line: Option<u32>) -> Option<Part> {
    let most = if line.is_some() { FAR } else { MOST };
    let mut bytes = vec![];
    std::fs::File::open(folder::real(path)).ok()?.take(most).read_to_end(&mut bytes).ok()?;
    let more = bytes.len() as u64 == most;
    Some(Part::Text(lines(&bytes)?, more))
}

impl Files {
    pub fn toggle_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.look.is_some() {
            return self.shut_look(cx);
        }
        if self.tab().cursor.is_none()
            && let Some(first) = self.tab().rows.shown.first().copied()
        {
            self.tab_mut().pick_one(first);
        }
        window.focus(&self.focus, cx);
        self.look_at_cursor(window.viewport_size().into(), cx);
    }

    /// Follows the selection while the preview is open.
    pub fn look_moved(&mut self, cx: &mut Context<Self>) {
        if self.look.is_some() {
            self.look_at_cursor(None, cx);
        }
    }

    fn look_at_cursor(&mut self, room: Option<Size<Pixels>>, cx: &mut Context<Self>) {
        static LAST: Mutex<(u64, u32)> = Mutex::new((0, 800));
        let t = self.tab();
        let Some(i) = t.cursor.map(|i| i as usize).filter(|i| *i < t.folder.items.len()) else { return };
        let (path, item, ext) = (t.folder.path(i), t.folder.items[i], t.folder.ext(i).to_string());
        let line = t.folder.lines.get(i).map(|l| l.number);
        if let Some(l) = self.look.as_mut().filter(|l| l.path == path) {
            // Another line of the same file.
            if line != l.line && line.is_some() {
                l.line = line;
                l.reveal();
                cx.notify();
            }
            return;
        }
        let (turn, side) = {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            last.0 += 1;
            if let Some(r) = room {
                last.1 = (f32::from(r.width.min(r.height * 1.5)) * self.gallery.scale) as u32;
            }
            *last
        };
        let stop = Arc::new(AtomicBool::new(false));
        // The last picture stays until the next one is there.
        let old = self.look.as_mut().map(|l| std::mem::replace(&mut l.shows, Shows::Waiting));
        self.look = Some(Look { path: path.clone(), item, turn, line, shows: old.unwrap_or(Shows::Waiting), stop: stop.clone(), scroll: UniformListScrollHandle::new() });
        cx.notify();
        // The folder in the preview comes first, and then the others go on.
        if item.is(DIR) && !item.is(LINK) && !super::super::demo() {
            self.weigher.want(vec![path.clone()], false);
        }
        let tx = self.tx.clone();
        let demo = super::super::demo();
        thread("preview", move || {
            let tell = |part| _ = tx.send_blocking(Word::Look(turn, part));
            if item.is(DIR) {
                return tell(Part::Nothing);
            }
            let made = match kinds::group(&ext) {
                // Reading it would download it.
                _ if item.is(CLOUD) => None,
                Group::Text if demo => lines(Some(demo::text(&plain(&path))).filter(|t| !t.is_empty()).unwrap_or(demo::TEXT).as_bytes()).map(|l| Part::Text(l, false)),
                Group::Picture if demo => Some(Part::Picture(demo::picture(&plain(&path), side.min(1200)))),
                _ if demo => None,
                Group::Text => read_text(&path, line),
                _ if folder::odd(&path) => None,
                _ if kinds::has_inside(&ext) => {
                    com_shell();
                    icons::thumbnail(&path.to_string_lossy(), side.clamp(256, 2048)).map(Part::Picture)
                }
                Group::Other | Group::Paper if !ext.is_empty() && kinds::name(&ext).ends_with(" file") || ext.is_empty() => read_text(&path, line),
                _ => None,
            };
            if !stop.load(Relaxed) {
                tell(made.unwrap_or(Part::Nothing));
            }
        });
    }

    pub fn look_part(&mut self, turn: u64, part: Part, cx: &mut Context<Self>) {
        let Some(l) = self.look.as_mut().filter(|l| l.turn == turn) else { return };
        let new = match part {
            Part::Picture(p) => {
                let size = (p.w, p.h);
                Shows::Picture(dust::picture(p.w, p.h, Arc::try_unwrap(p.bgra).unwrap_or_else(|b| b.to_vec())), size)
            }
            Part::Text(t, more) => Shows::Text(Arc::new(t), more),
            Part::Nothing => Shows::Facts,
        };
        if let Shows::Picture(p, _) = std::mem::replace(&mut l.shows, new) {
            cx.drop_image(p, None);
        }
        l.reveal();
    }

    pub fn shut_look(&mut self, cx: &mut Context<Self>) {
        if let Some(mut l) = self.look.take()
            && let Shows::Picture(p, _) = std::mem::replace(&mut l.shows, Shows::Waiting)
        {
            cx.drop_image(p, None);
        }
        self.weigh(false);
        cx.notify();
    }

    pub fn look_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let room = window.viewport_size();
        let (most_w, most_h) = (f32::from(room.width) - 80., f32::from(room.height) - 170.);
        let scale = window.scale_factor();
        let Some(l) = &self.look else { return div().into_any_element() };
        let ext = l.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dir = l.item.is(DIR);
        let mut facts = vec![if dir { "Folder".to_string() } else { kinds::name(&ext).into() }];
        match weigh::known(&l.path).filter(|_| dir) {
            Some(w) if w.sure => facts.push(format!("{}, {}", kinds::items(w.files as usize), kinds::size(w.size))),
            Some(w) => facts.push(format!("{} so far", kinds::size(w.size))),
            None if !dir => facts.push(kinds::size(l.item.size)),
            None => {}
        }
        facts.push(kinds::when(l.item.time));
        let facts = facts.join("   ");
        let (wide, body) = match &l.shows {
            Shows::Picture(p, (w, h)) => {
                let (w, h) = (*w as f32 / scale, *h as f32 / scale);
                let by = (most_w / w).min(most_h / h).min(1.);
                let (w, h) = (w * by, h * by);
                (w.max(360.), div().h(px(h.max(120.))).flex().items_center().justify_center().child(picture(p.clone(), 8.).w(px(w)).h(px(h))))
            }
            Shows::Text(text, more) => {
                let (n, lines, mark) = (text.len(), text.clone(), l.line);
                let list = uniform_list("text", n, move |rows, _, _| rows.map(|i| div().h(px(20.)).px(px(6.)).rounded(px(4.)).whitespace_nowrap().when(mark == Some(i as u32 + 1), |d| d.bg(blue().opacity(0.20)).text_color(rgb(0xDCE9FF))).child(lines[i].clone())).collect::<Vec<_>>()).track_scroll(&l.scroll).size_full();
                let high = (n as f32 * 20. + 28.).clamp(120., most_h);
                let body = div().h(px(high)).p(px(14.)).overflow_hidden().rounded(px(8.)).bg(rgb(0x0B0D10)).font_family("Consolas").text_size(pt(12.5)).text_color(ink(0.86)).child(list);
                (most_w.min(860.), body.when(*more, |d| d.border_b_1().border_color(blue().opacity(0.6))))
            }
            Shows::Waiting => (400., div().h(px(150.))),
            Shows::Facts => {
                let t = self.tab();
                let at = t.cursor.map(|i| i as usize).filter(|i| *i < t.folder.items.len());
                let f = t.folder.clone();
                let sign = self.sign(&l.path);
                let picture = if dir { self.gallery.glyph(For::Folder(sign), 104.) } else { at.and_then(|i| self.gallery.icon(&f, i, true)) };
                (400., div().h(px(150.)).flex().items_center().justify_center().children(picture.map(|p| crate::ui::picture(p, 0.).size(px(if dir { 104. } else { 72. })))))
            }
        };
        let Some(l) = &self.look else { return div().into_any_element() };
        panel()
            .w(px(wide + 20.))
            .p(px(10.))
            .flex()
            .flex_col()
            .occlude()
            .child(body)
            .child(
                div()
                    .pt(px(10.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().child(div().truncate().text_size(pt(14.)).font_weight(FontWeight::SEMIBOLD).child(plain(&l.path))).child(note(facts).pt(px(2.)).truncate()))
                    .child(chip("look-open", "Open", false).on_click(cx.listener(|this, _, window, cx| {
                        this.act(Act::Open, window, cx);
                    }))),
            )
            .with_animation("look-in", Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()), |d, t| d.opacity(t).mt(px(14. * (1. - t))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::lines;

    #[test]
    fn texts_of_all_ages() {
        let l = |b: &[u8]| lines(b).map(|l| l.join("|"));
        assert_eq!(l("a\r\nł\n\tb".as_bytes()), Some("a|ł|    b".into()));
        assert_eq!(l(&[0xFF, 0xFE, b'h', 0, b'i', 0]), Some("hi".into()));
        assert_eq!(l(&[b'a', 0xE9, b'b']), Some("aéb".into()));
        assert_eq!(l(&[b'a', 0xC5]), Some("a".into()));
        assert_eq!(l(&[1, 2, 0, 3]), None);
        assert_eq!(l(b""), Some("".into()));
    }
}
