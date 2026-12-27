#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod day;
mod demo;
mod dust;
mod hub;
mod keep;
mod looks;
mod sea;
mod sys;
mod turns;
mod ui;

use gpui::*;
use hub::Hub;
use std::collections::HashMap;
use std::time::Duration;
use sys::desk::{self, Screen};
use ui::bar::Bar;
use ui::sheet;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::Graphics::Gdi::{RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;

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
        ["--names", ref rest @ ..] => return sys::find::collect(rest.contains(&"now")),
        ["--restore"] => {
            sys::doors::after(None);
            return desk::taskbar(true);
        }
        ["--stage", ..] => return run(move |cx| stage(&args[1..], cx)),
        ["--trial"] => {
            desk::TRIAL.store(true, std::sync::atomic::Ordering::SeqCst);
            sea::start();
            return run(bars);
        }
        [word @ ("--files" | "--tasks" | "--clean"), ..] => {
            let (word, rest) = (word.to_string(), args[1..].iter().filter(|a| *a != "--demo").cloned().collect::<Vec<_>>());
            if word == "--files" && rest.iter().any(|a| a == "--front") && app::files::hand_over(&rest) {
                return;
            }
            if !app::demo() {
                ui::paint_all(keep::Keep::load().look.colour);
            }
            if app::waves() {
                sea::start();
            }
            run(move |cx| app::main(&word, rest, cx));
            // Whatever is being deleted together is deleted together.
            return sys::sweep::finish();
        }
        _ => {}
    }
    // One bar is enough. Windows forgets the name when the program ends.
    let first = unsafe { CreateMutexW(None, false, desk::known_as()).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !first {
        return;
    }
    // Without someone to bring it back, the Windows taskbar stays where it is.
    if let Err(e) = desk::start_guard() {
        return eprintln!("The guard did not start: {e}");
    }
    sea::start();
    run(bars);
    keep::Keep::finish();
    desk::release_all();
    sys::doors::after(Some(std::process::id()));
    desk::taskbar(true);
}

/// Wakes the driver of the graphics card while GPUI still looks at the fonts. Otherwise one
/// waits for the other, and every window opens later.
fn warm() {
    // The waves have woken it already.
    if sea::there() {
        return;
    }
    use windows::Win32::Graphics::{Direct3D::*, Direct3D11::*};
    std::thread::spawn(|| {
        let mut device = None;
        unsafe { _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut device), None, None) };
        // Until then GPUI has one of its own, and the driver stays.
        std::thread::sleep(std::time::Duration::from_secs(2));
        drop(device);
    });
}

fn run(f: impl FnOnce(&mut App) + 'static) {
    warm();
    gpui_platform::application().with_assets(ui::icons::Icons).run(|cx: &mut App| {
        if let Err(e) = cx.text_system().add_fonts(INTER.iter().map(|f| (*f).into()).collect()) {
            eprintln!("Inter could not be loaded, using the system font: {e}");
        }
        f(cx);
    });
}

fn stage(args: &[String], cx: &mut App) {
    let hub = cx.new(|cx| Hub::new(true, 1.0, cx));
    let scene = ui::stage::Scene::read(args, &hub, cx);
    let (w, h) = hub.read(cx).screen;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-4000.), px(100.)), size(px(w), px(h))))),
        titlebar: Some(TitlebarOptions { title: Some("Groundswell stage".into()), appears_transparent: true, ..Default::default() }),
        focus: false,
        show: false,
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| cx.new(|cx| ui::stage::Stage::new(hub, scene, window, cx)));
    cx.spawn(async move |cx| {
        // Far away from every screen, so that nobody is disturbed.
        let window = window.await?;
        if let Some(at) = cx.update(|cx| sheet::settle(window, true, cx)) {
            sheet::unlisted(at);
            unsafe { _ = SetWindowPos(at, None, -9000, 100, w as i32 + 16, h as i32 + 8, SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER) };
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
    /// Counts how often the bars were made, so that one that comes late is not taken for a new one.
    turn: u32,
}

fn bars(cx: &mut App) {
    let screens = desk::screens();
    let Some(main) = screens.first() else { return cx.quit() };
    let hub = cx.new(|cx| Hub::new(false, main.scale, cx));
    sys::keys::start(hub.read(cx).sender());
    if !desk::TRIAL.load(std::sync::atomic::Ordering::SeqCst) {
        desk::watch_taskbar();
    }
    ui::switch::tend(&hub, cx);
    let all = cx.new(|_| Bars::default());
    arrange(&all, &hub, cx);
    // A film gets its screen for itself.
    let me = all.clone();
    let mut high = desk::HIGH.load(std::sync::atomic::Ordering::SeqCst);
    let mut editing = false;
    cx.observe(&hub, move |hub, cx| {
        if std::mem::replace(&mut editing, hub.read(cx).editing()) != editing {
            stand(&me, &hub, &[], cx);
        }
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
                back(&all, &hub, cx);
            });
        }
    })
    .detach();
}

/// Windows moves windows about when a screen goes to sleep or a game changes its size, and does
/// not always put them back.
fn back(all: &Entity<Bars>, hub: &Entity<Hub>, cx: &mut App) {
    if hub.read(cx).editing() {
        return;
    }
    let open = all.read(cx).open.clone();
    let places: Vec<_> = open.into_iter().filter_map(|(s, w)| Some((w.update(cx, |_, w, _| sheet::hwnd(w)).ok()??.0 as isize, s))).collect();
    let moved = places.iter().any(|(h, s)| desk::is_moved(*h, [s.all[0], s.top, s.all[2], s.all[3]]));
    desk::ours(places.into_iter().map(|p| p.0).collect());
    if moved {
        stand(all, hub, &[], cx);
    }
}

/// Gives every screen its bar, and follows when screens come and go.
fn arrange(all: &Entity<Bars>, hub: &Entity<Hub>, cx: &mut App) {
    let screens = desk::screens();
    if screens.is_empty() || all.read(cx).screens == screens {
        return;
    }
    let same = |a: &Screen, b: &Screen| (a.monitor, a.all, a.scale, a.main) == (b.monitor, b.all, b.scale, b.main);
    let before = &all.read(cx).screens;
    if before.len() == screens.len() && before.iter().zip(&screens).all(|(a, b)| same(a, b)) {
        // Only the height is another one, so the bars stay and stretch.
        let moved = all.update(cx, |a, _| {
            a.screens = screens;
            let mut moved = vec![];
            for (s, _) in &mut a.open {
                if let Some(new) = a.screens.iter().find(|n| n.monitor == s.monitor && *n != s) {
                    *s = *new;
                    moved.push(s.monitor);
                }
            }
            moved
        });
        return stand(all, hub, &moved, cx);
    }
    if let Some(s) = screens.first().filter(|s| all.read(cx).screens.first().is_some_and(|b| b.scale != s.scale)) {
        hub.update(cx, |h, cx| h.rescale(s.scale, cx));
    }
    sheet::close(hub, cx);
    desk::release_all();
    let turn = all.read(cx).turn + 1;
    for (_, old) in all.update(cx, |a, _| {
        a.turn = turn;
        a.screens = screens.clone();
        a.hidden.clear();
        std::mem::take(&mut a.open)
    }) {
        _ = old.update(cx, |_, window, _| window.remove_window());
    }
    for s in screens {
        let (w, h) = (s.all[2] - s.all[0], s.all[3] - s.top);
        let (hub, bar_hub) = (hub.clone(), hub.clone());
        let opened = cx.open_window(sheet::options(w as f32 / s.scale, h as f32 / s.scale, false), move |window, cx| {
            sheet::strip(window, false);
            cx.new(|cx| Bar::new(bar_hub, s, cx))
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
                    // Its height may have changed while the window was on its way.
                    let now = a.screens.iter().find(|n| a.turn == turn && same(n, &s)).copied();
                    a.open.extend(now.map(|s| (s, window)));
                    now
                });
                sheet::settle(window, wanted.is_some(), cx).zip(wanted)
            });
            if let Some((at, now)) = at {
                sheet::place(at, now.all[0], now.top, w, now.all[3] - now.top, false);
                sea::again();
                desk::reserve(at.0 as isize, &now);
                // Windows' own bar leaves once ours is there.
                desk::taskbar(false);
                cx.update(|cx| back(&all, &hub, cx));
                if now != s {
                    _ = window.update(cx, |bar, _, cx| bar.refit(now, cx));
                }
            }
        })
        .detach();
    }
}

/// Puts the bars where they belong now. An edited bar gets a window as high as the highest
/// bar, so that from then on it only has to be drawn anew while a hand changes its height.
/// The bars in `moved` also ask for their new room on the screen.
fn stand(all: &Entity<Bars>, hub: &Entity<Hub>, moved: &[isize], cx: &mut App) {
    let editing = hub.read(cx).editing();
    let mut places = vec![];
    for (s, window) in all.read(cx).open.clone() {
        let top = if editing { s.top.min(s.all[3] - (ui::look::LIFT * s.scale) as i32) } else { s.top };
        let at = window.update(cx, |bar, window, cx| {
            bar.refit(s, cx);
            sheet::hwnd(window)
        });
        places.extend(at.ok().flatten().map(|h| (h, s, top)));
    }
    let moved = moved.to_vec();
    // Moving a window makes GPUI ask for the app again, so that waits until it is free.
    cx.spawn(async move |_| {
        for (h, s, top) in places {
            unsafe {
                _ = SetWindowPos(HWND(h.0), None, s.all[0], top, s.all[2] - s.all[0], s.all[3] - top, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
                // Drawn right away, so that the bar is not seen in its old place within the new window.
                _ = RedrawWindow(Some(HWND(h.0)), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
            }
            sea::again();
            if moved.contains(&s.monitor) {
                desk::reserve(h.0 as isize, &s);
            }
        }
    })
    .detach();
}

fn veil(all: &Entity<Bars>, hub: &Entity<Hub>, cx: &mut App) {
    let (full, revealed) = (hub.read(cx).desktop.full.clone(), hub.read(cx).revealed);
    for (s, window) in all.read(cx).open.clone() {
        let hide = revealed && s.main || full.contains(&s.monitor);
        if all.update(cx, |a, _| a.hidden.insert(s.monitor, hide)).unwrap_or(false) != hide {
            // Nothing stands above a bar that is not there.
            if hide && hub.read(cx).open.as_ref().is_some_and(|o| o.monitor == s.monitor && matches!(o.panel, hub::Panel::Peek(_) | hub::Panel::Song)) {
                sheet::close(hub, cx);
            }
            _ = window.update(cx, |_, window, _| {
                if let Some(h) = sheet::hwnd(window) {
                    unsafe { _ = ShowWindowAsync(HWND(h.0), if hide { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
                    sea::again();
                }
            });
        }
    }
}
