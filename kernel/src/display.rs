mod bochs;
pub mod console;
mod pictures;
pub mod virtio_gpu;
mod vmware;

use alloc::vec::Vec;
use core::ffi::c_int;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering::Relaxed};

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

fn paint_bands(pixels: &mut [u32], [width, height]: [usize; 2], row: usize) {
    const COLORS: [u32; 8] = [0x000000, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF, 0xFFFFFF];
    if let Some(mut surface) = Surface::new(pixels, [width, height], row) {
        surface.paint(Rect::EVERYTHING, |x, _| Some(COLORS[x * COLORS.len() / width]));
    }
}

fn fill(area: Rect, color: u32) {
    if let Some(mut display) = display() {
        display.fill(area, color);
    }
}

fn glyph(x: i32, y: i32, character: u8, color: u32, background: u32) {
    if let Some(mut display) = display() {
        display.glyph(x, y, character, color, Some(background));
    }
}

pub fn show(picture: &[u32]) {
    let Some(mut display) = display() else { return };
    let mut shown = core::mem::take(&mut *SHOWN.lock());
    if shown.len() == picture.len() {
        display.copy_changes(picture, &mut shown);
    } else {
        display.copy_part(picture, Rect::EVERYTHING);
        shown = Vec::new();
        if shown.try_reserve_exact(picture.len()).is_ok() {
            shown.extend_from_slice(picture);
        }
    }
    *SHOWN.lock() = shown;
}

pub fn show_part(picture: &[u32], part: Rect) {
    if let Some(mut display) = display() {
        display.copy_part(picture, part);
    }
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
}
