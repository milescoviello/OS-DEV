use core::hint::spin_loop;

use crate::port::Port;

pub const HZ: u32 = 1_193_182;
const ONE_SHOT: u8 = 0xB0;
const GATE: u8 = 0x01;
const GATE_AND_SPEAKER: u8 = 0x03;
const IS_DONE: u8 = 0x20;
const MOST_POLLS: u32 = 20_000_000;

// SAFETY: these are the PC's timer channel 2 and speaker gate, which only the speaker and the start-up of the other
// CPUs use, and that ends before the first sound.
pub const COMMAND: Port<u8> = unsafe { Port::new(0x43) };
// SAFETY: as above.
pub const CHANNEL_2: Port<u8> = unsafe { Port::new(0x42) };
// SAFETY: as above.
pub const SPEAKER_GATE: Port<u8> = unsafe { Port::new(0x61) };

/// Works before the timer interrupt does.
pub fn wait_us(us: u32) {
    let count = (u64::from(us) * u64::from(HZ) / 1_000_000).clamp(1, 0xFFFF) as u16;
    let [low, high] = count.to_le_bytes();
    let gate = SPEAKER_GATE.read() & !GATE_AND_SPEAKER;
    SPEAKER_GATE.write(gate);
    COMMAND.write(ONE_SHOT);
    CHANNEL_2.write(low);
    CHANNEL_2.write(high);
    SPEAKER_GATE.write(gate | GATE);
    let _ = (0..MOST_POLLS).take_while(|_| SPEAKER_GATE.read() & IS_DONE == 0).map(|_| spin_loop()).count();
}
