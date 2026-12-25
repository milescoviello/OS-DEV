use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::ffi::{c_int, c_void};
use core::hint::{black_box, spin_loop};

use capi::export;
use crypto::chacha20poly1305::keystream;
use crypto::sha2::Sha256;

use crate::cpu::time_stamp;
use crate::lock::Lock;
use crate::log;

const HAS_RDRAND: u32 = 1 << 30;
const HAS_RDSEED: u32 = 1 << 18;
const MOST_TRIES: usize = 64;
const SEED_WORDS: usize = 8;
const REFRESH_WORDS: usize = 4;
const BYTES_PER_SEED: usize = 16 << 10;

type Key = [u8; 32];

#[derive(Clone, Copy)]
enum Source {
    Seed,
    Random,
    Jitter,
}

struct Generator {
    key: Key,
    source: Source,
    given: usize,
    is_seeded: bool,
}

static GENERATOR: Lock<Generator> =
    Lock::new(Generator { key: [0; 32], source: Source::Jitter, given: 0, is_seeded: false });

impl Source {
    fn find() -> Self {
        if __cpuid_count(7, 0).ebx & HAS_RDSEED != 0 {
            Self::Seed
        } else if __cpuid(1).ecx & HAS_RDRAND != 0 {
            Self::Random
        } else {
            Self::Jitter
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Seed => "RDSEED hardware entropy",
            Self::Random => "RDRAND hardware entropy",
            Self::Jitter => "TSC jitter (no RDRAND/RDSEED)",
        }
    }

    fn word(self) -> u64 {
        match self {
            Self::Seed => hardware_word(rdseed),
            Self::Random => hardware_word(rdrand),
            Self::Jitter => None,
        }
        .unwrap_or_else(jitter)
    }
}

macro_rules! instruction {
    ($name:ident, $mnemonic:literal) => {
        fn $name() -> Option<u64> {
            let (value, is_ready): (u64, u8);
            // SAFETY: only called on CPUs that have the instruction, and it changes nothing else.
            unsafe {
                core::arch::asm!(concat!($mnemonic, " {}"), "setc {}", out(reg) value, out(reg_byte) is_ready,
                    options(nomem, nostack));
            }
            (is_ready != 0).then_some(value)
        }
    };
}

instruction!(rdseed, "rdseed");
instruction!(rdrand, "rdrand");

/// The hardware can run dry for a moment when several CPUs ask at once.
fn hardware_word(read: fn() -> Option<u64>) -> Option<u64> {
    (0..MOST_TRIES).find_map(|_| {
        read().or_else(|| {
            spin_loop();
            None
        })
    })
}

/// Interrupts, caches and other CPUs change how long a loop takes by a few cycles, and those are what this collects.
fn jitter() -> u64 {
    (0..64).fold(time_stamp(), |collected, _| {
        (0..=collected & 7).for_each(|turn| {
            black_box(turn);
        });
        collected.rotate_left(1) ^ time_stamp()
    })
}

impl Generator {
    fn seed(&mut self, words: usize) {
        let mut hash = Sha256::default();
        hash.update(&self.key);
        (0..words).for_each(|_| hash.update(&self.source.word().to_le_bytes()));
        self.key = hash.finish();
        self.given = 0;
    }

    fn start(&mut self) {
        self.source = Source::find();
        self.seed(SEED_WORDS);
        self.is_seeded = true;
    }

    /// Each block replaces the key first, so a key that leaks later does not give away earlier numbers.
    fn fill(&mut self, out: &mut [u8]) {
        if !self.is_seeded {
            self.start();
        }
        for part in out.chunks_mut(32) {
            let mut block = [0; 64];
            keystream(&mut block, &self.key, 0, &[0; 12]);
            let (key, numbers) = block.split_at(32);
            self.key.copy_from_slice(key);
            part.copy_from_slice(&numbers[..part.len()]);
            self.given += part.len();
            if self.given >= BYTES_PER_SEED {
                self.seed(REFRESH_WORDS);
            }
        }
    }
}

pub fn fill(out: &mut [u8]) {
    // A long request goes in parts, because interrupts are off while the generator is locked.
    out.chunks_mut(4096).for_each(|part| GENERATOR.lock().fill(part));
}

export! {
    fn random_init() {
        let mut generator = GENERATOR.lock();
        generator.start();
        let name = generator.source.name();
        drop(generator);
        log!("[ ok ] random: CSPRNG seeded ({name}) -> /dev/random, /dev/urandom, getrandom");
    }
}

export! {
    unsafe fn random_bytes(out: *mut c_void, len: usize) -> c_int {
        fill(capi::memory::zeroed(out.cast(), len));
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_other_numbers_on_every_call() {
        let new = || Generator { key: [7; 32], source: Source::Jitter, given: 0, is_seeded: true };
        let (mut first, mut second) = (new(), new());
        let (mut a, mut b) = ([0; 100], [0; 100]);
        first.fill(&mut a);
        second.fill(&mut b);
        assert_eq!(a, b);
        first.fill(&mut a);
        assert_ne!(a, b);
        assert_ne!(first.key, [7; 32]);
    }
}
