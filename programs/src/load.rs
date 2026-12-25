use alloc::vec::Vec;

pub fn numbers(text: &[u8]) -> impl Iterator<Item = i64> {
    let digits = text.split(|byte| !byte.is_ascii_digit()).filter(|digits| !digits.is_empty());
    digits.map(|digits| {
        digits.iter().fold(0_i64, |number, digit| number.wrapping_mul(10).wrapping_add((digit - b'0').into()))
    })
}

pub fn read(name: &str) -> Vec<u8> {
    const MOST_BYTES: usize = 4096;
    ulib::files::read_start(name, MOST_BYTES).unwrap_or_default()
}

#[derive(Clone, Copy, Default)]
pub struct Processor {
    busy: i64,
    total: i64,
}

impl Processor {
    pub fn update(&mut self, times: &[u8]) -> i32 {
        let mut times = numbers(times);
        let busy: i64 = times.by_ref().take(3).sum();
        let total = busy + times.next().unwrap_or(0);
        let passed = total - self.total;
        let share = if self.total > 0 && passed > 0 { (busy - self.busy) * 100 / passed } else { 0 };
        *self = Self { busy, total };
        share.clamp(0, 100) as i32
    }
}

pub struct Memory {
    pub percent: i32,
    pub used_kib: i64,
    pub total_kib: i64,
}

impl Memory {
    pub fn now() -> Self {
        let text = read("/proc/meminfo");
        let mut numbers = numbers(&text);
        let total_kib = numbers.next().unwrap_or(0);
        let used_kib = numbers.nth(1).unwrap_or(0);
        let percent = if total_kib > 0 { used_kib * 100 / total_kib } else { 0 };
        Self { percent: percent.clamp(0, 100) as i32, used_kib, total_kib }
    }
}
