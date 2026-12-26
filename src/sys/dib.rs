//! Turns the bytes programs put on the clipboard into pictures, and pictures into such bytes.
//! Everything in here may be broken or a lie, so nothing is believed before it was checked.

use super::Pixels;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageBuffer, ImageEncoder, ImageReader, Limits, Pixel, Rgb, Rgba, imageops};
use std::io::{Cursor, Write};
use std::sync::Arc;

/// Longer sides and more bytes than this are no picture of a screen.
const SIDE: u32 = 32_000;
pub const BYTES: usize = 420 << 20;

/// Rows from the top, red first, three bytes a pixel, or four if parts of it can be seen through.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    clear: bool,
    px: Vec<u8>,
}

/// Where one colour sits in a pixel.
#[derive(Clone, Copy)]
struct Part {
    mask: u32,
    shift: u32,
    most: u64,
}

impl Part {
    fn new(mask: u32) -> Self {
        let shift = if mask == 0 { 0 } else { mask.trailing_zeros() };
        Self { mask, shift, most: ((mask >> shift) as u64).max(1) }
    }

    fn of(self, v: u32) -> u8 {
        (((v & self.mask) >> self.shift) as u64 * 255 / self.most) as u8
    }
}

/// CF_DIB and CF_DIBV5: a header, sometimes masks or colours, then the pixels. Works in the
/// memory it is given, because three large screens are a hundred megabytes.
pub fn from_dib(mut d: Vec<u8>) -> Option<Picture> {
    const PLAIN: [u32; 3] = [0xFF0000, 0xFF00, 0xFF];
    let word = |at: usize| d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let head = word(0)? as usize;
    if !(40..=124).contains(&head) || d.len() < head {
        return None;
    }
    let (w, high) = (word(4)?, word(8)? as i32);
    let (bits, how, colours) = (word(12)? >> 16, word(16)?, word(32)? as usize);
    let h = high.unsigned_abs();
    if w == 0 || h == 0 || w > SIDE || h > SIDE || colours > 256 {
        return None;
    }
    let masks = || Some([word(40)?, word(44)?, word(48)?]);
    let (colour, alpha, extra) = match (how, bits) {
        (0, 24) => (PLAIN, 0, 0),
        (0, 32) => (PLAIN, 0xFF00_0000, 0),
        (0, 16) => ([0x7C00, 0x3E0, 0x1F], 0, 0),
        (3, 16 | 32) => (masks()?, if head >= 56 { word(52)? } else { 0 }, if head == 40 { 12 } else { 0 }),
        (6, 16 | 32) => (masks()?, word(52)?, if head == 40 { 16 } else { 0 }),
        _ => return None,
    };
    let mut from = head + extra + colours * 4;
    let row = (w as usize * bits as usize).div_ceil(32) * 4;
    let all = row.checked_mul(h as usize).filter(|n| *n <= BYTES)?;
    // Windows itself sometimes repeats the masks behind a header that has them already.
    if how == 3 && head > 52 && d.len() >= from + 12 + all && d[from..from + 12] == d[40..52] {
        from += 12;
    }
    if d.len() < from + all {
        return None;
    }
    let (w, h, step) = (w as usize, h as usize, bits as usize / 8);
    if high > 0 {
        for y in 0..h / 2 {
            let (a, b) = d[from + y * row..from + (h - y) * row].split_at_mut((h - 1 - 2 * y) * row);
            a[..row].swap_with_slice(b);
        }
    }
    let read = |p: &[u8]| match *p {
        [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
        [a, b, c] => u32::from_le_bytes([a, b, c, 0]),
        [a, b] => u32::from_le_bytes([a, b, 0, 0]),
        _ => 0,
    };
    let line = |y: usize| from + y * row..from + y * row + w * step;
    // Most programs leave the last byte empty or full. Only something in between was meant.
    let (mut any, mut every) = (0, alpha);
    if alpha != 0 {
        for y in 0..h {
            (any, every) = d[line(y)].chunks_exact(step).fold((any, every), |(any, every), p| (any | read(p), every & read(p)));
        }
    }
    let clear = any & alpha != 0 && every != alpha;
    let n = if clear { 4 } else { 3 };
    let ([r, g, b], a) = (colour.map(Part::new), Part::new(alpha));
    let turn = |from: &[u8], to: &mut [u8]| {
        let pairs = from.chunks_exact(step).zip(to.chunks_exact_mut(n));
        match (colour == PLAIN, step, n) {
            (true, 3 | 4, 3) => pairs.for_each(|(p, q)| (q[0], q[1], q[2]) = (p[2], p[1], p[0])),
            _ => pairs.for_each(|(p, q)| q.copy_from_slice(&[r.of(read(p)), g.of(read(p)), b.of(read(p)), a.of(read(p))][..n])),
        }
    };
    let out = |y: usize| y * w * n..(y + 1) * w * n;
    let px = if n <= step {
        // Never writes further than it has read.
        let mut now = vec![0; w * step];
        for y in 0..h {
            now.copy_from_slice(&d[line(y)]);
            turn(&now, &mut d[out(y)]);
        }
        d.truncate(w * h * n);
        d
    } else {
        let mut px = vec![0; w * h * n];
        (0..h).for_each(|y| turn(&d[line(y)], &mut px[out(y)]));
        px
    };
    Some(Picture { w: w as u32, h: h as u32, clear, px })
}

fn reader(bytes: &[u8]) -> Option<ImageReader<Cursor<&[u8]>>> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut l = Limits::default();
    (l.max_image_width, l.max_image_height, l.max_alloc) = (Some(SIDE), Some(SIDE), Some(BYTES as u64));
    r.limits(l);
    Some(r)
}

/// The contents of a PNG or JPEG file.
pub fn from_file(bytes: &[u8]) -> Option<Picture> {
    let p = reader(bytes)?.decode().ok()?;
    let (w, h) = p.dimensions();
    if !p.color().has_alpha() {
        return Some(Picture { w, h, clear: false, px: p.into_rgb8().into_raw() });
    }
    let p = p.into_rgba8();
    let clear = p.as_raw().chunks_exact(4).any(|p| p[3] != 255);
    let px = if clear { p.into_raw() } else { DynamicImage::ImageRgba8(p).into_rgb8().into_raw() };
    Some(Picture { w, h, clear, px })
}

impl Picture {
    #[cfg(test)]
    pub fn new(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Self {
        Self { w, h, clear: false, px: (0..w * h).flat_map(|i| f(i % w, i / w)).collect() }
    }

    pub fn write_png(&self, to: impl Write) -> image::ImageResult<()> {
        let kind = if self.clear { ExtendedColorType::Rgba8 } else { ExtendedColorType::Rgb8 };
        PngEncoder::new_with_quality(to, CompressionType::Fast, FilterType::Adaptive).write_image(&self.px, self.w, self.h, kind)
    }

    /// What programs that know no PNG expect on the clipboard.
    pub fn dib(&self) -> Vec<u8> {
        let (w, n) = (self.w as usize, if self.clear { 4 } else { 3 });
        let mut out = Vec::with_capacity(40 + w * self.h as usize * 4);
        for v in [40, self.w, self.h, 1 | 32 << 16, 0, self.w * self.h * 4, 0, 0, 0, 0] {
            out.extend(u32::to_le_bytes(v));
        }
        for row in self.px.chunks_exact(w * n).rev() {
            out.extend(row.chunks_exact(n).flat_map(|p| [p[2], p[1], p[0], if n == 4 { p[3] } else { 255 }]));
        }
        out
    }

    fn scaled(&self, area: [u32; 4], to: (u32, u32)) -> Pixels {
        fn go<P: Pixel<Subpixel = u8> + 'static>(p: &Picture, [x, y, w, h]: [u32; 4], to: (u32, u32)) -> Vec<P> {
            let Some(whole) = ImageBuffer::<P, &[u8]>::from_raw(p.w, p.h, &p.px) else { return vec![] };
            let part = imageops::crop_imm(&whole, x, y, w, h);
            let small = if w > to.0 * 4 && h > to.1 * 4 {
                // Averages everything first. The slow and sharp way is for the rest.
                imageops::resize(&imageops::thumbnail(&*part, to.0 * 2, to.1 * 2), to.0, to.1, imageops::FilterType::Triangle)
            } else {
                imageops::resize(&*part, to.0, to.1, imageops::FilterType::CatmullRom)
            };
            small.pixels().copied().collect()
        }
        let bgra = if self.clear { go::<Rgba<u8>>(self, area, to).iter().flat_map(|p| [p.0[2], p.0[1], p.0[0], p.0[3]]).collect() } else { go::<Rgb<u8>>(self, area, to).iter().flat_map(|p| [p.0[2], p.0[1], p.0[0], 255]).collect() };
        Pixels { w: to.0, h: to.1, bgra: Arc::new(bgra) }
    }

    /// All of it, no larger than this and never larger than it is.
    pub fn inside(&self, w: u32, h: u32) -> Pixels {
        self.scaled([0, 0, self.w, self.h], inside((self.w, self.h), (w, h)))
    }

    /// Its middle, so that it fills an area. Long strips are shown whole instead.
    pub fn filling(&self, w: u32, h: u32) -> Pixels {
        let (fw, fh) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        if fw.max(fh) / fw.min(fh) > 2.4 {
            return self.inside(w, h);
        }
        let k = fw.min(fh).max(1.);
        let (cw, ch) = (((w as f32 * k).round() as u32).min(self.w), ((h as f32 * k).round() as u32).min(self.h));
        let to = (((cw as f32 / k).round() as u32).clamp(1, w), ((ch as f32 / k).round() as u32).clamp(1, h));
        self.scaled([(self.w - cw) / 2, (self.h - ch) / 2, cw, ch], to)
    }

    /// A copy that is small enough to make several pictures of it quickly.
    pub fn smaller(&self) -> Option<Self> {
        let k = self.w.min(self.h) / 540;
        if k < 2 || self.clear {
            return None;
        }
        let (w, h) = (self.w / k, self.h / k);
        let whole = ImageBuffer::<Rgb<u8>, &[u8]>::from_raw(self.w, self.h, &self.px)?;
        Some(Self { w, h, clear: false, px: imageops::thumbnail(&whole, w, h).into_raw() })
    }

    /// A few numbers that are nearly the same for the same picture, whichever way it came.
    pub fn print(&self) -> Vec<u8> {
        self.scaled([0, 0, self.w, self.h], (16.min(self.w), 16.min(self.h))).bgra.to_vec()
    }
}

/// The size of something that has to fit, keeping its shape.
pub fn inside((w, h): (u32, u32), (most_w, most_h): (u32, u32)) -> (u32, u32) {
    let k = (most_w as f32 / w as f32).min(most_h as f32 / h as f32).min(1.);
    (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::{Picture, from_dib, from_file};

    /// Red, green and blue in the upper row, black, white and something in between below.
    const W: u32 = 3;
    const H: u32 = 2;
    fn colour(x: u32, y: u32) -> [u8; 3] {
        [[[255, 0, 0], [0, 255, 0], [0, 0, 255]], [[0, 0, 0], [255, 255, 255], [16, 132, 90]]][y as usize][x as usize]
    }

    fn head(size: u32, w: i32, h: i32, bits: u32, how: u32) -> Vec<u8> {
        let mut d: Vec<u8> = [size, w as u32, h as u32, 1 | bits << 16, how, 0, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        d.resize(size as usize, 0);
        d
    }

    fn rows(d: &mut Vec<u8>, up: bool, pixel: impl Fn([u8; 3]) -> Vec<u8>) {
        for i in 0..H {
            let y = if up { H - 1 - i } else { i };
            let begin = d.len();
            (0..W).for_each(|x| d.extend(pixel(colour(x, y))));
            let row = d.len() - begin;
            d.resize(begin + row.div_ceil(4) * 4, 0xAA);
        }
    }

    fn right() -> Picture {
        Picture::new(W, H, colour)
    }

    #[test]
    fn plain_pictures_from_both_ends() {
        for (up, h) in [(true, H as i32), (false, -(H as i32))] {
            let mut d = head(40, W as i32, h, 24, 0);
            rows(&mut d, up, |c| vec![c[2], c[1], c[0]]);
            assert_eq!(from_dib(d), Some(right()));
            // Empty or full transparency means that there is none.
            for a in [0, 255] {
                let mut d = head(40, W as i32, h, 32, 0);
                rows(&mut d, up, |c| vec![c[2], c[1], c[0], a]);
                d.extend([7; 12]);
                assert_eq!(from_dib(d), Some(right()));
            }
        }
    }

    #[test]
    fn real_transparency_stays() {
        let mut d = head(40, W as i32, H as i32, 32, 0);
        rows(&mut d, true, |c| vec![c[2], c[1], c[0], c[1] / 2 + 1]);
        let p = from_dib(d).unwrap();
        assert!(p.clear);
        assert_eq!(p.px[..8], [255, 0, 0, 1, 0, 255, 0, 128]);
        assert_eq!(p.inside(9, 9).bgra[..4], [0, 0, 255, 1]);
        let mut png = vec![];
        p.write_png(&mut png).unwrap();
        assert_eq!(from_file(&png), Some(p));
    }

    #[test]
    fn masks_say_where_the_colours_are() {
        let bytes: Vec<u8> = [0xFFu32, 0xFF00, 0xFF0000].iter().flat_map(|m| m.to_le_bytes()).collect();
        // Behind the old header, inside the new one, and inside with a useless second copy.
        for (size, again) in [(40, true), (124, false), (124, true)] {
            let mut d = head(size, W as i32, H as i32, 32, 3);
            if size > 40 {
                d[40..52].copy_from_slice(&bytes);
                d[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
            }
            if again {
                d.extend(&bytes);
            }
            rows(&mut d, true, |c| vec![c[0], c[1], c[2], 0]);
            assert_eq!(from_dib(d), Some(right()), "{size} {again}");
        }
        // Five, six and five bits.
        let mut d = head(40, W as i32, H as i32, 16, 3);
        d.extend([0xF800u32, 0x7E0, 0x1F].iter().flat_map(|m| m.to_le_bytes()));
        rows(&mut d, true, |c| ((c[0] as u16 >> 3) << 11 | (c[1] as u16 >> 2) << 5 | c[2] as u16 >> 3).to_le_bytes().to_vec());
        let p = from_dib(d).unwrap();
        assert!(p.px.iter().zip(&right().px).all(|(a, b)| a.abs_diff(*b) < 8), "{p:?}");
    }

    #[test]
    fn broken_ones_are_refused() {
        let with = |f: fn(&mut Vec<u8>)| {
            let mut d = head(40, W as i32, H as i32, 32, 0);
            rows(&mut d, true, |c| vec![c[2], c[1], c[0], 0]);
            f(&mut d);
            from_dib(d)
        };
        assert!(with(|_| ()).is_some());
        let bad: [fn(&mut Vec<u8>); 14] = [
            |d| d.clear(),
            |d| d.truncate(3),
            |d| d.truncate(39),
            |d| d.truncate(60),
            |d| _ = d.pop(),
            |d| d[0] = 12,
            |d| d[0..4].fill(0xFF),
            |d| d[4..8].fill(0),
            |d| d[4..8].fill(0xFF),
            |d| d[8..12].fill(0),
            |d| d[8..12].copy_from_slice(&i32::MIN.to_le_bytes()),
            |d| d[4..12].copy_from_slice(&[0, 0x7D, 0, 0, 0, 0x7D, 0, 0]),
            |d| d[14] = 7,
            |d| d[32..36].fill(0xFF),
        ];
        for (i, f) in bad.into_iter().enumerate() {
            assert_eq!(with(f), None, "{i}");
        }
        assert_eq!(from_file(b"\x89PNG\r\n\x1a\nnothing"), None);
        assert_eq!(from_file(b""), None);
    }

    #[test]
    fn nonsense_never_panics() {
        let mut seed = 1u32;
        for _ in 0..300_000 {
            let mut d = head(40, W as i32, H as i32, 32, 0);
            d.resize(200, 1);
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                d[(seed >> 8) as usize % 56] = (seed >> 24) as u8;
            }
            if let Some(p) = from_dib(d) {
                assert!(p.px.len() <= 200 * 2);
            }
        }
    }

    #[test]
    fn a_png_that_promises_too_much_is_refused() {
        let mut png = vec![];
        right().write_png(&mut png).unwrap();
        png[16..24].copy_from_slice(&[0, 0, 0x7C, 0, 0, 0, 0x7C, 0]);
        assert_eq!(from_file(&png), None);
    }

    #[test]
    fn copies_come_back_the_same() {
        assert_eq!(from_dib(right().dib()), Some(right()));
        let mut png = vec![];
        right().write_png(&mut png).unwrap();
        assert_eq!(from_file(&png), Some(right()));
    }

    #[test]
    fn small_pictures_keep_their_shape() {
        let size = |p: crate::sys::Pixels| (p.w, p.h, p.bgra.len());
        let p = Picture::new(1200, 400, |x, _| [(x / 5) as u8; 3]);
        assert_eq!(size(p.inside(300, 300)), (300, 100, 120_000));
        assert_eq!(size(p.inside(3000, 3000)), (1200, 400, 1_920_000));
        assert_eq!(size(p.filling(160, 100)), (160, 100, 64_000));
        assert_eq!(size(Picture::new(1000, 10, |_, _| [9; 3]).filling(160, 100)), (160, 2, 1280));
        assert_eq!(size(Picture::new(5, 4, |_, _| [9; 3]).filling(160, 100)), (5, 4, 80));
    }

    /// Three screens of 3840 x 2160 side by side.
    #[test]
    #[ignore = "takes a while; run it with --nocapture for the numbers"]
    fn three_large_screens() {
        let (w, h) = (11_520u32, 2160u32);
        let mut d = head(40, w as i32, h as i32, 32, 0);
        d.extend((0..w * h).flat_map(|i| {
            let (x, y) = (i % w, i / w);
            // Windows with text: flat areas and small busy ones.
            let busy = (x / 9 + y / 14) % 3 == 0 && x % 900 < 500;
            let v = if busy { (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761) >> 25 } else { x / 900 * 9 };
            [v as u8, (v / 2) as u8, 40, 0]
        }));
        let mut t = std::time::Instant::now();
        let mut lap = |what: &str| {
            println!("{what}: {:?}", t.elapsed());
            t = std::time::Instant::now();
        };
        let p = from_dib(d).unwrap();
        lap("read");
        let s = p.smaller().unwrap();
        lap("smaller");
        (s.filling(137, 86), s.filling(48, 30), s.print());
        lap("thumbnails");
        let mut png = vec![];
        p.write_png(&mut png).unwrap();
        lap(&format!("encoded to {} MB", png.len() >> 20));
        let p = from_file(&png).unwrap();
        lap("decoded");
        p.inside(584, 300);
        lap("preview");
    }
}
