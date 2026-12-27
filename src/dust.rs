//! Pictures made of thousands of points of blue light.
//!
//! Every point adds its light to one plane of brightness, placed between pixels so that
//! it glides instead of jumping. One table then turns brightness into colour.

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Points of a marble head: place, direction of the surface, weight.
static HEAD: &[u8] = include_bytes!("../assets/head.bin");
const LEVELS: usize = 1024;
/// Black, a deep blue, a full one and a pale one.
const TONES: [[f32; 3]; 4] = [[0.0; 3], [0.05, 0.20, 0.51], [0.18, 0.53, 1.0], [0.88, 0.95, 1.0]];

type Area = (usize, usize);

pub fn picture(w: u32, h: u32, bgra: Vec<u8>) -> Arc<RenderImage> {
    let p = RgbaImage::from_raw(w, h, bgra).unwrap_or_else(|| RgbaImage::new(w, h));
    Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(p)]))
}

pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline]
fn add(plane: &mut [u16], (w, h): Area, x: f32, y: f32, v: f32) {
    if !(x >= 0.0 && y >= 0.0 && x < (w - 1) as f32 && y < (h - 1) as f32) {
        return;
    }
    let (xi, yi) = (x as usize, y as usize);
    let (fx, fy, i) = (x - xi as f32, y - yi as f32, yi * w + xi);
    let (a, b) = (v * (1.0 - fy), v * fy);
    for (i, v) in [(i, a * (1.0 - fx)), (i + 1, a * fx), (i + w, b * (1.0 - fx)), (i + w + 1, b * fx)] {
        plane[i] = plane[i].saturating_add(v as u16);
    }
}

/// A point about three pixels wide.
fn add_big(plane: &mut [u16], area: Area, x: f32, y: f32, v: f32) {
    add(plane, area, x, y, v);
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        add(plane, area, x + dx, y + dy, v * 0.42);
    }
}

/// A point without a hard edge.
#[inline]
fn add_soft(plane: &mut [u16], (w, h): Area, x: f32, y: f32, v: f32) {
    if !(x >= 1.0 && y >= 1.0 && x < (w - 2) as f32 && y < (h - 2) as f32) {
        return;
    }
    let (xi, yi) = (x as usize, y as usize);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let near = |f: f32| [0.20 * (1.0 - f), 0.80 - 0.60 * f, 0.20 + 0.60 * f, 0.20 * f];
    let (across, down) = (near(fx), near(fy));
    for (r, b) in down.iter().enumerate() {
        let row = &mut plane[(yi - 1 + r) * w + xi - 1..][..4];
        for (p, a) in row.iter_mut().zip(across) {
            *p = p.saturating_add((v * a * b + 0.5) as u16);
        }
    }
}

type Ink = Arc<Vec<[u8; 4]>>;

/// Brightness as colour, made anew only when another colour is chosen.
fn ink() -> Ink {
    static INK: Mutex<Option<(u32, Ink)>> = Mutex::new(None);
    let colour = crate::ui::accent();
    let mut ink = INK.lock().unwrap_or_else(|e| e.into_inner());
    match &*ink {
        Some((c, i)) if *c == colour => i.clone(),
        _ => ink.insert((colour, Arc::new(mix(&tones(colour))))).1.clone(),
    }
}

/// The depths and heights of a colour, as far apart as those of the blue.
pub fn tones(colour: u32) -> [[f32; 3]; 4] {
    if colour == crate::looks::BLUE {
        return TONES;
    }
    let c = [16, 8, 0].map(|s| (colour >> s & 255) as f32 / 255.0);
    let full = c.map(|v| (v - 0.17 * (1.0 - v)).max(0.0));
    [[0.0; 3], full.map(|v| 0.51 * v.powf(1.3)), full, c.map(|v| 1.0 - 0.14 * (1.0 - v))]
}

fn mix(tones: &[[f32; 3]; 4]) -> Vec<[u8; 4]> {
    (0..LEVELS)
        .map(|i| {
            // Deep for a long way, pale only where a lot of light meets.
            let v = i as f32 / (LEVELS - 1) as f32;
            let stops = [0.0, 0.22, 0.60, 1.0];
            let s = (0..2).find(|s| v < stops[s + 1]).unwrap_or(2);
            let k = (v - stops[s]) / (stops[s + 1] - stops[s]);
            let [r, g, b]: [u8; 3] = std::array::from_fn(|c| ((tones[s][c] + (tones[s + 1][c] - tones[s][c]) * k) * 255.0 + 0.5) as u8);
            [b, g, r, 255]
        })
        .collect()
}

/// Turns the plane into a picture and clears it for the next one.
fn develop(plane: &mut [u16], (w, h): Area) -> Arc<RenderImage> {
    let mut out = vec![0u8; w * h * 4];
    let ink = ink();
    for (out, plane) in out.chunks_exact_mut(w * 4).zip(plane.chunks_exact_mut(w)) {
        // Above the waves there is nothing.
        if plane.iter().fold(0, |all, v| all | v) == 0 {
            continue;
        }
        for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(plane) {
            if *v > 0 {
                // Brightness becomes how much the point covers of what lies behind it.
                let level = (*v as usize).min(LEVELS - 1);
                *o = ink[level.max(LEVELS * 3 / 5)];
                o[3] = (level * 5 / 8).min(255) as u8;
                *v = 0;
            }
        }
    }
    picture(w as u32, h as u32, out)
}

fn random(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed >> 8) as f32 / (1u32 << 24) as f32
}

/// The sine of an angle that grows evenly, without asking for a sine each time.
struct Turn {
    at: (f32, f32),
    by: (f32, f32),
}

impl Turn {
    fn new(high: f32, from: f32, by: f32) -> Self {
        let (s, c) = from.sin_cos();
        Self { at: (s * high, c * high), by: by.sin_cos() }
    }

    fn next(&mut self) -> f32 {
        let ((s, c), (bs, bc)) = (self.at, self.by);
        self.at = (s * bc + c * bs, c * bc - s * bs);
        s
    }
}

/// What was heard. It starts in the middle of the bar and travels to both ends.
#[derive(Default)]
pub struct Echo {
    /// How loud it was, the latest first.
    past: VecDeque<f32>,
    follow: f32,
    /// When something was last heard.
    heard: Option<Instant>,
}

impl Echo {
    /// Takes the level of the last thirtieth of a second.
    pub fn hear(&mut self, level: f32) {
        // Quiet passages should be seen, too.
        let level = level.clamp(0.0, 1.0).powf(0.55);
        self.follow += (level - self.follow) * if level > self.follow { 0.62 } else { 0.16 };
        self.past.push_front(self.follow);
        self.past.truncate(400);
        self.heard = Some(Instant::now());
    }

    pub fn since(&self) -> Duration {
        self.heard.map_or(Duration::MAX, |h| h.elapsed())
    }

    /// Whether there is something to hear.
    pub fn sounds(&self) -> bool {
        self.since() < Duration::from_millis(250)
    }

    /// The latest first. Beyond them it was silent.
    pub fn past<const N: usize>(&self) -> [f32; N] {
        std::array::from_fn(|i| self.past.get(i).copied().unwrap_or(0.0))
    }
}

/// The swell along the bar, as the processor draws it.
#[derive(Default)]
pub struct Tide {
    echo: Echo,
    time: f32,
    plane: Vec<u16>,
    /// Counts the steps. Bars of the same size share the picture of a step.
    pub step: u64,
    drawn: Vec<(u64, [f32; 3], Arc<RenderImage>)>,
    /// Height and light as chosen, if not the normal ones.
    sea: Option<(f32, f32)>,
}

/// How far a wave travels in one step, in points of the interface. The same as in sea.hlsl.
const STEP: f32 = 13.0;

/// A higher bar needs more rows for the same dust.
pub fn rows(high: f32) -> usize {
    ((high / 5.4).round() as usize).clamp(9, 16)
}

impl Tide {
    /// Takes the level of the last thirtieth of a second.
    pub fn hear(&mut self, level: f32) {
        self.echo.hear(level);
        self.time += 1.0 / 30.0;
        self.step += 1;
    }

    /// How often a quiet sea moves.
    pub const DRIFT: Duration = Duration::from_millis(50);

    /// A small step of a quiet sea. Says no while there is something to hear.
    pub fn drift(&mut self) -> bool {
        if self.echo.sounds() {
            return false;
        }
        self.time += Self::DRIFT.as_secs_f32() * 0.7;
        self.step += 1;
        true
    }

    /// How high the waves are and how bright, 1 for the normal ones. Shows also in a sea that lies still.
    pub fn shape(&mut self, high: f32, light: f32) {
        self.sea = Some((high, light));
        self.step += 1;
    }

    /// The picture of this step, and those that nobody shows any more. While the bar itself
    /// changes its height, one picture for each step is enough: it is stretched.
    pub fn show(&mut self, w: f32, h: f32, scale: f32, changing: bool) -> (Arc<RenderImage>, Vec<Arc<RenderImage>>) {
        let want = [w, h, scale];
        if changing && let Some(d) = self.drawn.iter().rev().find(|d| d.0 == self.step && d.1[0] == w && d.1[2] == scale) {
            return (d.2.clone(), vec![]);
        }
        if let Some(d) = self.drawn.iter().find(|d| d.0 == self.step && d.1 == want) {
            return (d.2.clone(), vec![]);
        }
        let new = self.draw(w, h, scale);
        let step = self.step;
        let old = self.drawn.extract_if(.., |d| d.0 + 3 < step).map(|d| d.2).collect();
        self.drawn.push((step, want, new.clone()));
        (new, old)
    }

    fn at(&self, far: f32) -> f32 {
        let f = far / STEP;
        let (i, k) = (f as usize, f.fract());
        let get = |i: usize| self.echo.past.get(i).copied().unwrap_or(0.0);
        // Waves lose strength on their way.
        (get(i) + (get(i + 1) - get(i)) * k) * (1.0 - far / 1700.0).max(0.25)
    }

    pub fn draw(&mut self, w: f32, h: f32, scale: f32) -> Arc<RenderImage> {
        let (high, light) = self.sea.unwrap_or((1.0, 1.0));
        let rows = rows(h);
        let area = (((w * scale).round() as usize).max(8), ((h * scale).round() as usize).max(8));
        let mut plane = std::mem::take(&mut self.plane);
        plane.clear();
        plane.resize(area.0 * area.1, 0);
        let n = (w / 4.6) as usize;
        let t = self.time;
        let step = w / n as f32;
        let loud: Vec<f32> = (0..n).map(|i| self.at(((i as f32 + 0.5) * step - w / 2.0).abs())).collect();
        for r in 0..rows {
            let d = r as f32 / (rows - 1) as f32;
            let start = 0.005 * step;
            let mut parts = [
                Turn::new(0.62, start * 1.5 - t * 1.3 + d * 2.2, 0.01 * step * 1.5),
                Turn::new(0.26, start * 3.3 + t * 0.9 + d * 3.1, 0.01 * step * 3.3),
                Turn::new(0.12, start * 6.1 - t * 2.1 + d, 0.01 * step * 6.1),
            ];
            for (i, &loud) in loud.iter().enumerate() {
                let x = (i as f32 + 0.5) * step;
                let wave: f32 = parts.iter_mut().map(Turn::next).sum();
                // From below the edge up to the top, so that the whole bar is water.
                let y = 1.02 - high * (0.78 * d * (0.84 + 0.16 * loud) + (0.13 + 0.26 * loud) * (0.55 + 0.45 * d) * (wave + 0.42));
                let v = light * (640.0 + 720.0 * loud) * (1.0 - 0.45 * d) * (0.35 + 0.65 * smooth(wave * 0.6 + 0.5));
                let shift = if r % 2 == 0 { 0.0 } else { 2.3 };
                add_big(&mut plane, area, (x + shift) * scale, y * area.1 as f32, v * if scale >= 1.5 { 1.0 } else { 0.66 });
            }
        }
        // Single grains leave the water, rise and go out.
        let mut seed = 0x2545_F491;
        for _ in 0..(w / 13.0) as usize {
            let (place, beat, fast) = (random(&mut seed), random(&mut seed), random(&mut seed));
            let life = (t * (0.05 + 0.07 * fast) + beat).fract();
            let x = (place * w + (t * 0.5 + beat * TAU).sin() * 9.0 + (fast - 0.5) * 40.0 * life).rem_euclid(w);
            let v = light * 1250.0 * (life * std::f32::consts::PI).sin() * (0.35 + 0.65 * beat);
            add_big(&mut plane, area, x * scale, (0.98 - 0.94 * life) * area.1 as f32, v * if scale >= 1.5 { 1.0 } else { 0.66 });
        }
        let out = develop(&mut plane, area);
        self.plane = plane;
        out
    }
}

struct Grain {
    at: [f32; 3],
    out: [f32; 3],
    light: f32,
    beat: f32,
    loose: bool,
}

static GRAINS: LazyLock<Vec<Grain>> = LazyLock::new(|| {
    let mut seed = 0x9E37_79B9;
    HEAD.as_chunks::<10>()
        .0
        .iter()
        .map(|b| Grain {
            at: std::array::from_fn(|i| i16::from_le_bytes([b[i * 2], b[i * 2 + 1]]) as f32 / 16_000.0),
            out: std::array::from_fn(|i| b[6 + i] as i8 as f32 / 127.0),
            light: b[9] as f32 / 255.0,
            beat: random(&mut seed),
            loose: random(&mut seed) > 0.975,
        })
        .collect()
});

/// The marble head at time `t`. It gathers from dust in the first moments.
pub fn head(w: f32, h: f32, scale: f32, t: f32) -> Arc<RenderImage> {
    let area = (((w * scale) as usize).max(8), ((h * scale) as usize).max(8));
    let mut plane = vec![0u16; area.0 * area.1];
    let tall = area.1 as f32;
    let (cx, cy, r) = (area.0 as f32 / 2.0, tall * 0.46, tall * 0.385);
    // He looks to his right.
    let (ys, yc) = (-0.30 + 0.09 * (t * 0.34).sin()).sin_cos();
    let (ts, tc) = (0.05 + 0.03 * (t * 0.41).sin()).sin_cos();
    let rise = smooth(t / 0.9);
    let away = (1.0 - rise).powi(2);
    // They are in random order, so any first part will do.
    let share = 0.68 * (tall / 480.0).powf(1.3).clamp(0.22, 1.0);
    let count = (GRAINS.len() as f32 * share) as usize;
    let points: Vec<_> = GRAINS[..count]
        .par_iter()
        .with_min_len(8_000)
        .map(|g| {
            let ([x, y, z], [nx, ny, nz]) = (g.at, g.out);
            let (mut push, mut light, mut lift) = (away * (0.25 + 1.3 * g.beat), g.light, 0.0);
            if g.loose {
                let life = (t * 0.11 + g.beat).fract();
                push += life * 0.12;
                lift = life * life * 0.20;
                light *= 1.6 * (1.0 - life);
            }
            let (x, y, z) = (x + nx * push, y + ny * push + lift, z + nz * push);
            let (x, z, nz) = (x * yc + z * ys, z * yc - x * ys, nz * yc - nx * ys);
            let (y, z, nz) = (y * tc - z * ts, z * tc + y * ts, nz * tc + ny * ts);
            let p = 4.6 / (4.6 - z);
            let shine = (if nz > 0.0 { 1.0 } else { 0.26 }) * (0.50 + 0.50 * nz.abs().min(1.0));
            (cx + x * p * r, cy - y * p * r, light * shine * 300.0 * rise)
        })
        .collect();
    for (i, &(x, y, v)) in points.iter().enumerate() {
        match GRAINS[i].light {
            _ if i % 160 == 0 => add_big(&mut plane, area, x, y, v * 1.5),
            l if l > 0.62 => add(&mut plane, area, x, y, v),
            _ => add_soft(&mut plane, area, x, y, v),
        }
    }
    develop(&mut plane, area)
}

/// How many rows of points the hills have.
pub const HILLS: usize = 16;

/// Slow hills of points along the foot of a panel.
pub fn hills(w: f32, h: f32, scale: f32, t: f32) -> Arc<RenderImage> {
    let area = (((w * scale) as usize).max(8), ((h * scale) as usize).max(8));
    let mut plane = vec![0u16; area.0 * area.1];
    let n = (w / 4.4) as usize;
    let rise = smooth(t / 0.8);
    for i in 0..n {
        let x = (i as f32 + 0.5) / n as f32;
        let at = x * w / 100.0;
        for r in 0..HILLS {
            let d = r as f32 / (HILLS - 1) as f32;
            let a = at * 0.9 - t * 0.55 + d * 2.3;
            let wave = 0.62 * a.sin() + 0.26 * (at * 2.0 + t * 0.4 + d * 3.4).sin() + 0.12 * (at * 4.1 - t * 0.9 + d).sin();
            let y = 0.99 - 0.60 * d * rise - (0.10 + 0.17 * d) * (wave + 0.35) * rise;
            let v = 520.0 * rise * (1.0 - 0.80 * d) * (0.35 + 0.65 * smooth(wave * 0.6 + 0.5));
            let shift = if r % 2 == 0 { 0.0 } else { 0.5 / n as f32 };
            add_big(&mut plane, area, (x + shift) * area.0 as f32, y * area.1 as f32, v * if scale >= 1.5 { 1.0 } else { 0.62 });
        }
    }
    develop(&mut plane, area)
}

/// A record of dust, for music without a picture. `t` turns it.
pub fn record(side: f32, scale: f32, t: f32) -> Arc<RenderImage> {
    let n = ((side * scale) as usize).max(8);
    let area = (n, n);
    let mut plane = vec![0u16; n * n];
    let (mid, r) = (n as f32 / 2.0, n as f32 * 0.43);
    let mut seed = 0x51F1_5EED;
    for g in 0..22 {
        let at = if g < 4 { 0.10 + 0.055 * g as f32 } else { 0.38 + 0.62 * (g - 4) as f32 / 17.0 };
        let count = (at * r * TAU / (2.4 * scale)) as usize;
        for i in 0..count {
            let (seat, long) = (random(&mut seed), random(&mut seed));
            let turn = (i as f32 + 0.5 * seat) / count as f32 * TAU + t * 0.9;
            let shine = (2.0 * turn - 0.9).cos().max(0.0).powi(4);
            let v = if g < 4 { 210.0 } else { 70.0 + 400.0 * shine } * (0.45 + 0.75 * long);
            let (sin, cos) = turn.sin_cos();
            add_soft(&mut plane, area, mid + cos * at * r, mid + sin * at * r, v);
        }
    }
    develop(&mut plane, area)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_travels_from_the_middle_to_the_ends() {
        let mut t = Tide::default();
        t.hear(1.0);
        assert!(t.at(0.0) > 0.3 && t.at(400.0) == 0.0);
        (0..31).for_each(|_| t.hear(0.0));
        assert!(t.at(400.0) > t.at(0.0));
        (0..200).for_each(|_| t.hear(0.0));
        assert!((0..9).all(|i| t.at(i as f32 * 100.0) < 0.02));
    }

    #[test]
    fn a_quiet_sea_waits_for_the_music() {
        let mut t = Tide::default();
        assert!(t.drift());
        t.hear(0.5);
        assert!(!t.drift());
    }

    #[test]
    fn bars_of_one_size_share_a_picture() {
        let mut t = Tide::default();
        let (a, b) = (t.show(200.0, 48.0, 1.0, false).0, t.show(200.0, 48.0, 1.0, false).0);
        assert!(Arc::ptr_eq(&a, &b) && !Arc::ptr_eq(&a, &t.show(300.0, 48.0, 1.0, false).0));
        // Every picture is handed back once, so that none stays with the graphics card.
        let back: usize = (0..50).map(|_| {
            t.drift();
            t.show(200.0, 48.0, 1.0, false).1.len()
        }).sum();
        assert_eq!(back + t.drawn.len(), 52);
        assert!(t.drawn.len() <= 5);
    }

    #[test]
    fn a_bar_that_changes_its_height_stretches_the_picture() {
        let mut t = Tide::default();
        let a = t.show(200.0, 48.0, 1.0, false).0;
        assert!(Arc::ptr_eq(&a, &t.show(200.0, 53.0, 1.0, true).0));
        assert!(!Arc::ptr_eq(&a, &t.show(200.0, 53.0, 1.0, false).0));
    }

    #[test]
    fn any_sea_can_be_drawn() {
        let mut t = Tide::default();
        (0..60).for_each(|_| t.hear(1.0));
        for (h, high, light) in [(36.0, 0.3, 0.2), (96.0, 2.0, 2.0), (48.0, 2.0, 0.2)] {
            t.shape(high, light);
            t.show(400.0, h, 1.5, false);
        }
    }

    #[test]
    fn turning_is_as_good_as_a_sine() {
        let mut turn = Turn::new(0.62, 1.3, 0.07);
        for i in 0..1000 {
            assert!((turn.next() - 0.62 * (1.3 + 0.07 * i as f32).sin()).abs() < 1e-3);
        }
    }

    #[test]
    #[ignore = "measures time"]
    fn a_frame_is_cheap() {
        let mut tide = Tide::default();
        (0..200).for_each(|i| tide.hear((i as f32 * 0.3).sin().abs()));
        let time = |name, mut f: Box<dyn FnMut()>| {
            f();
            let t = std::time::Instant::now();
            (0..60).for_each(|_| f());
            println!("{name}: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 60.0);
        };
        let mut high = Tide::default();
        (0..200).for_each(|i| high.hear((i as f32 * 0.3).sin().abs()));
        time("bar 1920, 96 high", Box::new(move || drop(high.draw(1920.0, 96.0, 1.0))));
        time("bar 1920", Box::new(move || drop(tide.draw(1920.0, 40.0, 1.0))));
        time("head", Box::new(|| drop(head(170.0, 170.0, 1.0, 3.0))));
        time("hills", Box::new(|| drop(hills(640.0, 120.0, 1.0, 3.0))));
    }
}
