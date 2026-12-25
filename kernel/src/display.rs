mod bochs;
pub mod console;
mod pictures;
pub mod virtio_gpu;
mod vmware;

use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, Ordering::Relaxed};

use capi::export;
use draw::{Rect, Surface};

use crate::lock::Lock;
use crate::memory::map_memory;
pub use pictures::{save_picture, save_screen};

const PIXEL: usize = size_of::<u32>();

static PIXELS: AtomicPtr<u32> = AtomicPtr::new(null_mut());
static WIDTH: AtomicU32 = AtomicU32::new(0);
static HEIGHT: AtomicU32 = AtomicU32::new(0);
static ROW: AtomicU32 = AtomicU32::new(0);

/// The desktop draws here first, and only finished pictures go to the display.
static BACK: AtomicPtr<u32> = AtomicPtr::new(null_mut());
static CLIP: [AtomicI32; 4] =
    [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(i32::MAX), AtomicI32::new(i32::MAX)];

/// What the display shows. Reading that from the display itself would be slow.
static SHOWN: Lock<Vec<u32>> = Lock::new(Vec::new());

pub fn size() -> [usize; 2] {
    [&WIDTH, &HEIGHT].map(|size| size.load(Relaxed) as usize)
}

/// The rows of a display can have unused pixels at their end.
fn use_display(address: u64, [width, height]: [u32; 2], row: u32) -> Option<()> {
    let bytes = u64::from(row) * u64::from(height) * PIXEL as u64;
    if address == 0 || width == 0 || height == 0 || row < width {
        return None;
    }
    // SAFETY: the display's memory is there, and nothing else uses it.
    let pixels = unsafe { map_memory(address..address.checked_add(bytes)?) };
    for (place, value) in [(&WIDTH, width), (&HEIGHT, height), (&ROW, row)] {
        place.store(value, Relaxed);
    }
    PIXELS.store(pixels, Relaxed);
    Some(())
}

fn surface(pixels: *mut u32, row: usize) -> Option<Surface<'static>> {
    let size = size();
    if pixels.is_null() {
        return None;
    }
    // SAFETY: both the display and the picture that the desktop draws have this many pixels. Until the desktop starts,
    // the console draws, one line at a time, and afterwards only the desktop does.
    let pixels = unsafe { core::slice::from_raw_parts_mut(pixels, row * size[1]) };
    Surface::new(pixels, size, row)
}

fn display() -> Option<Surface<'static>> {
    surface(PIXELS.load(Relaxed), ROW.load(Relaxed) as usize)
}

fn back() -> Option<&'static [u32]> {
    let back = BACK.load(Relaxed);
    let [width, height] = size();
    // SAFETY: as in `surface`.
    (!back.is_null()).then(|| unsafe { core::slice::from_raw_parts(back, width * height) })
}

fn draw(run: impl FnOnce(&mut Surface)) {
    let back = BACK.load(Relaxed);
    let surface = if back.is_null() { display() } else { surface(back, size()[0]) };
    let [left, top, right, bottom] = CLIP.each_ref().map(|edge| edge.load(Relaxed));
    if let Some(surface) = surface {
        run(&mut surface.clipped(Rect::between([left, top], [right, bottom])));
    }
}

fn paint_bands(pixels: &mut [u32], [width, height]: [usize; 2], row: usize) {
    const COLORS: [u32; 8] = [0x000000, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF, 0xFFFFFF];
    if let Some(mut surface) = Surface::new(pixels, [width, height], row) {
        surface.paint(Rect::EVERYTHING, |x, _| Some(COLORS[x * COLORS.len() / width]));
    }
}

pub fn fill(area: Rect, color: u32) {
    draw(|surface| surface.fill(area, color));
}

pub fn glyph(x: i32, y: i32, character: u8, color: u32, background: u32) {
    draw(|surface| surface.glyph(x, y, character, color, Some(background)));
}

fn set_clip(edges: [i32; 4]) {
    CLIP.iter().zip(edges).for_each(|(edge, value)| edge.store(value, Relaxed));
}

fn show_changes() {
    let (Some(back), Some(mut display)) = (back(), display()) else { return };
    let mut shown = core::mem::take(&mut *SHOWN.lock());
    if shown.len() == back.len() {
        display.copy_changes(back, &mut shown);
    } else {
        display.copy_part(back, Rect::EVERYTHING);
        shown = Vec::new();
        if shown.try_reserve_exact(back.len()).is_ok() {
            shown.extend_from_slice(back);
        }
    }
    *SHOWN.lock() = shown;
}

export! {
    fn fb_width() -> c_int { size()[0] as c_int }
    fn fb_height() -> c_int { size()[1] as c_int }
    fn fb_init_mb(address: u64, width: c_int, height: c_int, row_bytes: c_int, bits: c_int) -> c_int {
        let numbers = [width, height, row_bytes].map(|number| u32::try_from(number).unwrap_or(0));
        let [width, height, row_bytes] = numbers;
        let is_known = bits == 32 && row_bytes.is_multiple_of(PIXEL as u32);
        let used = is_known.then(|| use_display(address, [width, height], row_bytes / PIXEL as u32)).flatten();
        if used.is_some() { 0 } else { -1 }
    }
    fn fb_pixel(x: c_int, y: c_int, color: u32) { draw(|surface| surface.set_pixel(x, y, color)); }
    fn fb_get_pixel(x: c_int, y: c_int) -> u32 {
        let mut color = 0;
        draw(|surface| color = surface.pixel(x, y).unwrap_or(0));
        color
    }
    fn fb_fill_rect(x: c_int, y: c_int, width: c_int, height: c_int, color: u32) {
        fill(Rect::new(x, y, width, height), color);
    }
    fn fb_set_clip(left: c_int, top: c_int, right: c_int, bottom: c_int) { set_clip([left, top, right, bottom]) }
    fn fb_reset_clip() { set_clip([0, 0, i32::MAX, i32::MAX]) }
    fn fb_glyph_fg(x: c_int, y: c_int, character: c_char, color: u32) {
        draw(|surface| surface.glyph(x, y, character.cast_unsigned(), color, None));
    }
    fn fb_present() { show_changes() }
    fn fb_present_rect(x: c_int, y: c_int, width: c_int, height: c_int) {
        if let (Some(back), Some(mut display)) = (back(), display()) {
            display.copy_part(back, Rect::new(x, y, width, height));
        }
    }
}

export! {
    unsafe fn fb_set_target(pixels: *mut u32) { BACK.store(pixels, Relaxed); }
    unsafe fn fb_text(x: c_int, y: c_int, text: *const c_char, color: u32, scale: c_int) {
        draw(|surface| surface.text(x, y, CStr::from_ptr(text).to_bytes(), color, scale));
    }
    unsafe fn fb_blit_scaled(x: c_int, y: c_int, picture: *const u32, width: c_int, height: c_int, scale: c_int) {
        let [width, height, scale] = [width, height, scale].map(|number| number.max(0) as usize);
        let picture = core::slice::from_raw_parts(picture, width * height);
        draw(|surface| surface.copy_picture(x, y, picture, [width, height], scale));
    }
    unsafe fn fb_save_png(name: *const c_char) -> c_int {
        if save_screen(CStr::from_ptr(name).to_bytes(), true).is_some() { 0 } else { -1 }
    }
}
