#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::write;
use ulib::keys::ESCAPE;
use ulib::{clear, files, poll_key, print, set_color, sleep_ms, sound};

fn find_songs() -> Vec<Vec<u8>> {
    const MOST_BYTES: usize = 8192;
    const LONGEST_NAME: usize = 15;
    const MOST_SONGS: usize = 9;
    let list = files::list(MOST_BYTES);
    let names = list.split(|&byte| byte == b'\n').filter_map(|line| {
        let name = line.trim_ascii_start().split(|&byte| byte == b' ').next()?;
        let is_song = name.last_chunk::<4>().is_some_and(|end| end.eq_ignore_ascii_case(b".wav"));
        (is_song && name.len() <= LONGEST_NAME).then(|| name.into())
    });
    names.take(MOST_SONGS).collect()
}

fn show(songs: &[Vec<u8>], playing: Option<usize>) {
    clear();
    print!(in Cyan, "  == Jukebox ==   real .WAV playback (AC'97)\n\n");
    set_color(Green);
    if songs.is_empty() {
        print!("  (no .WAV files on disk)\n");
    }
    for (index, song) in songs.iter().enumerate() {
        let is_playing = playing == Some(index);
        set_color(if is_playing { Yellow } else { Green });
        print!("  {}) ", index + 1);
        write(song);
        print!("{}\n", if is_playing { " <<" } else { "" });
    }
    print!(in Green, "\n  [1-9] play   [s] stop   [q] quit (music keeps playing)\n");
}

fn run() {
    let songs = find_songs();
    show(&songs, None);
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return,
            Some(b's') => {
                sound::stop();
                show(&songs, None);
            }
            Some(key @ b'1'..=b'9') => {
                let index = usize::from(key - b'1');
                if songs.get(index).is_some_and(|song| sound::play_file(song)) {
                    show(&songs, Some(index));
                }
            }
            Some(_) => {}
            None => sleep_ms(30),
        }
    }
}

ulib::main!(run);
