use capi::export;

use crate::bindings::timer_wait;
use crate::port::Port;

const PIT_HZ: u32 = 1_193_182;
const PIT_CHANNEL_2_SQUARE_WAVE: u8 = 0xB6;
const GATE_AND_SPEAKER: u8 = 0x03;
const TICKS_PER_SECOND: u32 = 100;
const CHIME_HZ: [u32; 4] = [523, 659, 784, 1047];
const CHIME_NOTE_MS: u32 = 90;

// SAFETY: these are the PC's timer channel 2 and speaker gate, which only this module uses for sound.
const PIT_COMMAND: Port<u8> = unsafe { Port::new(0x43) };
// SAFETY: as above.
const PIT_CHANNEL_2: Port<u8> = unsafe { Port::new(0x42) };
// SAFETY: as above.
const SPEAKER_GATE: Port<u8> = unsafe { Port::new(0x61) };

fn divisor(hz: u32) -> u16 {
    u16::try_from(PIT_HZ / hz).unwrap_or(u16::MAX)
}

fn wait_ticks(ms: u32) -> u64 {
    u64::from(ms / (1000 / TICKS_PER_SECOND)) + 1
}

fn off() {
    SPEAKER_GATE.write(SPEAKER_GATE.read() & !GATE_AND_SPEAKER);
}

fn tone(hz: u32) {
    if hz == 0 {
        return off();
    }
    let [low, high] = divisor(hz).to_le_bytes();
    PIT_COMMAND.write(PIT_CHANNEL_2_SQUARE_WAVE);
    PIT_CHANNEL_2.write(low);
    PIT_CHANNEL_2.write(high);
    SPEAKER_GATE.write(SPEAKER_GATE.read() | GATE_AND_SPEAKER);
}

fn play(hz: u32, ms: u32) {
    tone(hz);
    // SAFETY: waiting only needs the timer interrupt, which runs before the first sound.
    unsafe { timer_wait(wait_ticks(ms)) };
    off();
}

export! {
    fn speaker_tone(hz: u32) { tone(hz) }
    fn speaker_off() { off() }
    fn beep(hz: u32, ms: u32) { play(hz, ms) }
    fn speaker_chime() { CHIME_HZ.iter().for_each(|&hz| play(hz, CHIME_NOTE_MS)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divisor_matches_the_pitch() {
        assert_eq!(divisor(523), 2281);
        assert_eq!(divisor(1047), 1139);
    }

    #[test]
    fn a_pitch_below_the_timer_range_plays_the_lowest_one() {
        assert_eq!(divisor(18), u16::MAX);
        assert_eq!(divisor(1), u16::MAX);
        assert_eq!(divisor(19), 62799);
    }

    #[test]
    fn short_notes_still_wait_one_tick() {
        assert_eq!(wait_ticks(0), 1);
        assert_eq!(wait_ticks(90), 10);
    }
}
