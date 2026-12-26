use alloc::vec::Vec;
use core::ffi::c_int;

use super::{Arguments, calls};
use crate::audio::{self, Frame};
use crate::desktop::wallpaper;
use crate::processes::{screen, waiting_windows};
use crate::window::{self, reading, settings};
use crate::{display, speaker, user};
use abi::termios;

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

fn save_screen(a: &Arguments) -> Option<()> {
    let path = a.path(0)?;
    let is_png = path.bytes().last_chunk().is_some_and(|end: &[u8; 4]| end.eq_ignore_ascii_case(b".png"));
    display::save_screen(path.bytes(), is_png)
}

fn save_picture(a: &Arguments) -> Option<()> {
    const MOST_PIXELS: usize = 4_000_000;
    let size = |at| a.small_len(at).filter(|&size| size > 0);
    let (width, height) = (size(2)?, size(3)?);
    let pixels = width.checked_mul(height).filter(|&pixels| pixels <= MOST_PIXELS)?;
    let path = a.path(0)?;
    let picture = a.input(1, pixels * PIXEL)?;
    let picture = picture.as_chunks().0;
    display::save_picture(path.bytes(), [width, height], |x, y| u32::from_le_bytes(picture[y * width + x]))
}

/// The room is one number: the columns in its upper half and the rows in the lower one.
fn load_picture(a: &Arguments) -> Option<c_int> {
    let (columns, rows) = (a.len(2) >> 16 & 0xFFFF, a.len(2) & 0xFFFF);
    let path = a.path(0).filter(|_| columns > 0 && rows > 0)?;
    let mut out = a.output(1, columns * rows * PIXEL)?;
    a.can_write::<[c_int; 2]>(3)?;
    // SAFETY: every byte of a pixel is a plain number.
    let (_, pixels, _) = unsafe { out.align_to_mut::<u32>() };
    let size = wallpaper::load_picture(path.bytes(), pixels, [columns, rows]);
    out.give(columns * rows * PIXEL)?;
    a.write(3, size.unwrap_or_default().map(|size| size as c_int))?;
    size.map(|_| 0)
}

fn copy_from_clipboard(a: &Arguments) -> Option<usize> {
    let mut copy = [0; window::MOST_IN_CLIPBOARD];
    let len = window::read_clipboard(&mut copy);
    let len = len.min(a.small_len(1)?.checked_sub(1)?);
    a.write_text(0, &copy[..len]).then_some(len)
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

fn set_wallpaper(a: &Arguments) -> Option<()> {
    wallpaper::set(a.path(0)?.bytes())
}

calls! {
    SYS_clear STDIO |_a| => window::clear_own();
    SYS_setcolor STDIO |a| => window::setcolor(a.int(0));
    SYS_caret STDIO |a| => window::set_caret(a.int(0));
    SYS_pollkey STDIO |_a| => reading::poll_key();
    SYS_history STDIO |a| => { let process = a.process?; a.print(1, a.small_len(2)?, |out| reading::print_history(process, out))? };
    SYS_tcgetattr STDIO |a| => a.write(0, settings::line_mode())?;
    SYS_tcsetattr STDIO |a| => settings::set_line_mode(a.read::<termios>(0)?);
    SYS_tcflush STDIO |a| => settings::tcflush(a.int(0));
    SYS_tcdrain STDIO |_a| => settings::tcdrain();
    SYS_clip_get GFX |a| => copy_from_clipboard(a)?;
    SYS_clip_set GFX |a| => copy_to_clipboard(a)?;
    SYS_gfx_init GFX |a| => screen::gfx_init(a.int(0), a.int(1));
    SYS_gfx_blit GFX |a| => screen::show(a.process?, a.word(0))?;
    SYS_gfx_room GFX |_a| => screen::room();
    SYS_setkbmode STDIO |a| => screen::set_rawkb(a.int(0));
    SYS_getkbevent STDIO |_a| => screen::next_key_event();
    SYS_mouse STDIO |_a| => screen::get_mouse();
    SYS_mouse_rel STDIO |_a| => screen::get_mouse_rel();
    SYS_wheel STDIO |_a| => screen::take_wheel_turns();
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
