//! Programs that start with Windows, each with a switch.

use super::*;
use crate::sys::boot::{self, Entry};
use feed::News;

const ROW: f32 = 58.0;

impl Tasks {
    fn turn(&mut self, i: usize, cx: &mut Cx) {
        let Some(e) = self.starts.as_mut().and_then(|s| s.get_mut(i)) else { return };
        let on = !e.on;
        self.said = None;
        if self.demo {
            e.on = on;
            return cx.notify();
        }
        let e = e.clone();
        self.feed.ask("switch", move || match boot::set(&e, on) {
            // The list tells what Windows thinks now.
            Ok(()) => Some(News::Starts(boot::list(), boot::admin())),
            Err(why) => Some(News::Said(format!("{} could not be switched. {why}", e.name), true)),
        });
    }

    fn start(&mut self, i: usize, e: Entry, cx: &mut Cx) -> Div {
        let able = !e.shared() || self.admin;
        let picture = self.picture(&e.path);
        let image = picture.map_or_else(|| div().size(px(26.)).flex_none().flex().items_center().justify_center().child(icon("file", 18., ink(0.3))).into_any_element(), |p| img(p).size(px(26.)).flex_none().into_any_element());
        let about = if e.missing { "The program is gone, so nothing starts".to_string() } else { format!("{}  ·  {}", e.from(), if e.path.is_empty() { &e.command } else { &e.path }) };
        let path = e.path.clone();
        let show = !e.missing && path.contains(":\\");
        div()
            .h(px(ROW))
            .flex_none()
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(13.))
            .rounded(px(10.))
            .group("start")
            .hover(|s| s.bg(ink(0.035)))
            .child(image)
            .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(ink(if e.on { TEXT } else { SOFT })).child(e.name.clone())).child(note(about).truncate().text_color(ink(FAINT))))
            .when(show, |d| {
                d.child(div().opacity(0.).group_hover("start", |s| s.opacity(1.)).child(button(("place", i), "folder", 30.).on_click(cx.listener(move |this, _, _, _| {
                    if !this.demo {
                        procs::reveal(&path);
                    }
                }))))
            })
            .when(!able, |d| d.child(div().flex_none().flex().items_center().gap(px(6.)).child(icon("shield", 14., ink(FAINT))).child(note("Needs an administrator").text_color(ink(FAINT)))))
            .child(switch(("switch", i), e.on, able).when(able, |d| d.on_click(cx.listener(move |this, _, _, cx| this.turn(i, cx)))))
    }

    pub fn starting(&mut self, cx: &mut Cx) -> Div {
        let base = div().flex_1().min_h_0().flex().flex_col();
        let Some(all) = self.starts.clone() else {
            return base.items_center().justify_center().child(note("Looking at what starts with Windows"));
        };
        let typed = self.search.read(cx).text().trim().to_string();
        let on = all.iter().filter(|e| e.on).count();
        let said = self.said.clone().filter(|s| s.1);
        let head = div()
            .flex_none()
            .px(px(PAD + 14.))
            .pb(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(match said {
                Some((text, _)) => note(text).flex_1().text_color(ember()),
                None => note(format!("{on} of {} start with Windows. The switches are the same as in Windows' Task Manager.", all.len())).flex_1(),
            })
            .child(chip("settings", "More in Settings", false).on_click(cx.listener(|this, _, _, _| {
                if !this.demo {
                    crate::app::launch("ms-settings:startupapps");
                }
            })));
        let shown: Vec<(usize, Entry)> = all.into_iter().enumerate().filter(|(_, e)| typed.is_empty() || crate::sys::files::rank(&e.name, &typed).is_some_and(|r| r < 3)).collect();
        if shown.is_empty() {
            return base.child(head).child(div().flex_1().flex().items_center().justify_center().child(note(if typed.is_empty() { "Nothing starts with Windows" } else { "Nothing that starts is called that" })));
        }
        let rows = shown.into_iter().map(|(i, e)| self.start(i, e, cx)).collect::<Vec<_>>();
        base.child(head).child(div().relative().flex_1().min_h_0().mx(px(PAD)).child(div().id("starts").size_full().track_scroll(&self.starts_scroll).overflow_y_scroll().pr(px(10.)).pb(px(PAD)).flex().flex_col().gap(px(2.)).children(rows)).child(scroller(&self.starts_scroll, &self.held)))
    }
}
