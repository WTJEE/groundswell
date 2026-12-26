//! How busy the computer was during the last minute.

use super::feed::{LONG, Line};
use super::list::percent;
use super::*;
use crate::sys::disk::bytes;

/// Between the cards.
const GAP: f32 = 12.0;

fn speed(v: f32) -> String {
    if v < 1000. { "0 KB/s".into() } else { format!("{}/s", bytes(v as u64)) }
}

/// Name on the left, the number that matters on the right.
fn top(symbol: &str, name: &'static str, about: String, now: String) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(9.))
        .child(icon(symbol, 17., blue()))
        .child(div().font_weight(FontWeight::SEMIBOLD).flex_none().child(name))
        .child(note(about).flex_1().min_w_0().truncate().text_color(ink(FAINT)))
        .child(div().flex_none().text_size(pt(18.)).font_weight(FontWeight::SEMIBOLD).child(now))
}

fn below(text: String) -> Div {
    note(text).flex_none().whitespace_nowrap().truncate()
}

fn one(symbol: &str, name: &'static str, about: String, now: String, lines: Vec<(&Line, f32, Hsla)>, numbers: String) -> Div {
    let curves = lines.into_iter().map(|(l, most, colour)| curve(l.values(), most, LONG, colour, true, 1.5).absolute().inset_0()).collect::<Vec<_>>();
    card().min_w_0().h(px(152.)).p(px(14.)).flex().flex_col().gap(px(10.)).child(top(symbol, name, about, now)).child(div().relative().flex_1().min_h_0().children(curves)).child(below(numbers))
}

/// Something to measure against that does not change with every breath: 1, 2 or 5 and noughts.
fn scale(most: f32) -> f32 {
    let (mut v, steps) = (100e3f32, [2., 2.5, 2.]);
    for i in 0.. {
        if v >= most {
            break;
        }
        v *= steps[i % 3];
    }
    v
}

impl Tasks {
    pub fn performance(&self, _: &mut Cx) -> impl IntoElement + use<> {
        let (l, p) = (&self.load, &self.past);
        let whole = l.memory_all.max(1);
        let cores = p.cores.iter().map(|c| div().rounded(px(6.)).bg(ink(0.035)).overflow_hidden().h_full().child(curve(c.values(), 1., LONG, blue().opacity(0.8), true, 1.).size_full())).collect::<Vec<_>>();
        let n = cores.len();
        let columns = if n > 32 { 12 } else if n > 16 { 8 } else if n > 12 { 6 } else { 4 };
        let processor = card()
            .flex_none()
            .h(px(212.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(top("chip", "Processor", self.processor.clone(), percent(l.cpu)))
            .child(div().flex_1().min_h_0().flex().gap(px(16.)).child(div().flex_1().min_w_0().child(curve(p.cpu.values(), 1., LONG, blue(), true, 1.6).size_full())).child(div().w(relative(0.44)).grid().grid_cols(columns).gap(px(5.)).children(cores)))
            .child(div().flex().gap(px(16.)).child(below(format!("{} processes  ·  {} threads  ·  {} handles", l.processes, crate::sys::disk::count(l.threads as u64), crate::sys::disk::count(l.handles as u64))).flex_1()).child(below(format!("{n} logical cores")).w(relative(0.44))));
        let mut cards = vec![one(
            "memory",
            "Memory",
            String::new(),
            percent(l.memory as f32 / whole as f32),
            vec![(&p.memory, 1., blue())],
            format!("{} of {}  ·  {} kept ready for files", bytes(l.memory), bytes(whole), bytes(l.cached)),
        )
        .into_any_element()];
        if let Some((busy, memory)) = l.gpu {
            cards.push(one("cable", "Graphics card", String::new(), percent(busy), vec![(&p.gpu, 1., blue())], format!("{} of its memory in use", bytes(memory))).into_any_element());
        }
        for d in &l.disks {
            let line = p.disks.get(&d.name).cloned().unwrap_or_default();
            cards.push(one("drive", "Disk", d.name.clone(), percent(d.busy), vec![(&line, 1., blue())], format!("Reads {}  ·  writes {}", speed(d.read), speed(d.write))).into_any_element());
        }
        if let Some((name, down, up)) = &l.net {
            let most = scale(p.down.most().max(p.up.most()));
            cards.push(one("globe", "Network", name.clone(), speed(down + up), vec![(&p.up, most, ink(0.45)), (&p.down, most, blue())], format!("Receives {}  ·  sends {}  ·  the top is {}", speed(*down), speed(*up), speed(most))).into_any_element());
        }
        let body = if self.ready {
            div().w_full().flex().flex_col().gap(px(GAP)).child(processor).child(div().grid().grid_cols(2).gap(px(GAP)).children(cards)).child(note("The last 60 seconds. Counted only while this window can be seen.").pt(px(2.)).text_color(ink(FAINT)))
        } else {
            div().pt(px(120.)).flex().justify_center().child(note("Measuring"))
        };
        div().relative().flex_1().min_h_0().child(div().id("load").size_full().track_scroll(&self.load_scroll).overflow_y_scroll().px(px(PAD)).pb(px(PAD)).child(body)).child(scroller(&self.load_scroll, &self.held).right(px(3.)))
    }
}

#[cfg(test)]
mod tests {
    use super::scale;

    #[test]
    fn the_scale_has_round_steps() {
        let of = [0., 150e3, 400e3, 900e3, 1.5e6, 90e6].map(|v| (scale(v) / 1e3).round());
        assert_eq!(of, [100., 200., 500., 1000., 2000., 100_000.]);
    }
}
