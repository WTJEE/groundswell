//! Pictures of programs, sharp at the size they are shown in.

use super::{Event, Pixels, Tx, com_shell, thread, wide};
use image::{RgbaImage, imageops};
use std::ffi::c_void;
use std::sync::{Arc, Mutex, mpsc};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;

/// One picture for the bar and one for the start menu.
#[derive(Clone)]
pub struct Icon {
    pub small: Pixels,
    pub big: Pixels,
}

/// The sizes above, in pixels of the screen.
#[derive(Clone, Copy, PartialEq)]
pub struct Sizes(pub u32, pub u32);

/// Who asks for an icon: its name, and where it may be found.
pub type Want = (String, Vec<String>);

/// Starts looking up icons. Two threads, because some programs answer slowly.
pub fn start(tx: Tx, sizes: Sizes) -> mpsc::Sender<Want> {
    let (ask, asked) = mpsc::channel::<Want>();
    let asked = Arc::new(Mutex::new(asked));
    for _ in 0..2 {
        let (tx, asked) = (tx.clone(), asked.clone());
        thread("icons", move || {
            com_shell();
            loop {
                let Ok((id, places)) = asked.lock().unwrap().recv() else { return };
                if let Some(icon) = places.iter().find_map(|p| load(p, sizes))
                    && tx.send_blocking(Event::Icon(id, sizes, icon)).is_err()
                {
                    return;
                }
            }
        });
    }
    ask
}

pub fn load(place: &str, sizes: Sizes) -> Option<Icon> {
    unsafe { icon(SHCreateItemFromParsingName(wide(place).ptr(), None).ok()?, sizes) }
}

/// The icon of all files with this ending. No such file has to exist.
pub fn of_kind(ext: &str, sizes: Sizes) -> Option<Icon> {
    unsafe {
        let id = SHSimpleIDListFromPath(wide(&format!("C:\\file.{ext}")).ptr());
        let item = SHCreateItemFromIDList(id);
        ILFree(Some(id));
        icon(item.ok()?, sizes)
    }
}

/// What a file looks like inside, not wider or higher than this. Many kinds have no such picture.
pub fn thumbnail(place: &str, side: u32) -> Option<Pixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(wide(place).ptr(), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: side as i32, cy: side as i32 }, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT).ok()?;
        let picture = pixels(bitmap);
        _ = DeleteObject(bitmap.into());
        let mut p = picture?;
        divide(&mut p);
        Some(Pixels { w: p.width(), h: p.height(), bgra: Arc::new(p.into_raw()) })
    }
}

/// The picture at a size, or at 48 if there is nothing better.
unsafe fn full(factory: &IShellItemImageFactory, n: u32) -> Option<RgbaImage> {
    let get = |n: i32| unsafe {
        let bitmap = factory.GetImage(SIZE { cx: n, cy: n }, SIIGBF_ICONONLY).ok()?;
        let picture = pixels(bitmap);
        _ = DeleteObject(bitmap.into());
        picture
    };
    let p = get(n.max(48) as i32)?;
    // Above 48 Windows draws a frame around icons that are too small.
    Some(if n > 48 && framed(&p) { get(48).unwrap_or(p) } else { p })
}

unsafe fn icon(factory: IShellItemImageFactory, sizes: Sizes) -> Option<Icon> {
    let full = trim(unsafe { full(&factory, sizes.1) }?);
    let fit = |n: u32| {
        let mut p = imageops::resize(&full, n, n, imageops::FilterType::CatmullRom);
        divide(&mut p);
        Pixels { w: n, h: n, bgra: Arc::new(p.into_raw()) }
    };
    Some(Icon { small: fit(sizes.0), big: fit(sizes.1) })
}

/// Whether there is a faint line all around the edge, which no icon has of its own.
fn framed(p: &RgbaImage) -> bool {
    let (w, h) = p.dimensions();
    let edge = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    edge.filter(|&(x, y)| (8..128).contains(&p.get_pixel(x, y).0[3])).count() as u32 * 10 > (w + h) * 2 * 7
}

/// The colours were multiplied by how solid they are, which GPUI does itself.
fn divide(p: &mut RgbaImage) {
    for p in p.pixels_mut().filter(|p| p.0[3] < 255) {
        let a = p.0[3] as u32;
        for c in &mut p.0[..3] {
            *c = (*c as u32 * 255).checked_div(a).unwrap_or(0).min(255) as u8;
        }
    }
}

/// Some programs only have a small icon, which Windows puts in the middle of a large empty one.
fn trim(p: RgbaImage) -> RgbaImage {
    let (w, h) = p.dimensions();
    let used = p.enumerate_pixels().filter(|(_, _, p)| p.0[3] > 8);
    let (x0, y0, x1, y1) = used.fold((w, h, 0, 0), |b, (x, y, _)| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)));
    let side = (x1.max(y1) + 1).saturating_sub(x0.min(y0)).max(1);
    if x0 > x1 || side * 10 > w.max(h) * 7 {
        return p;
    }
    let (cx, cy) = ((x0 + x1).div_ceil(2), (y0 + y1).div_ceil(2));
    let (x, y) = (cx.saturating_sub(side / 2), cy.saturating_sub(side / 2));
    imageops::crop_imm(&p, x, y, side.min(w - x), side.min(h - y)).to_image()
}

unsafe fn pixels(bitmap: HBITMAP) -> Option<RgbaImage> {
    unsafe {
        let mut about = BITMAP::default();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut about as *mut _ as *mut c_void)) == 0 {
            return None;
        }
        let (w, h) = (about.bmWidth, about.bmHeight);
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut out = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(out.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        // Old icons have no transparency of their own.
        if out.chunks_exact(4).all(|p| p[3] == 0) {
            out.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        RgbaImage::from_raw(w as u32, h as u32, out)
    }
}

#[cfg(test)]
mod tests {
    use super::framed;
    use image::{Rgba, RgbaImage};

    #[test]
    fn a_frame_is_not_part_of_an_icon() {
        let (icon, line, none) = (Rgba([90, 90, 90, 255]), Rgba([160, 160, 160, 48]), Rgba([0, 0, 0, 0]));
        let edge = |x: u32, y: u32| x.min(y).min(55 - x).min(55 - y) == 0;
        let inside = |x: u32, y: u32| (4..52).contains(&x) && (12..44).contains(&y);
        assert!(framed(&RgbaImage::from_fn(56, 56, |x, y| if edge(x, y) { line } else if inside(x, y) { icon } else { none })));
        assert!(!framed(&RgbaImage::from_fn(56, 56, |x, y| if inside(x, y) { icon } else { none })));
        assert!(!framed(&RgbaImage::from_pixel(56, 56, icon)));
    }

    /// Looks at the real icons of this computer.
    #[test]
    #[ignore]
    fn no_icon_comes_with_a_frame() {
        super::super::com_shell();
        for n in [48, 49, 56, 64, 80, 96, 128] {
            for place in ["shell:AppsFolder\\Microsoft.Windows.Explorer", "C:\\Windows\\notepad.exe", "C:\\Windows\\regedit.exe", "C:\\Windows\\System32\\cmd.exe"] {
                let p = unsafe { super::full(&super::SHCreateItemFromParsingName(super::wide(place).ptr(), None).unwrap(), n) }.unwrap();
                assert!(!framed(&p), "{place} at {n}");
            }
        }
    }
}
