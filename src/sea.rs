//! The waves of the bars and of the windows of our programs, on a layer of their own below everything GPUI draws.
//!
//! One thread serves all bars. The graphics card works out every point, so the bar itself has
//! nothing to do while they move. The sound comes here straight from where it is heard. When the
//! waves rest, the thread sleeps.
//!
//! Where there is no such layer, with a broken driver, GPUI shows those of `dust.rs`.

use crate::dust::{self, Echo};
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, Result};

/// Pictures a second. The sound comes as often, and slow water needs no more.
const PACE: f64 = 30.0;
/// How fast the water goes without music.
const QUIET: f32 = 0.7;
/// Rows of pixels a window has ready below its foot, for the moment in which it grows.
const BELOW: u32 = 96;
/// The ground of the bar.
const GROUND: u32 = 0x0E1014;

/// A bar that has waves.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// Names the bar. Windows may give the handle of a window that is gone to a new one.
    pub bar: u64,
    pub window: isize,
    pub scale: f32,
    /// In points. It grows from the foot of its window.
    pub high: f32,
    /// The foot of a window, which gets its ground from here. Otherwise it is a bar.
    pub shore: bool,
}

struct Wish {
    places: Vec<Place>,
    echo: Echo,
    /// 0 for no waves, 1 for waves with music, 2 for always.
    waves: u8,
    /// Nobody touches the computer, or it saves its battery. Then only music moves them.
    calm: bool,
    /// A game or a film has a screen to itself, and needs the graphics card more.
    full: bool,
    colour: u32,
    /// Height and light, 1 as they always were.
    shape: (f32, f32),
    /// Counts what was changed by hand.
    change: u32,
}

struct Shared {
    wish: Mutex<Wish>,
    news: Condvar,
    state: AtomicU8,
}

const COMING: u8 = 0;
const THERE: u8 = 1;
const NEVER: u8 = 2;

static SEA: OnceLock<Shared> = OnceLock::new();

/// Starts the thread. It wakes the graphics card while GPUI still reads the fonts, which also
/// opens the bar sooner.
pub fn start() {
    let mut new = false;
    SEA.get_or_init(|| {
        new = true;
        let wish = Wish { places: vec![], echo: Echo::default(), waves: 0, calm: false, full: false, colour: crate::ui::accent(), shape: (1.0, 1.0), change: 0 };
        Shared { wish: Mutex::new(wish), news: Condvar::new(), state: AtomicU8::new(COMING) }
    });
    if new {
        let flow = || SEA.get().into_iter().for_each(Shared::flow);
        if std::env::var_os("GROUNDSWELL_PLAIN").is_some() || std::thread::Builder::new().name("waves".into()).spawn(flow).is_err() {
            SEA.get().into_iter().for_each(|s| s.state.store(NEVER, Relaxed));
        }
    }
}

/// The sea, unless GPUI has to draw it.
fn sea() -> Option<&'static Shared> {
    SEA.get().filter(|s| s.state.load(Relaxed) != NEVER)
}

/// Whether the waves have their own layer, or will have it in a moment.
pub fn there() -> bool {
    sea().is_some()
}

/// Whether they have been drawn, so that nobody sees through a window that leaves its foot to them.
pub fn shown() -> bool {
    SEA.get().is_some_and(|s| s.state.load(Relaxed) == THERE)
}

/// Whether sound moves anything now.
pub fn listens() -> bool {
    sea().is_none_or(|s| s.wish().listens())
}

/// Takes what is heard. Says no if someone else has to draw it.
pub fn hear(level: f32) -> bool {
    let Some(s) = sea() else { return false };
    let mut w = s.wish();
    if w.listens() {
        w.echo.hear(level);
        drop(w);
        s.news.notify_one();
    }
    true
}

/// Puts waves into a bar, or moves them.
pub fn stand(p: Place) {
    change(|w| match w.places.iter_mut().find(|o| o.bar == p.bar) {
        Some(old) => std::mem::replace(old, p) != p,
        None => {
            w.places.push(p);
            true
        }
    });
}

/// The bar is gone.
pub fn leave(bar: u64) {
    change(|w| {
        w.places.retain(|p| p.bar != bar);
        true
    });
}

pub fn mood(waves: u8, calm: bool, full: bool) {
    change(|w| (std::mem::replace(&mut w.waves, waves) != waves) | (std::mem::replace(&mut w.calm, calm) != calm) | (std::mem::replace(&mut w.full, full) != full));
}

pub fn look(colour: u32, shape: (f32, f32)) {
    change(|w| (std::mem::replace(&mut w.colour, colour) != colour) | (std::mem::replace(&mut w.shape, shape) != shape));
}

/// A window with waves was moved or shown.
pub fn again() {
    change(|_| true);
}

fn change(f: impl FnOnce(&mut Wish) -> bool) {
    let Some(s) = sea() else { return };
    let mut w = s.wish();
    if f(&mut w) {
        w.change = w.change.wrapping_add(1);
        drop(w);
        s.news.notify_one();
    }
}

impl Wish {
    fn listens(&self) -> bool {
        self.waves > 0 && !self.full
    }

    /// How fast the water should move, 1 with music.
    fn goal(&self) -> f32 {
        match self.waves {
            _ if !self.listens() => 0.0,
            _ if self.echo.sounds() => 1.0,
            2.. if !self.calm => QUIET,
            _ => 0.0,
        }
    }
}

impl Shared {
    fn wish(&self) -> MutexGuard<'_, Wish> {
        self.wish.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn flow(&self) {
        let mut water = Water::default();
        // The first device is made at once, long before there is a bar.
        let mut painter = Painter::new(D3D_DRIVER_TYPE_HARDWARE);
        let mut again = 0;
        while again < 6 {
            if again > 0 {
                // The driver was changed, or the card has gone.
                std::thread::sleep(Duration::from_millis(300 * again));
                painter = Painter::new(D3D_DRIVER_TYPE_HARDWARE);
            }
            let from = Instant::now();
            if let Ok(p) = &painter {
                _ = self.stream(p, &mut water);
                self.state.store(COMING, Relaxed);
            }
            // One that ran for long did nothing wrong.
            again = if from.elapsed() > Duration::from_secs(60) { 1 } else { again + 1 };
        }
        self.state.store(NEVER, Relaxed);
    }

    /// Draws until something fails.
    fn stream(&self, painter: &Painter, water: &mut Water) -> Result<std::convert::Infallible> {
        let mut layers: Vec<Layer> = vec![];
        let (mut seen, mut last) = (None, Instant::now());
        let (mut beats, mut moved, mut due) = (beats(), Instant::now(), Instant::now());
        loop {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let w = self.wish();
            let fresh = seen != Some(w.change);
            let (places, full) = (if fresh { w.places.clone() } else { vec![] }, w.full);
            seen = Some(w.change);
            let goal = w.goal();
            let look = Look { on: w.waves > 0, colours: dust::tones(w.colour), shape: w.shape, past: w.echo.past(), late: (w.echo.since().as_secs_f32() * 30.0).min(1.0) };
            drop(w);

            if fresh {
                (beats, moved) = (self::beats(), Instant::now());
                layers.retain(|l| places.iter().any(|p| (p.bar, p.window) == (l.place.bar, l.place.window)));
                for p in places {
                    match layers.iter_mut().find(|l| l.place.bar == p.bar) {
                        Some(l) => l.place = p,
                        // One that has gone meanwhile is no reason to begin anew.
                        None => match Layer::new(painter, p) {
                            Ok(l) => layers.push(l),
                            Err(e) if unsafe { IsWindow(Some(HWND(p.window as *mut _))) }.as_bool() => return Err(e),
                            Err(_) => {}
                        },
                    }
                }
            }
            let dt = std::mem::replace(&mut last, Instant::now()).elapsed().as_secs_f64().min(0.1);
            let moves = water.go(goal, dt);
            let seen_by_anyone = layers.iter().any(Layer::shows);
            if !seen_by_anyone || !moves && !fresh {
                // Nothing moves. Sleep until there is news, or until a bar may be there again.
                let w = self.wish();
                if seen == Some(w.change) && (!moves || !w.echo.sounds() || !seen_by_anyone) {
                    if layers.is_empty() || full || seen_by_anyone {
                        drop(self.news.wait(w));
                    } else {
                        drop(self.news.wait_timeout(w, Duration::from_millis(250)));
                    }
                }
                last = Instant::now();
                if !seen_by_anyone {
                    seen = None;
                }
                continue;
            }
            // While a hand changes the bar, its waves keep up with it.
            let (every, pause) = pace(beats, if moved.elapsed() < Duration::from_millis(400) { 2.0 * PACE } else { PACE });
            due = last + pause;
            let mut first = true;
            layers.retain_mut(|l| {
                if !l.shows() {
                    return true;
                }
                // The first one keeps the time for all.
                let r = l.draw(painter, water, &look, if std::mem::take(&mut first) { every } else { 0 });
                l.failed = r.err();
                l.failed.is_none() || unsafe { IsWindow(Some(l.window())) }.as_bool()
            });
            if let Some(e) = layers.iter_mut().find_map(|l| l.failed.take()) {
                return Err(e);
            }
            self.state.store(THERE, Relaxed);
        }
    }
}

/// What the water does by itself.
#[derive(Default)]
struct Water {
    time: f64,
    /// How fast it moves, 1 with music.
    flow: f32,
}

impl Water {
    /// Goes on by `dt` seconds, and says whether it still moves.
    fn go(&mut self, goal: f32, dt: f64) -> bool {
        self.flow += (goal - self.flow) * (1.0 - (-dt / 0.3).exp()) as f32;
        if (goal - self.flow).abs() < 0.004 {
            self.flow = goal;
        }
        self.time += dt * self.flow as f64;
        self.flow > 0.0
    }
}

/// How the waves look at one moment.
struct Look {
    on: bool,
    colours: [[f32; 3]; 4],
    shape: (f32, f32),
    past: [f32; 256],
    late: f32,
}

/// The same as `cbuffer Sea` in sea.hlsl.
#[repr(C)]
struct Numbers {
    area: [f32; 2],
    wide: f32,
    high: f32,
    scale: f32,
    bright: f32,
    rows: u32,
    points: u32,
    turn: [f32; 4],
    grains: f32,
    tall: f32,
    light: f32,
    late: f32,
    shore: u32,
    rise: f32,
    below: f32,
    spare: f32,
    ground: [f32; 4],
    blue: [f32; 4],
    pale: [f32; 4],
    past: [f32; 256],
}

impl Numbers {
    /// For a bar of `wide` pixels and `high` points at the foot of a picture.
    fn new(water: &Water, look: &Look, size: [u32; 2], wide: u32, high: f32, scale: f32) -> Self {
        let turn = |by: f64| (water.time * by).rem_euclid(TAU) as f32;
        let full = |[r, g, b]: [f32; 3], a| [r, g, b, a];
        let on = look.on as u8 as f32;
        let across = wide as f32 / scale;
        Self {
            area: size.map(|s| s as f32), wide: across, high: (high * scale).round().max(1.0), scale,
            // As much light as the points of dust.rs have, which are laid over four pixels each.
            bright: 0.887 / 1023.0 * if scale >= 1.5 { 1.0 } else { 0.66 },
            rows: dust::rows(high) as u32, points: ((across / 4.6) as u32).max(1), turn: [turn(1.3), turn(0.9), turn(2.1), turn(0.5)],
            grains: water.time.rem_euclid(200.0) as f32, tall: look.shape.0, light: look.shape.1 * on, late: look.late, shore: 0, rise: 1.0, below: 0.0, spare: 0.0,
            ground: full([16, 8, 0].map(|s| (GROUND >> s & 255) as f32 / 255.0), on), blue: full(look.colours[2], 1.0), pale: full(look.colours[3], 1.0), past: look.past,
        }
    }

    /// The same for the foot of a window, as `dust::hills` has it.
    fn ashore(self, water: &Water) -> Self {
        // Without music the water goes at this pace, and there is no music here.
        let time = water.time / QUIET as f64;
        let turn = |by: f64| (time * by).rem_euclid(TAU) as f32;
        // The hills are laid out a little darker on a coarse screen than the waves of a bar.
        let bright = self.bright * if self.scale >= 1.5 { 1.0 } else { 0.62 / 0.66 };
        Self { shore: 1, bright, rise: dust::smooth((time / 0.8) as f32), below: BELOW as f32, rows: dust::HILLS as u32, points: ((self.wide / 4.4) as u32).max(1), turn: [turn(0.55), turn(0.4), turn(0.9), 0.0], ..self }
    }
}

/// The part of the drawing that is the same for every bar.
struct Painter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    screen: Option<IDCompositionDevice>,
    numbers: ID3D11Buffer,
    points: (ID3D11VertexShader, ID3D11PixelShader),
    colour: (ID3D11VertexShader, ID3D11PixelShader),
    add: ID3D11BlendState,
    flat: ID3D11RasterizerState,
}

/// The light before it has a colour.
struct Plane {
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
}

/// Runs a call that hands back its result through its last argument.
fn made<T>(f: impl FnOnce(*mut Option<T>) -> Result<()>) -> Result<T> {
    let mut t = None;
    f(&mut t)?;
    t.ok_or_else(windows::core::Error::empty)
}

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

impl Painter {
    fn new(card: D3D_DRIVER_TYPE) -> Result<Self> {
        unsafe {
            let (mut device, mut context) = (None, None);
            // Without helpers of the driver: for this little work they cost more than all the rest.
            let how = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            D3D11CreateDevice(None, card, HMODULE::default(), how, Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1]), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
            let (d, context): (ID3D11Device, ID3D11DeviceContext) = (device.ok_or_else(windows::core::Error::empty)?, context.ok_or_else(windows::core::Error::empty)?);
            let vertex = |code: &[u8]| made(|t| d.CreateVertexShader(code, None, Some(t)));
            let pixel = |code: &[u8]| made(|t| d.CreatePixelShader(code, None, Some(t)));
            let mut add = D3D11_BLEND_DESC::default();
            add.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_ONE, BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_ONE, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let numbers = D3D11_BUFFER_DESC { ByteWidth: size_of::<Numbers>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            let flat = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            Ok(Self {
                numbers: made(|t| d.CreateBuffer(&numbers, None, Some(t)))?,
                points: (vertex(shader!("points_vs"))?, pixel(shader!("points_ps"))?),
                colour: (vertex(shader!("colour_vs"))?, pixel(shader!("colour_ps"))?),
                add: made(|t| d.CreateBlendState(&add, Some(t)))?,
                flat: made(|t| d.CreateRasterizerState(&flat, Some(t)))?,
                screen: DCompositionCreateDevice(&d.cast::<IDXGIDevice>()?).ok(),
                device: d,
                context,
            })
        }
    }

    fn texture(&self, [w, h]: [u32; 2], format: DXGI_FORMAT, binding: D3D11_BIND_FLAG) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: binding.0 as u32, ..Default::default() };
        made(|t| unsafe { self.device.CreateTexture2D(&desc, None, Some(t)) })
    }

    fn plane(&self, size: [u32; 2]) -> Result<Plane> {
        let t = self.texture(size, DXGI_FORMAT_R16_FLOAT, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)?;
        Ok(Plane { target: self.target(&t)?, view: made(|v| unsafe { self.device.CreateShaderResourceView(&t, None, Some(v)) })? })
    }

    fn target(&self, t: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
        made(|v| unsafe { self.device.CreateRenderTargetView(t, None, Some(v)) })
    }

    /// First all the light is added up, then it gets its colour.
    fn paint(&self, plane: &Plane, target: &ID3D11RenderTargetView, n: &Numbers) {
        let c = &self.context;
        unsafe {
            c.UpdateSubresource(&self.numbers, 0, None, n as *const Numbers as *const _, 0, 0);
            c.VSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
            c.RSSetState(&self.flat);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: n.area[0], Height: n.area[1], MaxDepth: 1.0, ..Default::default() }]));

            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(Some(&[Some(plane.target.clone())]), None);
            c.ClearRenderTargetView(&plane.target, &[0.0; 4]);
            if n.light > 0.0 {
                c.OMSetBlendState(&self.add, None, u32::MAX);
                c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                c.VSSetShader(&self.points.0, None);
                c.PSSetShader(&self.points.1, None);
                c.DrawInstanced(4, n.rows * n.points + if n.shore == 0 { (n.wide / 13.0) as u32 } else { 0 }, 0, 0);
            }

            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.PSSetShaderResources(0, Some(&[Some(plane.view.clone())]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.colour.0, None);
            c.PSSetShader(&self.colour.1, None);
            c.Draw(3, 0);
        }
    }
}

/// The picture below one bar.
struct Layer {
    place: Place,
    root: IDCompositionTarget,
    visual: IDCompositionVisual,
    chain: IDXGISwapChain2,
    ready: HANDLE,
    plane: Plane,
    target: ID3D11RenderTargetView,
    size: [u32; 2],
    /// Where the picture begins in the window, once it is shown.
    top: Option<i32>,
    failed: Option<windows::core::Error>,
}

impl Drop for Layer {
    fn drop(&mut self) {
        _ = unsafe { CloseHandle(self.ready) };
    }
}

impl Layer {
    fn new(p: &Painter, place: Place) -> Result<Self> {
        let size = [256, 32];
        let screen = p.screen.as_ref().ok_or_else(windows::core::Error::empty)?;
        unsafe {
            // GPUI has the other of the two places a window offers, see vendor/README.md.
            let root = screen.CreateTargetForHwnd(HWND(place.window as *mut _), false)?;
            let factory: IDXGIFactory2 = p.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size[0], Height: size[1], Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32, ..Default::default()
            };
            let chain: IDXGISwapChain2 = factory.CreateSwapChainForComposition(&p.device, &desc, None)?.cast()?;
            chain.SetMaximumFrameLatency(1)?;
            let visual = screen.CreateVisual()?;
            visual.SetContent(&chain)?;
            let target = p.target(&chain.GetBuffer(0)?)?;
            Ok(Self { place, root, visual, plane: p.plane(size)?, target, ready: chain.GetFrameLatencyWaitableObject(), chain, size, top: None, failed: None })
        }
    }

    fn window(&self) -> HWND {
        HWND(self.place.window as *mut _)
    }

    /// During a film the bar is not there.
    fn shows(&self) -> bool {
        unsafe { IsWindowVisible(self.window()) }.as_bool()
    }

    fn draw(&mut self, p: &Painter, water: &Water, look: &Look, every: u32) -> Result<()> {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.window(), &mut r)? };
        let Place { scale, high, .. } = self.place;
        if r.right <= 0 {
            // Minimized.
            return Ok(());
        }
        let (wide, foot) = (r.right as u32, (high * scale).round().max(1.0) as u32);
        // In steps, so that one that changes its size does not need a new picture each time.
        let (size, below) = if self.place.shore { ([(wide + 64).next_multiple_of(256), foot + BELOW], BELOW) } else { ([wide, foot.next_multiple_of(32)], 0) };
        if size != self.size {
            let none = p.target(&p.texture([1, 1], DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET)?)?;
            unsafe {
                p.context.ClearState();
                self.target = none;
                p.context.Flush();
                self.chain.ResizeBuffers(0, size[0], size[1], DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)?;
                self.target = p.target(&self.chain.GetBuffer(0)?)?;
            }
            (self.plane, self.size) = (p.plane(size)?, size);
        }
        // Until the screen has taken the last picture.
        unsafe { WaitForSingleObject(self.ready, if every > 0 { 100 } else { 20 }) };
        let n = Numbers::new(water, look, size, wide, high, scale);
        p.paint(&self.plane, &self.target, &if self.place.shore { n.ashore(water) } else { n });
        unsafe { self.chain.Present(every, DXGI_PRESENT(0)).ok()? };
        let top = r.bottom + below as i32 - size[1] as i32;
        if self.top != Some(top)
            && let Some(screen) = &p.screen
        {
            unsafe {
                self.visual.SetOffsetY2(top as f32)?;
                if self.top.is_none() {
                    self.root.SetRoot(&self.visual)?;
                }
                screen.Commit()?;
            }
            self.top = Some(top);
        }
        Ok(())
    }
}

/// Every how many pictures of the screen the waves have a new one, and for how long the thread
/// sleeps in between. Windows leaves out three at most, which is too few for a fast screen.
fn pace(beats: f64, wanted: f64) -> (u32, Duration) {
    let every = (beats / wanted).round().max(1.0);
    if every > 4.0 { (1, Duration::from_secs_f64((every - 0.5) / beats)) } else { (every as u32, Duration::ZERO) }
}

/// How many pictures a second Windows puts together.
fn beats() -> f64 {
    let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    match unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t) } {
        Ok(()) if t.rateRefresh.uiDenominator > 0 => t.rateRefresh.uiNumerator as f64 / t.rateRefresh.uiDenominator as f64,
        _ => 60.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: u32 = 600;

    fn look(past: [f32; 256]) -> Look {
        Look { on: true, colours: dust::tones(crate::looks::BLUE), shape: (1.0, 1.0), past, late: 1.0 }
    }

    /// Draws one moment without a window or a graphics card, and reads the pixels.
    fn picture(water: &Water, look: &Look, high: f32, scale: f32, veil: bool) -> Vec<[u8; 4]> {
        let size = [WIDE, (high * scale) as u32 + 20];
        let mut n = Numbers::new(water, look, size, WIDE, high, scale);
        n.ground[3] *= veil as u8 as f32;
        drawn(size, &n)
    }

    fn drawn(size: [u32; 2], n: &Numbers) -> Vec<[u8; 4]> {
        let p = Painter::new(D3D_DRIVER_TYPE_WARP).unwrap();
        let t = p.texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET).unwrap();
        p.paint(&p.plane(size).unwrap(), &p.target(&t).unwrap(), n);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            t.GetDesc(&mut desc);
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let copy: ID3D11Texture2D = made(|o| p.device.CreateTexture2D(&desc, None, Some(o))).unwrap();
            p.context.CopyResource(&copy, &t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            p.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            (0..size[1]).flat_map(|y| std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize) as *const [u8; 4], size[0] as usize).to_vec()).collect()
        }
    }

    /// How much is covered in blocks of 30 by 8 pixels.
    fn blocks(p: &[[u8; 4]]) -> Vec<f32> {
        let w = WIDE as usize;
        (0..p.len() / w / 8).flat_map(|y| (0..w / 30).map(move |x| (y, x))).map(|(y, x)| (0..240).map(|i| p[(y * 8 + i / 30) * w + x * 30 + i % 30][3] as f32).sum::<f32>() / 240.0).collect()
    }

    #[test]
    fn they_are_the_waves_of_dust() {
        for scale in [1.0, 1.5] {
            let mut tide = dust::Tide::default();
            let mut echo = Echo::default();
            for i in 0..90 {
                let level = 0.05 + 0.4 * ((i % 16) as f32 / 16.0);
                tide.hear(level);
                echo.hear(level);
            }
            let old = tide.draw(WIDE as f32 / scale, 48.0, scale);
            let old = old.as_bytes(0).unwrap().as_chunks::<4>().0.to_vec();
            let new = picture(&Water { time: 3.0, flow: 1.0 }, &look(echo.past()), 48.0, scale, false);
            // Above the bar there is nothing.
            let (above, new) = new.split_at(20 * WIDE as usize);
            assert!(above.iter().all(|p| *p == [0; 4]));
            assert_eq!(old.len(), new.len());
            let (a, b) = (blocks(&old), blocks(new));
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
            let off = mean(&a.iter().zip(&b).map(|(a, b)| (a - b).abs()).collect::<Vec<_>>());
            println!("scale {scale}: {:.1} {:.1}, apart by {off:.1}", mean(&a), mean(&b));
            // The single grains are others, and nothing else.
            assert!((mean(&a) / mean(&b) - 1.0).abs() < 0.06 && off < mean(&a) * 0.12, "{} {} {off}", mean(&a), mean(&b));
        }
    }

    #[test]
    fn a_window_has_the_hills_of_dust() {
        for scale in [1.0, 1.5] {
            // Some time after they have risen.
            let (t, high) = (4.0f64, 150.0);
            let water = Water { time: t * QUIET as f64, flow: QUIET };
            let foot = (high * scale) as u32;
            let size = [WIDE + 40, foot + BELOW];
            let new = drawn(size, &Numbers::new(&water, &look([0.0; 256]), size, WIDE, high, scale).ashore(&water));
            // It hides what is behind the window, everywhere.
            assert!(new.iter().all(|p| p[3] == 255));
            let ground = [0x14u8, 0x10, 0x0E];
            // The lowest valley lies at 1.055 of the height, and below it there is nothing but ground.
            let end = (high * scale * 1.055) as u32 + 4;
            assert!(end < size[1] && new[(size[0] * end) as usize..].iter().all(|p| p[..3].iter().zip(ground).all(|(a, b)| a.abs_diff(b) <= 1)));
            let old = dust::hills(WIDE as f32 / scale, high, scale, t as f32);
            // What the window made of them before: three quarters of the dust on its ground.
            let old = old.as_bytes(0).unwrap().as_chunks::<4>().0.iter().map(|p| (p[0] as f32 - 20.0) * p[3] as f32 / 255.0 * 0.75).collect::<Vec<_>>();
            let new = (0..foot).flat_map(|y| new[(y * size[0]) as usize..][..WIDE as usize].iter().map(|p| p[0] as f32 - 20.0)).collect::<Vec<_>>();
            assert_eq!(old.len(), new.len());
            let w = WIDE as usize;
            let blocks = |p: &[f32]| (0..foot as usize / 10).flat_map(|y| (0..w / 30).map(move |x| (y, x))).map(|(y, x)| (0..300).map(|i| p[(y * 10 + i / 30) * w + x * 30 + i % 30]).sum::<f32>() / 300.0).collect::<Vec<_>>();
            let (a, b) = (blocks(&old), blocks(&new));
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
            let off = mean(&a.iter().zip(&b).map(|(a, b)| (a - b).abs()).collect::<Vec<_>>());
            println!("scale {scale}: {:.2} {:.2}, apart by {off:.2}", mean(&a), mean(&b));
            assert!((mean(&a) / mean(&b) - 1.0).abs() < 0.10 && off < mean(&a) * 0.15, "{} {} {off}", mean(&a), mean(&b));
        }
    }

    #[test]
    fn the_veil_covers_the_bar_and_goes_with_the_waves() {
        let mut l = look([0.0; 256]);
        l.shape.1 = 0.0;
        let water = Water { time: 3.0, flow: 1.0 };
        let at = |p: &[[u8; 4]], y: usize| p[y * WIDE as usize + 100];
        let p = picture(&water, &l, 48.0, 1.0, true);
        assert!(at(&p, 19)[3] == 0 && at(&p, 20)[3].abs_diff(87) < 3 && at(&p, 67)[3].abs_diff(188) < 3, "{:?} {:?}", at(&p, 20), at(&p, 67));
        // No colour is stronger than what it covers.
        let lit = picture(&water, &look([0.6; 256]), 48.0, 1.0, true);
        assert!(p.iter().chain(&lit).all(|p| p[..3].iter().all(|c| *c <= p[3])));
        l.on = false;
        assert!(picture(&water, &l, 48.0, 1.0, true).iter().all(|p| *p == [0; 4]));
    }

    #[test]
    fn sound_moves_on_without_a_leap() {
        // Right before the next sound a wave is where it stands right after it.
        let mut before = look([0.0; 256]);
        before.past[4] = 0.9;
        let mut after = look([0.0; 256]);
        (after.past[5], after.late) = (0.9, 0.0);
        let water = Water { time: 3.0, flow: 1.0 };
        assert!(picture(&water, &before, 48.0, 1.0, true) == picture(&water, &after, 48.0, 1.0, true));
        after.late = 1.0;
        assert!(picture(&water, &before, 48.0, 1.0, true) != picture(&water, &after, 48.0, 1.0, true));
    }

    #[test]
    fn days_later_they_still_glide() {
        let l = look([0.2; 256]);
        let at = |time| picture(&Water { time, flow: 1.0 }, &l, 48.0, 1.0, false);
        let far = |a: &[[u8; 4]], b: &[[u8; 4]]| a.iter().zip(b).map(|(a, b)| a[3].abs_diff(b[3]) as u64).sum::<u64>();
        let (early, late) = (far(&at(3.0), &at(3.0 + 1.0 / 30.0)), far(&at(6e5), &at(6e5 + 1.0 / 30.0)));
        assert!(early > 0 && late > early / 3 && late < early * 3, "{early} {late}");
    }

    #[test]
    fn every_screen_has_about_thirty_pictures() {
        assert_eq!(pace(60.0, PACE), (2, Duration::ZERO));
        assert_eq!(pace(120.0, PACE).0, 4);
        assert_eq!(pace(24.0, PACE).0, 1);
        for beats in [144.0, 165.0, 240.0, 360.0, 480.0] {
            let (every, pause) = pace(beats, PACE);
            // The one after the pause.
            let each = (pause.as_secs_f64() * beats).ceil() / beats;
            assert!(every == 1 && (27.0..33.5).contains(&(1.0 / each)), "{beats}: {}", 1.0 / each);
        }
    }

    #[test]
    fn music_moves_them_when_nobody_touches_the_computer() {
        let mut w = Wish { places: vec![], echo: Echo::default(), waves: 2, calm: false, full: false, colour: 0, shape: (1.0, 1.0), change: 0 };
        assert_eq!(w.goal(), 0.7);
        w.calm = true;
        assert_eq!(w.goal(), 0.0);
        w.echo.hear(0.5);
        assert_eq!(w.goal(), 1.0);
        w.waves = 1;
        assert_eq!(w.goal(), 1.0);
        w.full = true;
        assert!(w.goal() == 0.0 && !w.listens());
        (w.full, w.waves) = (false, 0);
        assert_eq!(w.goal(), 0.0);
        (w.waves, w.calm, w.echo) = (1, false, Echo::default());
        assert_eq!(w.goal(), 0.0);
    }

    #[test]
    fn the_water_comes_to_rest() {
        let mut w = Water::default();
        assert!(!w.go(0.0, 0.03) && w.go(0.7, 0.03));
        assert!((0..200).any(|_| !w.go(0.0, 0.03)));
        let at = w.time;
        w.go(0.0, 0.03);
        assert_eq!(w.time, at);
    }
}
