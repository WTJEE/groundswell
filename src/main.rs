#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod day;
mod demo;
mod dust;
mod hub;
mod keep;
mod sys;
mod ui;

use gpui::*;
use hub::Hub;
use std::collections::HashMap;
use std::time::Duration;
use sys::desk::{self, Screen};
use ui::bar::Bar;
use ui::sheet;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// Static weights cut from Inter (SIL Open Font License).
const INTER: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--guard", pid] => return pid.parse().map(desk::guard).unwrap_or(()),
        ["--restore"] => return desk::taskbar(true),
        ["--stage", ..] => return run(move |cx| stage(args.get(1).map_or("", String::as_str), cx)),
        ["--trial"] => {
            desk::TRIAL.store(true, std::sync::atomic::Ordering::SeqCst);
            return run(bars);
        }
        [word @ ("--files" | "--tasks" | "--clean"), ..] => {
            let (word, rest) = (word.to_string(), args[1..].iter().filter(|a| *a != "--demo").cloned().collect());
            return run(move |cx| app::main(&word, rest, cx));
        }
        _ => {}
    }
    // One bar is enough. Windows forgets the name when the program ends.
    // Tests with a home of their own do not count.
    let name = if std::env::var_os("GROUNDSWELL_HOME").is_some() { w!("Local\\GroundswellTest") } else { w!("Local\\GroundswellBar") };
    let first = unsafe { CreateMutexW(None, false, name).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !first {
        return;
    }
    // Without someone to bring it back, the Windows taskbar stays where it is.
    if let Err(e) = desk::start_guard() {
        return eprintln!("The guard did not start: {e}");
    }
    run(bars);
    desk::release_all();
    desk::taskbar(true);
}

fn run(f: impl FnOnce(&mut App) + 'static) {
    gpui_platform::application().with_assets(ui::icons::Icons).run(|cx: &mut App| {
        if let Err(e) = cx.text_system().add_fonts(INTER.iter().map(|f| (*f).into()).collect()) {
            eprintln!("Inter could not be loaded, using the system font: {e}");
        }
        f(cx);
    });
}

fn stage(show: &str, cx: &mut App) {
    let hub = cx.new(|cx| Hub::new(true, 1.0, cx));
    let show = show.to_string();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-4000.), px(100.)), size(px(1920.), px(1080.))))),
        titlebar: Some(TitlebarOptions { title: Some("Groundswell stage".into()), appears_transparent: true, ..Default::default() }),
        focus: false,
        show: false,
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| cx.new(|cx| ui::stage::Stage::new(hub, &show, window, cx)));
    cx.spawn(async move |cx| {
        // Far away from every screen, so that nobody is disturbed.
        let window = window.await?;
        if let Some(h) = cx.update(|cx| sheet::settle(window, true, cx)) {
            unsafe { _ = SetWindowPos(h, None, -9000, 100, 1936, 1088, SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER) };
        }
        anyhow::Ok(())
    })
    .detach();
    cx.on_window_closed(|cx, _| cx.quit()).detach();
}

/// The bars on all screens, and what they were made for.
#[derive(Default)]
struct Bars {
    screens: Vec<Screen>,
    open: Vec<(Screen, WindowHandle<Bar>)>,
    hidden: HashMap<isize, bool>,
}

fn bars(cx: &mut App) {
    let screens = desk::screens();
    let Some(main) = screens.first() else { return cx.quit() };
    let hub = cx.new(|cx| Hub::new(false, main.scale, cx));
    if !desk::TRIAL.load(std::sync::atomic::Ordering::SeqCst) {
        sys::keys::start(hub.read(cx).sender());
    }
    let all = cx.new(|_| Bars::default());
    arrange(&all, &hub, cx);
    // A film gets its screen for itself.
    let me = all.clone();
    let mut high = desk::HIGH.load(std::sync::atomic::Ordering::SeqCst);
    cx.observe(&hub, move |hub, cx| {
        if std::mem::replace(&mut high, desk::HIGH.load(std::sync::atomic::Ordering::SeqCst)) != high {
            arrange(&me, &hub, cx);
        }
        veil(&me, &hub, cx);
    })
    .detach();
    cx.spawn(async move |cx| {
        for i in 1u64.. {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            if i % 6 == 0 {
                desk::keep_room();
            }
            cx.update(|cx| {
                arrange(&all, &hub, cx);
                if !hub.read(cx).revealed {
                    desk::keep_away();
                }
            });
        }
    })
    .detach();
}

/// Gives every screen its bar, and follows when screens come and go.
fn arrange(all: &Entity<Bars>, hub: &Entity<Hub>, cx: &mut App) {
    let screens = desk::screens();
    if screens.is_empty() || all.read(cx).screens == screens {
        return;
    }
    // Who tries another size wants to go on trying.
    let looking = hub.read(cx).open.clone().filter(|o| o.panel == hub::Panel::Look);
    sheet::close(hub, cx);
    desk::release_all();
    if let Some(o) = looking {
        let hub = hub.clone();
        cx.defer(move |cx| ui::toggle(&hub, o.panel, o.x, o.monitor, cx));
    }
    for (_, old) in all.update(cx, |a, _| {
        a.screens = screens.clone();
        a.hidden.clear();
        std::mem::take(&mut a.open)
    }) {
        _ = old.update(cx, |_, window, _| window.remove_window());
    }
    for s in screens {
        let (w, h) = (s.all[2] - s.all[0], s.all[3] - s.top);
        let hub = hub.clone();
        let opened = cx.open_window(sheet::options(w as f32 / s.scale, h as f32 / s.scale, false), move |window, cx| {
            sheet::strip(window, false);
            cx.new(|cx| Bar::new(hub, s, cx))
        });
        let all = all.clone();
        cx.spawn(async move |cx| {
            let window = match opened.await {
                Ok(w) => w,
                Err(e) => {
                    // Better no bar of ours than no bar at all.
                    eprintln!("No bar on this screen: {e}");
                    desk::taskbar(true);
                    return cx.update(|cx| cx.quit());
                }
            };
            let at = cx.update(|cx| {
                let wanted = all.update(cx, |a, _| {
                    let wanted = a.screens.contains(&s);
                    if wanted {
                        a.open.push((s, window));
                    }
                    wanted
                });
                sheet::settle(window, wanted, cx)
            });
            if let Some(at) = at {
                sheet::place(at, s.all[0], s.top, w, h, false);
                desk::reserve(at.0 as isize, &s);
                // Windows' own bar leaves once ours is there.
                desk::taskbar(false);
            }
        })
        .detach();
    }
}

fn veil(all: &Entity<Bars>, hub: &Entity<Hub>, cx: &mut App) {
    let (full, revealed) = (hub.read(cx).desktop.full.clone(), hub.read(cx).revealed);
    for (s, window) in all.read(cx).open.clone() {
        let hide = revealed && s.main || full.contains(&s.monitor);
        if all.update(cx, |a, _| a.hidden.insert(s.monitor, hide)).unwrap_or(false) != hide {
            _ = window.update(cx, |_, window, _| {
                if let Some(h) = sheet::hwnd(window) {
                    unsafe { _ = ShowWindowAsync(HWND(h.0), if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
                }
            });
        }
    }
}
