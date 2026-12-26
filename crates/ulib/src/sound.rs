use crate::calls::{ask, call};
use crate::files::with_name;
use abi::{SYS_audiostop, SYS_beep, SYS_pcm, SYS_pcm_stream, SYS_playbg};

pub const SAMPLES_PER_SECOND: u32 = 48_000;

pub fn beep(hertz: u32, ms: u32) {
    ask(SYS_beep, [hertz.into(), ms.into()]);
}

pub fn play_file(name: &[u8]) -> bool {
    // SAFETY: the kernel only reads the name.
    with_name(name, |name| unsafe { call(SYS_playbg, [name, 0, 0, 0, 0, 0]) }) == Some(0)
}

pub fn stop() {
    ask(SYS_audiostop, []);
}

pub fn play_samples(samples: &[i16]) {
    // SAFETY: the kernel only reads the samples.
    unsafe { call(SYS_pcm, [samples.as_ptr().addr() as u64, samples.len() as u64 / 2, 0, 0, 0, 0]) };
}

pub fn add_to_stream(frames: &[[i16; 2]]) {
    // SAFETY: the kernel only reads the frames.
    unsafe { call(SYS_pcm_stream, [frames.as_ptr().addr() as u64, frames.len() as u64, 0, 0, 0, 0]) };
}
