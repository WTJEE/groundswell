//! The first page: groups of things that can go.

use super::*;
use crate::sys::safe;
use crate::sys::sweep::{self, Counts, Done, Group, Kind, State};
use crate::sys::{bin, space::Stop};
use std::collections::HashSet;

#[derive(Default)]
pub struct Sweep {
    pub groups: Vec<Group>,
    pub counts: Counts,
    pub ticks: Vec<bool>,
    pub open: HashSet<usize>,
    /// Set while the folders are looked at.
    pub looking: Option<Stop>,
    /// Set while something is deleted.
    pub cleaning: Option<(Arc<Done>, Stop)>,
    pub result: Option<Outcome>,
    pub scroll: ScrollHandle,
}

/// What became of the last cleaning.
#[derive(Default)]
pub struct Outcome {
    pub freed: u64,
    pub files: u64,
    pub notes: Vec<String>,
}

impl Sweep {
    pub fn stop(&self) {
        self.looking.iter().chain(self.cleaning.iter().map(|c| &c.1)).for_each(|s| s.store(true, Relaxed));
    }

    /// How much would go, without what has to stay now.
    pub fn size(&self, i: usize) -> u64 {
        self.counts.get(i).map_or(0, |c| c.iter().filter(|c| matches!(c.state(), State::Ready | State::Looking)).map(|c| c.size()).sum())
    }

    fn files(&self, i: usize) -> u64 {
        self.counts.get(i).map_or(0, |c| c.iter().filter(|c| c.state() == State::Ready).map(|c| c.files()).sum())
    }

    fn chosen(&self) -> Vec<usize> {
        (0..self.groups.len()).filter(|i| self.ticks[*i] && self.groups[*i].kind == Kind::Files && self.size(*i) > 0).collect()
    }

    /// The parts of a group that were looked at to the end and can go.
    fn ready(&self, i: usize) -> impl Iterator<Item = (usize, usize)> {
        self.counts.get(i).into_iter().flat_map(|c| c.iter().enumerate()).filter(|(_, c)| c.state() == State::Ready && c.size() > 0).map(move |(p, _)| (i, p))
    }
}

/// The reasons in whole sentences.
fn notes(done: &Done) -> Vec<String> {
    let mut out = vec![];
    if let Ok(b) = done.busy.lock()
        && !b.is_empty()
    {
        out.push(format!("{} {} running, so {} files stayed.", b.join(", "), if b.len() == 1 { "is" } else { "are" }, if b.len() == 1 { "its" } else { "their" }));
    }
    if let Ok(s) = done.stayed.lock() {
        let all: u64 = s.values().sum();
        if all > 0 {
            let why: Vec<String> = s.iter().map(|(w, n)| format!("{} {}", count(*n), if *n == 1 { w.text().replace("need ", "needs ").replace("lead ", "leads ").replace("lie ", "lies ").replace("are ", "is ").replace("have ", "has ") } else { w.text() })).collect();
            out.push(format!("{} stayed: {}.", files(all), why.join(", ")));
        }
    }
    out
}

impl Clean {
    pub fn look(&mut self, cx: &mut Cx) {
        if self.demo || self.sweep.looking.is_some() || self.sweep.cleaning.is_some() {
            return;
        }
        let stop: Stop = Arc::default();
        self.sweep.looking = Some(stop.clone());
        let old: Vec<(&str, bool)> = self.sweep.groups.iter().zip(&self.sweep.ticks).map(|(g, t)| (g.id, *t)).collect();
        cx.notify();
        let groups = work("groups", sweep::groups);
        cx.spawn(async move |this, cx| {
            let Ok(groups) = groups.recv().await else { return };
            let counts = sweep::counts(&groups);
            let ready = this.update(cx, |this, cx| {
                // Whoever chose something chose it for the next time, too.
                this.sweep.ticks = groups.iter().map(|g| old.iter().find(|o| o.0 == g.id).map_or(g.ticked, |o| o.1)).collect();
                (this.sweep.groups, this.sweep.counts) = (groups.clone(), counts.clone());
                cx.notify();
            });
            if ready.is_err() {
                return;
            }
            let done = work("look", move || sweep::look(&groups, &counts, &stop));
            while done.try_recv().is_err_and(|e| e.is_empty()) {
                cx.background_executor().timer(BEAT).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
            _ = this.update(cx, |this, cx| {
                this.sweep.looking = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn clean(&mut self, which: Vec<(usize, usize)>, cx: &mut Cx) {
        self.ask = None;
        if self.demo || self.sweep.cleaning.is_some() || self.sweep.looking.is_some() {
            return cx.notify();
        }
        let (done, stop): (Arc<Done>, Stop) = Default::default();
        self.sweep.cleaning = Some((done.clone(), stop.clone()));
        self.sweep.result = None;
        cx.notify();
        let groups = self.sweep.groups.clone();
        let all = done.clone();
        let over = work("clean", move || {
            sweep::clean(&groups, &which, &all, &stop);
            None
        });
        self.wait(over, done, cx);
    }

    /// Shows how far it is until it is over, and then what became of it.
    /// If the bin has got fuller than what was agreed to, it asks again.
    fn wait(&mut self, over: async_channel::Receiver<Option<(u64, u64)>>, done: Arc<Done>, cx: &mut Cx) {
        cx.spawn(async move |this, cx| {
            let fuller = loop {
                match over.try_recv() {
                    Ok(f) => break f,
                    Err(e) if !e.is_empty() => break None,
                    _ => {}
                }
                cx.background_executor().timer(BEAT).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            };
            _ = this.update(cx, |this, cx| {
                this.sweep.cleaning = None;
                if let Some((size, n)) = fuller {
                    this.ask = Some(Ask::Bin(size, n, true));
                    return cx.notify();
                }
                this.sweep.result = Some(Outcome { freed: done.freed.load(Relaxed), files: done.files.load(Relaxed), notes: notes(&done) });
                this.sweep.scroll.set_offset(point(px(0.), px(0.)));
                this.look_at_drives(cx);
                this.look(cx);
            });
        })
        .detach();
    }

    pub fn empty_bin(&mut self, cx: &mut Cx) {
        let Some(Ask::Bin(size, n, _)) = self.ask.take() else { return };
        if self.demo || self.sweep.cleaning.is_some() {
            return cx.notify();
        }
        // The bin for tests is a folder like the others.
        if safe::only().is_some() {
            let bin = self.sweep.groups.iter().position(|g| g.kind == Kind::Bin);
            return self.clean(bin.into_iter().flat_map(|i| self.sweep.ready(i)).collect(), cx);
        }
        let (done, stop): (Arc<Done>, Stop) = Default::default();
        self.sweep.cleaning = Some((done.clone(), stop));
        self.sweep.result = None;
        cx.notify();
        let all = done.clone();
        let over = work("bin", move || {
            let _held = sweep::at_work();
            let now = bin::holds();
            if now.0 > size || now.1 > n {
                return Some(now);
            }
            match bin::empty() {
                Ok(()) => {
                    // What is left in it did not go.
                    let left = bin::holds();
                    all.freed.store(now.0.saturating_sub(left.0), Relaxed);
                    all.files.store(now.1.saturating_sub(left.1), Relaxed);
                }
                Err(why) => {
                    if let Ok(mut s) = all.stayed.lock() {
                        s.insert(why, now.1.max(1));
                    }
                }
            }
            None
        });
        self.wait(over, done, cx);
    }

    /// Asks about what is in the bin now, not about what was in it a while ago.
    fn ask_bin(&mut self, size: u64, n: u64, cx: &mut Cx) {
        if self.demo || safe::only().is_some() {
            self.ask = Some(Ask::Bin(size, n, false));
            return cx.notify();
        }
        let holds = work("bin", bin::holds);
        cx.spawn(async move |this, cx| {
            let Ok((size, n)) = holds.recv().await else { return };
            _ = this.update(cx, |this, cx| {
                if this.page == 0 && this.ask.is_none() && this.sweep.cleaning.is_none() {
                    if n > 0 {
                        this.ask = Some(Ask::Bin(size, n, false));
                    } else {
                        this.look(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn sweeping(&mut self, cx: &mut Cx) -> AnyElement {
        let base = div().flex_1().min_h_0().flex().flex_col().gap(px(14.)).child(self.drive_cards(cx));
        if self.sweep.groups.is_empty() {
            if self.sweep.looking.is_some() {
                return base.into_any_element();
            }
            let go = chip("look", "Look for things to clean", true).h(px(36.)).px(px(18.)).on_click(cx.listener(|this, _, _, cx| this.look(cx)));
            return base.child(Self::hello("broom", "Make some room", "Looking changes nothing. You see everything that could go, with its size, and choose. Only then something is deleted.", go.into_any_element())).into_any_element();
        }
        let rows = (0..self.sweep.groups.len()).map(|i| self.group(i, cx)).collect::<Vec<_>>();
        let result = self.sweep.result.as_ref().map(|r| {
            let first = if r.files == 0 { "Nothing was deleted.".into() } else { format!("{} gone.", files(r.files)) };
            let lines = [first].into_iter().chain(r.notes.iter().cloned()).map(note).collect::<Vec<_>>();
            div()
                .flex_none()
                .mb(px(6.))
                .p(px(14.))
                .flex()
                .items_start()
                .gap(px(12.))
                .rounded(px(CORNER))
                .bg(blue().opacity(0.13))
                .child(icon("check", 20., blue()))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().text_size(pt(15.)).font_weight(FontWeight::SEMIBOLD).child(format!("{} freed", bytes(r.freed)))).children(lines))
                .child(button("ok", "close", 28.).on_click(cx.listener(|this, _, _, cx| {
                    this.sweep.result = None;
                    cx.notify();
                })))
        });
        let list = div().id("groups").size_full().track_scroll(&self.sweep.scroll).overflow_y_scroll().pr(px(10.)).pb(px(10.)).flex().flex_col().gap(px(4.)).children(result).children(rows);
        base.child(div().relative().flex_1().min_h_0().mx(px(PAD)).child(list).child(scroller(&self.sweep.scroll, &self.held))).child(self.sweep_foot(cx)).into_any_element()
    }

    fn sweep_foot(&self, cx: &mut Cx) -> Div {
        let s = &self.sweep;
        let words = |big: String, small: &'static str| div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(big)).child(note(small).truncate());
        let stop = |label: &'static str| {
            chip("stop", label, false).on_click(cx.listener(|this, _, _, cx| {
                this.sweep.stop();
                cx.notify();
            }))
        };
        if let Some((done, stopped)) = &s.cleaning {
            let small = if stopped.load(Relaxed) { "Stopping" } else { "Deleting. What is in use stays." };
            return Self::foot().child(words(format!("{} freed", bytes(done.freed.load(Relaxed))), small)).child(stop("Stop"));
        }
        if let Some(stopped) = &s.looking {
            let all: u64 = (0..s.groups.len()).filter(|i| s.groups[*i].kind == Kind::Files).map(|i| s.size(i)).sum();
            return Self::foot().child(words(format!("{} found so far", bytes(all)), if stopped.load(Relaxed) { "Stopping" } else { "Looking. Nothing is changed." })).child(stop("Stop"));
        }
        let chosen = s.chosen();
        let size: u64 = chosen.iter().map(|i| s.size(*i)).sum();
        let again = chip("again", "Look again", false).on_click(cx.listener(|this, _, _, cx| this.look(cx)));
        let big = if chosen.is_empty() { "Nothing chosen".into() } else { format!("{} in {}", bytes(size), if chosen.len() == 1 { "one group".into() } else { format!("{} groups", chosen.len()) }) };
        let go = if chosen.is_empty() {
            dull("Clean").into_any_element()
        } else {
            chip("clean", format!("Clean {}", bytes(size)), true)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let parts = chosen.iter().flat_map(|i| this.sweep.ready(*i)).collect();
                    this.ask = Some(Ask::Groups(parts, size));
                    cx.notify();
                }))
                .into_any_element()
        };
        Self::foot().child(words(big, "You are asked once more before anything is deleted.")).child(again).child(go)
    }

    fn group(&self, i: usize, cx: &mut Cx) -> AnyElement {
        let s = &self.sweep;
        let (g, size, open) = (&s.groups[i], s.size(i), s.open.contains(&i));
        let states: Vec<State> = s.counts[i].iter().map(|c| c.state()).collect();
        let looking = states.iter().any(|s| matches!(s, State::Waiting | State::Looking));
        let denied = size == 0 && states.contains(&State::Denied);
        let idle = s.looking.is_none() && s.cleaning.is_none();
        let used: u64 = s.counts[i].iter().map(|c| c.used()).sum();
        let cut = states.contains(&State::Cut);
        let busy: Vec<&str> = g.parts.iter().zip(&states).filter(|(_, s)| **s == State::Busy).map(|(p, _)| p.name.as_str()).collect();
        let able = g.kind == Kind::Files && size > 0;
        let aside = if denied {
            Some("Needs an administrator".to_string())
        } else if cut {
            Some("Not looked at to the end".to_string())
        } else if !busy.is_empty() && s.counts[i].iter().any(|c| c.state() == State::Busy && c.size() > 0) {
            Some(format!("{} running, stays", busy.join(", ")))
        } else if used > 0 {
            Some(format!("{} more in use", bytes(used)))
        } else {
            None
        };
        let left = if g.kind == Kind::Files { tick(s.ticks[i] && able, able) } else { div().size(px(20.)).flex_none() };
        let left = div().id(("tick", i)).flex_none().p(px(8.)).child(left).when(able, |d| {
            d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.sweep.ticks[i] = !this.sweep.ticks[i];
                cx.notify();
            }))
        });
        let action = match g.kind {
            Kind::Bin if size > 0 && idle => {
                let n = s.files(i);
                Some(chip(("empty", i), "Empty", false).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_bin(size, n, cx);
                })))
            }
            Kind::Shown => Some(chip(("settings", i), "Storage settings", false).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if !this.demo {
                    crate::app::launch("ms-settings:storagesense");
                }
            }))),
            _ => None,
        };
        let dim = size == 0 && !looking;
        let number = div().w(px(84.)).flex_none().text_right().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(ink(if dim { 0.36 } else { TEXT })).child(if denied || cut && dim { "Unknown".to_string() } else if dim { "Nothing".to_string() } else { bytes(size) });
        let line = div()
            .id(("group", i))
            .px(px(6.))
            .py(px(9.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(left)
            .child(icon(g.symbol, 19., if dim { ink(0.36) } else { blue() }))
            .child(div().flex_1().min_w_0().pl(px(6.)).child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(ink(if dim { SOFT } else { TEXT })).child(g.name)).child(note(g.place.as_ref().map_or_else(|| g.about.to_string(), |p| format!("{p}. Not the usual place, so look before you choose it."))).truncate().text_color(ink(if dim { 0.38 } else { SOFT }))))
            .children(aside.map(|a| note(a).flex_none().max_w(px(230.)).truncate().text_color(ink(FAINT))))
            .children(action)
            .child(number)
            .child(div().p(px(6.)).child(icon(if open { "down" } else { "right" }, 13., ink(FAINT))))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.sweep.open.remove(&i) {
                    this.sweep.open.insert(i);
                }
                cx.notify();
            }));
        let more = open.then(|| {
            let parts = g.parts.iter().zip(&*s.counts[i]).map(|(p, c)| {
                let says = match c.state() {
                    State::Waiting => String::new(),
                    State::Looking => "Looking".into(),
                    State::Busy if c.size() > 0 => format!("{}, but it is running", bytes(c.size())),
                    State::Denied => "Needs an administrator".into(),
                    State::Cut => "Not looked at to the end, stays".into(),
                    _ if c.size() == 0 && c.used() == 0 => "Nothing".into(),
                    _ if c.used() > 0 => format!("{}, and {} in use", bytes(c.size()), bytes(c.used())),
                    _ => format!("{} in {}", bytes(c.size()), files(c.files())),
                };
                div().flex().justify_between().gap(px(12.)).child(note(if g.parts.len() > 1 { p.name.clone() } else { "In all".into() }).truncate()).child(note(says).flex_none().text_color(ink(FAINT)))
            });
            let fade = Animation::new(Duration::from_millis(170)).with_easing(ease_out_quint());
            div().pl(px(83.)).pr(px(36.)).pb(px(12.)).flex().flex_col().gap(px(6.)).child(note(g.after).pb(px(3.)).text_color(ink(0.8))).children(parts.collect::<Vec<_>>()).with_animation(("more", i), fade, |d, t| d.opacity(t))
        });
        card().flex_none().bg(ink(0.035)).hover(|s| s.bg(ink(0.055))).child(line).children(more).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Done, notes};
    use crate::sys::safe::Why;

    #[test]
    fn what_stayed_is_said_in_words() {
        let d = Done::default();
        assert!(notes(&d).is_empty());
        d.stayed.lock().unwrap().extend([(Why::InUse, 1200), (Why::Denied, 1)]);
        d.busy.lock().unwrap().push("Firefox".into());
        assert_eq!(notes(&d), ["Firefox is running, so its files stayed.", "1,201 files stayed: 1,200 in use, 1 needs administrator rights."]);
    }
}
