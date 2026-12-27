use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

use super::Frame;

pub const LOUDEST: u8 = 100;
const STEP: u8 = 5;

static VOLUME: AtomicU8 = AtomicU8::new(LOUDEST);
static IS_MUTED: AtomicBool = AtomicBool::new(false);
static CHANGES: AtomicU32 = AtomicU32::new(0);

pub fn get() -> u8 {
    VOLUME.load(Relaxed)
}

pub fn set(volume: u8) {
    VOLUME.store(volume.min(LOUDEST), Relaxed);
    note_change();
}

fn note_change() {
    CHANGES.fetch_add(1, Relaxed);
    crate::desktop::wake();
}

pub fn changes() -> u32 {
    CHANGES.load(Relaxed)
}

pub fn is_muted() -> bool {
    IS_MUTED.load(Relaxed)
}

pub fn mute(is_muted: bool) {
    IS_MUTED.store(is_muted, Relaxed);
    note_change();
}

pub fn raise() {
    mute(false);
    set(get().saturating_add(STEP));
}

pub fn lower() {
    set(get().saturating_sub(STEP));
}

pub fn ask(wish: &[u8]) -> Option<()> {
    let wish = str::from_utf8(wish).ok()?;
    match wish.as_bytes().first()? {
        _ if wish == "mute" || wish == "unmute" => mute(wish == "mute"),
        b'+' => set(get().saturating_add(wish[1..].parse().ok()?)),
        b'-' => set(get().saturating_sub(wish[1..].parse().ok()?)),
        _ => set(wish.parse().ok().filter(|&volume| volume <= LOUDEST)?),
    }
    Some(())
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    writeln!(out, "{}{}", get(), if is_muted() { " muted" } else { "" })
}

/// Half of the way sounds half as loud with the third power, which is why most mixers use it.
fn gain(volume: u8) -> i64 {
    i64::from(volume).pow(3)
}

pub struct Gain(i64);

impl Gain {
    pub fn now() -> Self {
        Self(if is_muted() { 0 } else { gain(get()) })
    }

    pub fn apply(&self, sums: [i32; 2]) -> Frame {
        let most = gain(LOUDEST);
        sums.map(|sum| (i64::from(sum) * self.0 / most).clamp(i16::MIN.into(), i16::MAX.into()) as i16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sum_is_cut_and_not_wrapped() {
        let loudest = Gain(gain(LOUDEST));
        assert_eq!(loudest.apply([12_345, -7]), [12_345, -7]);
        assert_eq!(loudest.apply([60_000, -60_000]), [i16::MAX, i16::MIN]);
        assert_eq!(Gain(gain(50)).apply([8000, -8000]), [1000, -1000]);
        assert_eq!(Gain(gain(0)).apply([8000, -8000]), [0, 0]);
    }
}
