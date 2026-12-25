use capi::export;

use crate::task;
use crate::timer::{self, pit};

const PIT_CHANNEL_2_SQUARE_WAVE: u8 = 0xB6;
const GATE_AND_SPEAKER: u8 = 0x03;
const TICKS_PER_SECOND: u32 = 100;
const CHIME_HZ: [u32; 4] = [523, 659, 784, 1047];
const CHIME_NOTE_MS: u32 = 90;

fn divisor(hz: u32) -> u16 {
    u16::try_from(pit::HZ / hz).unwrap_or(u16::MAX)
}

fn wait_ticks(ms: u32) -> u64 {
    u64::from(ms / (1000 / TICKS_PER_SECOND)) + 1
}

fn off() {
    pit::SPEAKER_GATE.write(pit::SPEAKER_GATE.read() & !GATE_AND_SPEAKER);
}

fn tone(hz: u32) {
    if hz == 0 {
        return off();
    }
    let [low, high] = divisor(hz).to_le_bytes();
    pit::COMMAND.write(PIT_CHANNEL_2_SQUARE_WAVE);
    pit::CHANNEL_2.write(low);
    pit::CHANNEL_2.write(high);
    pit::SPEAKER_GATE.write(pit::SPEAKER_GATE.read() | GATE_AND_SPEAKER);
}

fn play(hz: u32, ms: u32) {
    tone(hz);
    task::sleep_ms(wait_ticks(ms) * timer::TICK_MS);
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
