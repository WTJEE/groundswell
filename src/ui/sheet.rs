//! Panels above the bar: where they open, how they look, and when they close.

use super::*;
use crate::hub::{Hub, Open, Panel};
use crate::sys::desk;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Room around a panel for its shadow.
pub const MARGIN: f32 = 26.0;
/// Between a panel and the bar, and between a panel and the edge of the screen.
const GAP: f32 = 10.0;

pub fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

unsafe extern "system" fn bare(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, focus: usize) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE if focus == 0 => LRESULT(MA_NOACTIVATE as isize),
        desk::PRETEND if desk::looking_only() => {
            desk::pretend(w.0 as i32, l.0 as i32);
            LRESULT(0)
        }
        // What happens when our windows hang can be tried, too.
        desk::HANG if desk::looking_only() => {
            std::thread::sleep(Duration::from_millis(w.0 as u64));
            LRESULT(0)
        }
        // Windows notices that the real pointer is somewhere else.
        WM_MOUSELEAVE if w.0 != desk::PRETEND as usize && desk::pretends() => LRESULT(0),
        // The whole window is ours to draw on.
        WM_NCCALCSIZE if w.0 != 0 => LRESULT(0),
        _ => unsafe { DefSubclassProc(h, m, w, l) },
    }
}

/// Takes away the frame Windows gives to every window. Without `focus` the window can be
/// clicked and leaves the keyboard to the program in use.
pub fn strip(window: &Window, focus: bool) {
    let Some(h) = hwnd(window) else { return };
    unsafe {
        if !focus {
            SetWindowLongW(h, GWL_EXSTYLE, GetWindowLongW(h, GWL_EXSTYLE) | WS_EX_NOACTIVATE.0 as i32);
        }
        SetWindowLongW(h, GWL_STYLE, (WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN).0 as i32);
        _ = SetWindowSubclass(h, Some(bare), 1, focus as usize);
    }
}

pub fn options(w: f32, h: f32, focus: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(w), px(h))))),
        titlebar: None,
        focus,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        inactive_frame_interval: None,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("Groundswell".into()),
        ..Default::default()
    }
}

/// Moves a window to its place in pixels of the screen and shows it.
pub fn place(h: HWND, x: i32, y: i32, w: i32, high: i32, focus: bool) {
    unsafe {
        let how = SWP_SHOWWINDOW | SWP_FRAMECHANGED | if focus { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOACTIVATE };
        _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, high, how);
        // On the way to a screen with another scaling Windows scales it once more. Now that it
        // is there, it keeps its size.
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && (r.left, r.top, r.right - r.left, r.bottom - r.top) != (x, y, w, high) {
            _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, high, how);
        }
        if focus {
            crate::sys::apps::show(h.0 as isize);
        }
    }
}

pub fn view(hub: &Entity<Hub>, panel: &Panel, window: &mut Window, cx: &mut App) -> AnyView {
    let hub = hub.clone();
    match panel.clone() {
        Panel::Start => cx.new(|cx| start::Start::new(hub, window, cx)).into(),
        Panel::Quick => cx.new(|cx| quick::Quick::new(hub, window, cx)).into(),
        Panel::Day => cx.new(|cx| day::Day::new(hub, window, cx)).into(),
        Panel::Look => cx.new(|cx| look::Looks::new(hub, window, cx)).into(),
        Panel::Shots => cx.new(|cx| shots::Album::new(hub, window, cx)).into(),
        Panel::Song => cx.new(|cx| song::Player::new(hub, true, cx)).into(),
        Panel::Menu(target) => cx.new(|cx| menu::Menu::new(hub, target, window, cx)).into(),
        Panel::Peek(id) => cx.new(|cx| peek::Peek::new(hub, id, window, cx)).into(),
    }
}

pub fn measure(hub: &Hub, panel: &Panel) -> (f32, f32) {
    let grown = |(w, h): (f32, f32)| (w * hub.zoom(panel), h * hub.zoom(panel));
    match panel {
        Panel::Start => hub.menu(),
        Panel::Quick => grown(quick::SIZE),
        Panel::Day => grown(day::SIZE),
        Panel::Look => look::size(hub),
        Panel::Song => grown(song::SIZE),
        Panel::Shots => shots::SIZE,
        Panel::Menu(target) => menu::size(hub, target),
        Panel::Peek(id) => peek::size(hub, id),
    }
}

/// How a panel stands above the bar.
#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    pub small: bool,
    /// Appears where it is. Live pictures would lag behind anything that moves.
    pub still: bool,
    /// Only as high as what is in it. The size from `measure` is the most it may take.
    pub fits: bool,
    /// Comes up from behind the bar as a whole.
    pub tall: bool,
}

pub fn shape(panel: &Panel) -> Shape {
    Shape { still: matches!(panel, Panel::Peek(_)), small: matches!(panel, Panel::Menu(_) | Panel::Peek(_) | Panel::Song), fits: matches!(panel, Panel::Day | Panel::Quick | Panel::Shots), tall: matches!(panel, Panel::Start) }
}

/// How long a panel takes to leave.
pub const LEAVE: Duration = Duration::from_millis(130);

/// What a panel is doing.
#[derive(Clone, Copy, PartialEq)]
pub enum Motion {
    Arrive,
    Leave,
    /// Nothing, seen this much.
    Still(f32),
}

thread_local! {
    static SEEN: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

/// How much the panel that is being painted can be seen. For what Windows draws on top of it.
pub fn seen() -> f32 {
    SEEN.get()
}

/// The ground every panel stands on. It rises from behind the bar and sinks back there.
pub fn frame(id: impl Into<ElementId>, body: impl IntoElement, Shape { small, still, fits, tall }: Shape, motion: Motion) -> impl IntoElement {
    let round = if small { 14. } else { ROUND };
    let shadow = |a, y: f32, blur: f32| BoxShadow { color: black().opacity(a), offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(0.), inset: false };
    div()
        .w_full()
        .map(|d| if fits { d.flex_none().max_h_full() } else { d.h_full() })
        .relative()
        .rounded(px(round))
        .overflow_hidden()
        .bg(ground())
        .border_1()
        .border_color(ink(0.10))
        .shadow(vec![shadow(0.42, 6., 18.), shadow(0.30, 1., 4.)])
        .font_family("Inter")
        .text_color(ink(TEXT))
        .text_size(pt(13.))
        .child(body)
        .occlude()
        .with_animation(
            ElementId::from((id.into(), match motion { Motion::Leave => "leave", Motion::Arrive => "arrive", _ => "still" })),
            match motion {
                Motion::Leave => Animation::new(LEAVE).with_easing(|t| t * t),
                Motion::Arrive => Animation::new(Duration::from_millis(if still { 120 } else if small { 160 } else if tall { 380 } else { 300 })).with_easing(ease_out_quint()),
                Motion::Still(_) => Animation::new(Duration::from_millis(1)),
            },
            move |e, t| {
                let way = if still { 0. } else if small { 10. } else { 70. };
                let (strong, down) = match motion {
                    Motion::Still(s) => (s, px(0.).into()),
                    Motion::Leave => (1. - t, px(way * 0.5 * t).into()),
                    Motion::Arrive if tall => (1., relative(1. - t)),
                    Motion::Arrive => ((t * 1.6).min(1.), DefiniteLength::from(px((1. - t) * way))),
                };
                SEEN.set(strong);
                e.opacity(strong).top(down)
            },
        )
}

/// The room around a panel in its window.
pub fn margins(d: Stateful<Div>) -> Stateful<Div> {
    // The window ends where the bar begins.
    d.size_full().flex().flex_col().justify_end().p(px(MARGIN)).pb(px(GAP / 2.))
}

/// The window of a panel.
struct Sheet {
    hub: Entity<Hub>,
    body: AnyView,
    shape: Shape,
    /// On its way out. Nobody counts on it any more.
    leaving: bool,
    focus: FocusHandle,
    /// Where it stands now.
    spot: [i32; 4],
}

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        margins(div().id("sheet"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    close(&this.hub, cx);
                }
            }))
            // The shadow belongs to whatever is behind it.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| close(&this.hub, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| close(&this.hub, cx)))
            .child(frame("panel", self.body.clone(), self.shape, if self.leaving { Motion::Leave } else { Motion::Arrive }))
    }
}

/// Whether this panel is the one that is open, and not one that is on its way out. One that
/// closes itself whenever the hub changes has to ask first, or it goes on doing so forever.
pub fn is_open(hub: &Entity<Hub>, panel: &Panel, cx: &App) -> bool {
    hub.read(cx).open.as_ref().is_some_and(|o| o.panel == *panel)
}

/// Closes whatever is open.
pub fn close(hub: &Entity<Hub>, cx: &mut App) {
    let hub = hub.clone();
    cx.defer(move |cx| {
        let open = hub.update(cx, |h, cx| {
            let open = h.open.take();
            // Nothing closed is nothing new.
            if open.is_some() {
                cx.notify();
            }
            open
        });
        if open.as_ref().is_some_and(|o| matches!(o.panel, Panel::Peek(_))) {
            return cards::leave(cx);
        }
        if let Some(w) = open.and_then(|o| o.window) {
            if let Some(w) = w.downcast::<Sheet>() {
                _ = w.update(cx, |sheet, _, cx| {
                    sheet.leaving = true;
                    cx.notify();
                });
            }
            cx.spawn(async move |cx| {
                cx.background_executor().timer(LEAVE).await;
                _ = w.update(cx, |_, window, _| window.remove_window());
            })
            .detach();
        }
    });
}

/// Opens a panel around `x`, or closes it if it is open there already.
pub fn toggle(hub: &Entity<Hub>, panel: Panel, x: f32, monitor: isize, cx: &mut App) {
    let now = hub.read(cx).open.as_ref();
    let same = now.is_some_and(|o| o.panel == panel && o.monitor == monitor);
    // One preview takes the place of another.
    if !same && now.is_none_or(|o| matches!(o.panel, Panel::Peek(_))) && matches!(panel, Panel::Peek(_)) {
        return open(hub, panel, x, monitor, cx);
    }
    close(hub, cx);
    if !same {
        let hub = hub.clone();
        cx.defer(move |cx| open(&hub, panel, x, monitor, cx));
    }
}

/// Left, top, width and height of the window for a panel, in pixels of the screen.
pub fn spot(hub: &Hub, panel: &Panel, x: f32, s: desk::Screen) -> [i32; 4] {
    let (w, h) = measure(hub, panel);
    // The editor leaves room for the bar to grow.
    let floor = if *panel == Panel::Look { s.top.min(s.all[3] - (look::LIFT * s.scale) as i32) } else { s.top };
    let (w, h) = ((w + 2. * MARGIN) * s.scale, ((h + MARGIN + GAP / 2.) * s.scale).min((floor - s.all[1]) as f32));
    let (gap, margin) = (GAP * s.scale, MARGIN * s.scale);
    let (left, right) = (s.all[0] as f32 + gap - margin, s.all[2] as f32 - gap + margin - w);
    let top = (floor as f32 - h).max(s.all[1] as f32);
    [(x - w / 2.).clamp(left, right.max(left)) as i32, top as i32, w as i32, h as i32]
}

/// For tests: no taskbar and no dock hears of this window, so none of them moves because of it,
/// and Windows never gives it the keyboard when another one closes.
/// To be called before it is shown.
pub fn unlisted(h: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, style & !(WS_EX_APPWINDOW.0 as isize) | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize);
    }
}

/// The handle of a new window, or nothing if nobody wants it any more.
pub fn settle<V: 'static>(window: WindowHandle<V>, wanted: bool, cx: &mut App) -> Option<HWND> {
    let at = window.update(cx, |_, window, _| hwnd(window).filter(|_| wanted).or_else(|| {
        window.remove_window();
        None
    }));
    at.ok().flatten()
}

/// The screen with this name, or the main one.
pub fn screen(monitor: isize) -> Option<desk::Screen> {
    let all = desk::screens();
    all.iter().find(|s| s.monitor == monitor).or(all.first()).copied()
}

fn open(hub: &Entity<Hub>, panel: Panel, x: f32, monitor: isize, cx: &mut App) {
    if hub.read(cx).demo {
        return hub.update(cx, |h, cx| {
            h.open = Some(Open { panel, monitor, x, window: None });
            cx.notify();
        });
    }
    if let Panel::Peek(id) = panel {
        return cards::show(hub, id, x, monitor, cx);
    }
    let Some(s) = screen(monitor) else { return };
    hub.update(cx, |h, _| h.screen = ((s.all[2] - s.all[0]) as f32 / s.scale, (s.all[3] - s.all[1]) as f32 / s.scale));
    let spot = spot(hub.read(cx), &panel, x, s);
    let shape = shape(&panel);
    let focus = !matches!(panel, Panel::Song) && !desk::TRIAL.load(std::sync::atomic::Ordering::SeqCst);
    let (me, what) = (hub.clone(), panel.clone());
    hub.update(cx, |hub, cx| {
        hub.open = Some(Open { panel: panel.clone(), monitor, x, window: None });
        cx.notify();
    });
    let window = cx.open_window(options(spot[2] as f32 / s.scale, spot[3] as f32 / s.scale, focus), move |window, cx| {
        strip(window, focus);
        let body = view(&me, &what, window, cx);
        cx.new(|cx: &mut Context<Sheet>| {
            let mut was = false;
            cx.observe_window_activation(window, move |this: &mut Sheet, window, cx| {
                if this.leaving {
                    return;
                }
                // A click anywhere else closes the panel.
                if window.is_window_active() {
                    was = true;
                } else if was {
                    close(&this.hub, cx);
                }
            })
            .detach();
            let focus = cx.focus_handle();
            if window.focused(cx).is_none() {
                window.focus(&focus, cx);
            }
            // The windows in a menu or a preview come and go.
            cx.observe_in(&me, window, move |this, hub, window, cx| {
                if this.leaving {
                    return;
                }
                let now = self::spot(hub.read(cx), &what, x, s);
                if now != this.spot
                    && let Some(at) = hwnd(window)
                {
                    this.spot = now;
                    cx.spawn(async move |_, _| place(at, now[0], now[1], now[2], now[3], false)).detach();
                }
            })
            .detach();
            Sheet { hub: me, body, shape, leaving: false, focus, spot }
        })
    });
    let hub = hub.clone();
    cx.spawn(async move |cx| match window.await {
        // Moving a window makes GPUI ask for the app again, so that waits until it is free.
        Ok(window) => if let Some(at) = cx.update(|cx| {
            // Something else may have been opened in the meantime.
            let wanted = hub.update(cx, |hub, _| match &mut hub.open {
                Some(o) if o.panel == panel && o.monitor == monitor && o.window.is_none() => {
                    o.window = Some(window.into());
                    true
                }
                _ => false,
            });
            settle(window, wanted, cx)
        }) {
            place(at, spot[0], spot[1], spot[2], spot[3], focus);
        },
        Err(e) => {
            eprintln!("The panel could not be opened: {e}");
            hub.update(cx, |hub, _| hub.open = None);
        }
    })
    .detach();
}

/// The Windows key was pressed alone: the menu opens where the pointer is.
pub fn start_key(hub: &Entity<Hub>, cx: &mut App) {
    let p = desk::pointer();
    let screens = desk::screens();
    let on = |s: &&desk::Screen| p.x >= s.all[0] && p.x < s.all[2] && p.y >= s.all[1] && p.y < s.all[3];
    if let Some(s) = screens.iter().find(on).or(screens.first()) {
        toggle(hub, Panel::Start, s.all[0] as f32, s.monitor, cx);
    }
}

/// Whether the pointer is over the window of the open panel.
pub fn pointer_inside(hub: &Entity<Hub>, cx: &mut App) -> bool {
    let Some(w) = hub.read(cx).open.as_ref().and_then(|o| o.window) else { return false };
    w.update(cx, |_, window, _| unsafe {
        let (p, mut r) = (desk::pointer(), Default::default());
        let Some(h) = hwnd(window) else { return false };
        // The way from the bar to the panel counts, too.
        GetWindowRect(h, &mut r).is_ok() && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    })
    .unwrap_or(false)
}

/// Brings the Windows taskbar of the main screen back for as long as someone uses it.
pub fn reveal(hub: &Entity<Hub>, cx: &mut App) {
    close(hub, cx);
    let hub = hub.clone();
    if hub.read(cx).demo || hub.read(cx).revealed {
        return;
    }
    let set = |hub: &Entity<Hub>, on: bool, cx: &mut App| {
        hub.update(cx, |h, cx| {
            h.revealed = on;
            cx.notify();
        });
        desk::reveal(on);
    };
    set(&hub, true, cx);
    cx.spawn(async move |cx| {
        let mut idle = 0;
        // Four seconds to get there, then until the pointer has been away for two.
        cx.background_executor().timer(Duration::from_secs(4)).await;
        while idle < 8 {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            idle = if desk::taskbar_in_use() { 0 } else { idle + 1 };
        }
        cx.update(|cx| set(&hub, false, cx));
    })
    .detach();
}
