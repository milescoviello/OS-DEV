use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use desktop::wallpaper::{draw, fit, stretched};
use draw::{Rect, Surface};
use image::Image;

use crate::display;
use crate::lock::{TaskLock, with_interrupts};
use crate::native_calls::packed_files::read_start;

const UNKNOWN: u32 = 0x050208;
const LARGEST_FILE: usize = 512 << 10;

static WALLPAPER: TaskLock<Vec<u32>> = TaskLock::new(Vec::new());
static HAS_CHANGED: AtomicBool = AtomicBool::new(false);

fn load(path: &[u8]) -> Option<Image> {
    image::decode(&read_start(path, LARGEST_FILE)?)
}

fn replace(picture: Vec<u32>) {
    let before = with_interrupts(|| core::mem::replace(&mut *WALLPAPER.lock(), picture));
    drop(before);
    HAS_CHANGED.store(true, Relaxed);
}

pub fn start() -> Option<()> {
    replace(draw(display::size())?);
    Some(())
}

pub fn set(path: &[u8]) -> Option<()> {
    let Image { width, height, rgba } = load(path)?;
    replace(stretched(&rgba, [width, height], display::size())?);
    Some(())
}

pub fn take_change() -> bool {
    HAS_CHANGED.swap(false, Relaxed)
}

pub fn copy_to(scene: &mut Surface, part: Rect) {
    let wallpaper = WALLPAPER.lock();
    let [width, height] = display::size();
    if wallpaper.len() == width * height {
        scene.copy_part(&wallpaper, part);
    }
}

pub fn color_at(x: i32, y: i32) -> u32 {
    let [width, height] = display::size();
    let place = usize::try_from(x).ok().zip(usize::try_from(y).ok()).filter(|&(x, y)| x < width && y < height);
    place.and_then(|(x, y)| WALLPAPER.lock().get(y * width + x).copied()).unwrap_or(UNKNOWN)
}

pub fn load_picture(path: &[u8], out: &mut [u32], room: [usize; 2]) -> Option<[usize; 2]> {
    let Image { width, height, rgba } = load(path)?;
    fit(&rgba, [width, height], out, room)?;
    Some([width, height])
}
