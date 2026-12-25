use alloc::vec::Vec;
use core::ffi::c_int;

use super::{Arguments, calls};
use crate::audio::{self, Frame};
use crate::bindings::{desktop_load_image, desktop_set_wallpaper, fb_save_bmp, fb_save_bmp_buf, fb_save_png, termios};
use crate::processes::{screen, waiting_windows};
use crate::window::{self, reading, settings};
use crate::{speaker, user};

const PIXEL: usize = 4;

fn play_file(a: &Arguments, play: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
    const LARGEST: usize = 8 << 20;
    let file = super::packed_files::read_start(a.path(0)?.bytes(), LARGEST)?;
    play(&file)
}

fn sound(a: &Arguments) -> Option<Vec<Frame>> {
    let count = a.small_len(1).unwrap_or(0);
    let bytes = a.input(0, count * size_of::<Frame>())?;
    let mut frames = Vec::new();
    frames.try_reserve_exact(count).ok()?;
    let sample = |[low, high]: [u8; 2]| i16::from_le_bytes([low, high]);
    frames.extend(bytes.as_chunks().0.iter().map(|&[a, b, c, d]| [sample([a, b]), sample([c, d])]));
    Some(frames)
}

fn save_screen(a: &Arguments) -> Option<c_int> {
    let path = a.path(0)?;
    let is_png = path.bytes().last_chunk().is_some_and(|end: &[u8; 4]| end.eq_ignore_ascii_case(b".png"));
    let name = path.as_c().as_ptr();
    // SAFETY: the name is a C string.
    Some(unsafe { if is_png { fb_save_png(name) } else { fb_save_bmp(name) } })
}

fn save_picture(a: &Arguments) -> Option<c_int> {
    const MOST_PIXELS: usize = 4_000_000;
    let size = |at| a.small_len(at).filter(|&size| size > 0);
    let pixels = size(2)?.checked_mul(size(3)?).filter(|&pixels| pixels <= MOST_PIXELS)?;
    let (path, picture) = (a.path(0)?, a.input(1, pixels * PIXEL)?);
    // SAFETY: the name is a C string, and the program has this many pixels there.
    Some(unsafe { fb_save_bmp_buf(path.as_c().as_ptr(), picture.as_ptr().cast(), a.int(2), a.int(3)) })
}

/// The room is one number: the columns in its upper half and the rows in the lower one.
fn load_picture(a: &Arguments) -> Option<c_int> {
    let (columns, rows) = (a.len(2) >> 16 & 0xFFFF, a.len(2) & 0xFFFF);
    let path = a.path(0).filter(|_| columns > 0 && rows > 0)?;
    let out = a.output(1, columns * rows * PIXEL)?.as_mut_ptr().cast();
    a.can_write::<[c_int; 2]>(3)?;
    let mut size = [0; 2];
    // SAFETY: the name is a C string, and both pictures have the room that these sizes say.
    let result =
        unsafe { desktop_load_image(path.as_c().as_ptr(), out, columns as c_int, rows as c_int, size.as_mut_ptr()) };
    a.write(3, size)?;
    Some(result)
}

fn copy_from_clipboard(a: &Arguments) -> Option<usize> {
    let mut copy = [0; window::MOST_IN_CLIPBOARD];
    let len = window::read_clipboard(&mut copy);
    let out = a.output(0, a.small_len(1)?)?;
    let len = len.min(out.len().checked_sub(1)?);
    out[..len].copy_from_slice(&copy[..len]);
    out[len] = 0;
    Some(len)
}

fn copy_to_clipboard(a: &Arguments) -> Option<()> {
    let mut copy = [0; window::MOST_IN_CLIPBOARD];
    let len = a.small_len(1)?.min(copy.len());
    user::read(a.word(0), &mut copy[..len]).then(|| window::write_clipboard(&copy[..len]))
}

fn glyphs(a: &Arguments) -> Option<usize> {
    static GLYPHS: [[u8; 16]; 128] = font::both_halves()[0];
    let glyphs = GLYPHS.as_flattened();
    (a.small_len(2)? >= glyphs.len() && user::write(a.word(1), glyphs)).then_some(glyphs.len())
}

fn set_wallpaper(a: &Arguments) -> Option<c_int> {
    // SAFETY: the name is a C string.
    Some(unsafe { desktop_set_wallpaper(a.path(0)?.as_c().as_ptr()) })
}

calls! {
    SYS_clear STDIO |_a| => window::sys_clear();
    SYS_setcolor STDIO |a| => window::setcolor(a.int(0));
    SYS_caret STDIO |a| => window::set_caret(a.int(0));
    SYS_pollkey STDIO |_a| => reading::sys_pollkey();
    SYS_history STDIO |a| => { let process = a.process?; a.print(1, a.small_len(2)?, |out| reading::print_history(process, out))? };
    SYS_tcgetattr STDIO |a| => a.write(0, settings::line_mode())?;
    SYS_tcsetattr STDIO |a| => settings::set_line_mode(a.read::<termios>(0)?);
    SYS_tcflush STDIO |a| => settings::tcflush(a.int(0));
    SYS_tcdrain STDIO |_a| => settings::tcdrain();
    SYS_clip_get GFX |a| => copy_from_clipboard(a)?;
    SYS_clip_set GFX |a| => copy_to_clipboard(a)?;
    SYS_gfx_init GFX |a| => screen::gfx_init(a.int(0), a.int(1));
    SYS_gfx_blit GFX |a| => screen::show(a.process?, a.word(0))?;
    SYS_setkbmode STDIO |a| => screen::set_rawkb(a.int(0));
    SYS_getkbevent STDIO |_a| => screen::sys_getkbevent();
    SYS_mouse STDIO |_a| => screen::get_mouse();
    SYS_mouse_rel STDIO |_a| => screen::get_mouse_rel();
    SYS_browse INET |a| => waiting_windows::open_page(&a.text(0)?);
    SYS_font GFX |a| => glyphs(a)?;
    SYS_loadimg GFX |a| => load_picture(a)?;
    SYS_savebmp WPATH |a| => save_picture(a)?;
    SYS_screenshot WPATH |a| => save_screen(a)?;
    SYS_setwall WPATH |a| => set_wallpaper(a)?;
    SYS_beep STDIO waits |a| => speaker::play(a.word(0) as u32, a.word(1) as u32);
    SYS_pcm GFX waits |a| => audio::play(&sound(a)?)?;
    SYS_pcm_stream GFX |a| => audio::write(&sound(a)?);
    SYS_pcm_avail GFX |_a| => audio::audio_stream_avail();
    SYS_playwav GFX waits |a| => play_file(a, audio::play_file)?;
    SYS_playbg GFX waits |a| => play_file(a, audio::play_music)?;
    SYS_audiostop GFX |_a| => audio::audio_stop_bg();
}
