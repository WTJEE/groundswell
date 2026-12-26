//! The icons and thumbnails that are at hand. When they take too much room, those that were
//! not seen for the longest time go.

use super::kinds::{self, Group};
use super::{Word, demo};
use crate::dust;
use crate::sys::folder::{CLOUD, Folder};
use crate::sys::icons::Sizes;
use crate::sys::pictures::{Painter, Picture, Whose};
use crate::ui::*;
use std::collections::HashMap;
use std::sync::Arc;

/// The size of icons in the list, and the largest in the grid, in points.
pub const ICONS: (f32, f32) = (18., 72.);
/// Most bytes of pictures to keep.
const ROOM: usize = 24 << 20;

struct Shown {
    /// Small and large, or the same one twice. None if there is no picture.
    pictures: Option<[Arc<RenderImage>; 2]>,
    size: (u32, u32),
    bytes: usize,
    used: u64,
}

pub struct Gallery {
    painter: Option<Painter>,
    kinds: HashMap<Box<str>, Option<[Arc<RenderImage>; 2]>>,
    others: HashMap<Whose, Shown>,
    bytes: usize,
    /// Goes up with every picture of the window.
    turn: u64,
    wants: Vec<Whose>,
    pub scale: f32,
}

impl Gallery {
    pub fn new(scale: f32, tx: async_channel::Sender<Word>) -> Self {
        let sizes = Sizes((ICONS.0 * scale).round() as u32, (ICONS.1 * scale).round() as u32);
        let painter = Painter::start(sizes, move |whose, p| tx.send_blocking(Word::Picture(whose, p)).is_ok());
        Self { painter: Some(painter), kinds: HashMap::new(), others: HashMap::new(), bytes: 0, turn: 0, wants: vec![], scale }
    }

    pub fn begin(&mut self) {
        self.turn += 1;
        self.wants.clear();
    }

    /// Asks for everything that was missing since `begin`.
    pub fn end(&mut self) {
        if let Some(p) = &self.painter {
            p.want(std::mem::take(&mut self.wants));
        }
    }

    /// The icon of an item, small or large.
    pub fn icon(&mut self, f: &Folder, i: usize, large: bool) -> Option<Arc<RenderImage>> {
        let ext = f.ext(i);
        // The icons of Windows show which programs somebody uses.
        if super::super::demo() {
            return None;
        }
        if kinds::group(ext) == Group::Program {
            return self.other(Whose::Own(f.path(i))).and_then(|s| s.pictures.as_ref()).map(|p| p[large as usize].clone());
        }
        match self.kinds.get(ext) {
            Some(p) => p.as_ref().map(|p| p[large as usize].clone()),
            None => {
                let whose = Whose::Kind(ext.into());
                if !self.wants.contains(&whose) {
                    // Icons first: they are quick and stand for many files.
                    self.wants.insert(0, whose);
                }
                None
            }
        }
    }

    /// What a file looks like, and its width and height, if it looks like anything.
    pub fn inside(&mut self, f: &Folder, i: usize, side: f32) -> Option<(Arc<RenderImage>, (u32, u32))> {
        if !kinds::has_inside(f.ext(i)) || f.items[i].size == 0 || f.items[i].is(CLOUD) {
            return None;
        }
        // In a few steps only, so that not every change of the size makes all of them anew.
        let side = ((side * self.scale / 64.).ceil() * 64.) as u32;
        let whose = Whose::Inside(f.path(i), f.items[i].time, side);
        if super::super::demo() && !self.others.contains_key(&whose) {
            if kinds::group(f.ext(i)) != Group::Picture {
                return None;
            }
            self.put(whose.clone(), Picture::Inside(demo::picture(&f.name(i), side)));
        }
        let s = self.other(whose)?;
        Some((s.pictures.as_ref()?[0].clone(), s.size))
    }

    fn other(&mut self, whose: Whose) -> Option<&Shown> {
        if !self.others.contains_key(&whose) {
            self.wants.push(whose);
            return None;
        }
        let s = self.others.get_mut(&whose)?;
        s.used = self.turn;
        Some(s)
    }

    pub fn put(&mut self, whose: Whose, p: Picture) {
        let make = |p: crate::sys::Pixels| dust::picture(p.w, p.h, Arc::try_unwrap(p.bgra).unwrap_or_else(|b| b.to_vec()));
        let (pictures, size, bytes) = match p {
            Picture::Icon(i) => {
                let bytes = i.small.bgra.len() + i.big.bgra.len();
                let size = (i.big.w, i.big.h);
                (Some([make(i.small), make(i.big)]), size, bytes)
            }
            Picture::Inside(p) => {
                let (size, bytes) = ((p.w, p.h), p.bgra.len());
                let p = make(p);
                (Some([p.clone(), p]), size, bytes)
            }
            Picture::Nothing => (None, (0, 0), 0),
        };
        if let Whose::Kind(ext) = whose {
            self.kinds.insert(ext, pictures);
            return;
        }
        self.bytes += bytes;
        if let Some(old) = self.others.insert(whose, Shown { pictures, size, bytes, used: self.turn }) {
            self.bytes -= old.bytes;
        }
    }

    /// Lets go of what is too much, also on the graphics card.
    pub fn tidy(&mut self, cx: &mut App) {
        if self.bytes <= ROOM && self.others.len() < 5000 {
            return;
        }
        let mut by_age: Vec<(u64, Whose)> = self.others.iter().filter(|s| s.1.used + 1 < self.turn).map(|s| (s.1.used, s.0.clone())).collect();
        by_age.sort_unstable_by_key(|a| a.0);
        for (_, whose) in by_age {
            if self.bytes <= ROOM / 4 * 3 && self.others.len() < 4000 {
                return;
            }
            let Some(old) = self.others.remove(&whose) else { continue };
            self.bytes -= old.bytes;
            for p in old.pictures.into_iter().flatten() {
                cx.drop_image(p, None);
            }
        }
    }

    /// Forgets the pictures of files; they come back when they are needed.
    pub fn empty(&mut self, cx: &mut App) {
        self.bytes = 0;
        for p in std::mem::take(&mut self.others).into_values().filter_map(|s| s.pictures).flatten() {
            cx.drop_image(p, None);
        }
    }
}

/// A picture as large as it can be in the room for it, without being stretched.
pub fn fitted(p: Arc<RenderImage>, (w, h): (u32, u32), room: (f32, f32), scale: f32, round: f32) -> impl IntoElement {
    let (w, h) = (w.max(1) as f32 / scale, h.max(1) as f32 / scale);
    let by = (room.0 / w).min(room.1 / h).min(1.);
    picture(p, round).w(px(w * by)).h(px(h * by)).flex_none()
}

/// The symbol for a folder in our own colours, or one for a file whose icon is on its way.
pub fn stand_in(folder: bool, ext: &str, side: f32) -> AnyElement {
    if folder {
        return icon("folder-on", side, blue().opacity(0.9)).into_any_element();
    }
    let symbol = match kinds::group(ext) {
        Group::Picture => "image",
        Group::Video => "film",
        Group::Sound => "songs",
        Group::Text => "text",
        Group::Program => "windows",
        Group::Paper | Group::Other => "file",
    };
    icon(symbol, side, ink(0.55)).into_any_element()
}
