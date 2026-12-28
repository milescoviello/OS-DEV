use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub leaf: u32,
    pub index: u32,
    pub flags: u32,
    pub registers: [u32; 4],
}

pub const HAS_INDEX: u32 = 1;

const EAX: usize = 0;
const EBX: usize = 1;
const ECX: usize = 2;
const EDX: usize = 3;

const FEATURES: u32 = 1;
const CACHES: u32 = 4;
const POWER: u32 = 6;
const MORE_FEATURES: u32 = 7;
const STATE: u32 = 0xD;
const HYPERVISOR: u32 = 0x4000_0000;
const EXTENDED: u32 = 0x8000_0000;

const AVX: u64 = 1 << 2;
const AVX_512: u64 = 0xE0;

const fn bits(numbers: &[u32]) -> u32 {
    let (mut mask, mut at) = (0, 0);
    while at < numbers.len() {
        mask |= 1 << numbers[at];
        at += 1;
    }
    mask
}

const BASIC_ECX: u32 = bits(&[0, 1, 9, 13, 17, 19, 20, 22, 23, 25, 30]);
const BASIC_ECX_WITH_AVX: u32 = bits(&[12, 28, 29]);
const BASIC_EDX: u32 = bits(&[0, 1, 2, 3, 4, 5, 6, 8, 9, 11, 12, 13, 15, 16, 17, 19, 23, 24, 25, 26, 27]);
const MORE_EBX: u32 = bits(&[0, 3, 7, 8, 9, 10, 18, 19, 20, 23, 24, 29]);
const MORE_EBX_WITH_AVX: u32 = bits(&[5]);
const MORE_EBX_WITH_AVX_512: u32 = bits(&[16, 17, 21, 28, 30, 31]);
const MORE_ECX: u32 = bits(&[2, 8, 22, 27, 28]);
const MORE_ECX_WITH_AVX: u32 = bits(&[9, 10]);
const MORE_ECX_WITH_AVX_512: u32 = bits(&[1, 6, 11, 12, 14]);
const MORE_EDX: u32 = bits(&[4]);
const STATE_INSTRUCTIONS: u32 = bits(&[0, 1, 2]);
const EXTENDED_ECX: u32 = bits(&[0, 5, 8]);
const EXTENDED_EDX: u32 = bits(&[11, 20, 26, 27, 29]);
const TIMER_NEVER_STOPS: u32 = bits(&[2]);

pub const OSXSAVE: u32 = 1 << 27;
pub const XSAVE: u32 = 1 << 26;
const INVPCID: u32 = 1 << 10;
const RDPID: u32 = 1 << 22;
const RDTSCP: u32 = 1 << 27;

#[derive(Clone, Copy, Debug)]
pub struct Allowed {
    pub state: u64,
    pub invpcid: bool,
    pub rdtscp: bool,
}

struct List<F> {
    ask: F,
    entries: Vec<Entry>,
}

impl<F: Fn(u32, u32) -> [u32; 4]> List<F> {
    fn add(&mut self, leaf: u32, index: Option<u32>, registers: [u32; 4]) -> Option<()> {
        self.entries.try_reserve(1).ok()?;
        let flags = if index.is_some() { HAS_INDEX } else { 0 };
        self.entries.push(Entry { leaf, index: index.unwrap_or(0), flags, registers });
        Some(())
    }

    fn add_masked(&mut self, leaf: u32, index: Option<u32>, masks: [u32; 4]) -> Option<()> {
        let mut registers = (self.ask)(leaf, index.unwrap_or(0));
        registers.iter_mut().zip(masks).for_each(|(register, mask)| *register &= mask);
        self.add(leaf, index, registers)
    }

    fn add_state(&mut self, state: u64) -> Option<()> {
        let mut whole = (self.ask)(STATE, 0);
        (whole[EAX], whole[EDX]) = (state as u32, (state >> 32) as u32);
        self.add(STATE, Some(0), whole)?;
        self.add_masked(STATE, Some(1), [STATE_INSTRUCTIONS, 0, 0, 0])?;
        for part in (2..63).filter(|part| state >> part & 1 != 0) {
            self.add_masked(STATE, Some(part), [u32::MAX, u32::MAX, 0, 0])?;
        }
        Some(())
    }

    fn add_features(&mut self, allowed: Allowed) -> Option<()> {
        let with = |part: u64, mask: u32| if allowed.state & part == part { mask } else { 0 };
        let unless = |is_allowed: bool, mask: u32| if is_allowed { 0 } else { mask };
        let all = u32::MAX;
        let basic_ecx = BASIC_ECX | unless(allowed.state == 0, XSAVE) | with(AVX, BASIC_ECX_WITH_AVX);
        self.add_masked(FEATURES, None, [all, 0x0000_FFFF, basic_ecx, BASIC_EDX])?;
        for index in 0..8 {
            if (self.ask)(CACHES, index)[EAX] & 0x1F == 0 {
                break;
            }
            self.add_masked(CACHES, Some(index), [0x3FFF, all, all, all])?;
        }
        self.add(POWER, None, [TIMER_NEVER_STOPS, 0, 0, 0])?;
        let more_ebx = MORE_EBX | with(AVX, MORE_EBX_WITH_AVX) | with(AVX_512, MORE_EBX_WITH_AVX_512);
        let more_ecx = MORE_ECX | with(AVX, MORE_ECX_WITH_AVX) | with(AVX_512, MORE_ECX_WITH_AVX_512);
        let masks =
            [0, more_ebx & !unless(allowed.invpcid, INVPCID), more_ecx & !unless(allowed.rdtscp, RDPID), MORE_EDX];
        self.add_masked(MORE_FEATURES, Some(0), masks)
    }

    fn add_extended(&mut self, allowed: Allowed) -> Option<()> {
        const LAST: u32 = EXTENDED + 8;
        const NAME: [u32; 3] = [EXTENDED + 2, EXTENDED + 3, EXTENDED + 4];
        let all = u32::MAX;
        self.add(EXTENDED, None, [LAST, 0, 0, 0])?;
        let edx = if allowed.rdtscp { EXTENDED_EDX } else { EXTENDED_EDX & !RDTSCP };
        self.add_masked(EXTENDED + 1, None, [0, 0, EXTENDED_ECX, edx])?;
        NAME.iter().try_for_each(|&leaf| self.add_masked(leaf, None, [all; 4]))?;
        self.add_masked(EXTENDED + 6, None, [0, 0, all, 0])?;
        self.add_masked(EXTENDED + 7, None, [0, 0, 0, 1 << 8])?;
        self.add_masked(EXTENDED + 8, None, [0xFFFF, 0, 0, 0])
    }
}

pub fn supported(ask: impl Fn(u32, u32) -> [u32; 4], allowed: Allowed) -> Option<Vec<Entry>> {
    const SIGNATURE: [u32; 3] =
        [u32::from_le_bytes(*b"KVMK"), u32::from_le_bytes(*b"VMKV"), u32::from_le_bytes(*b"M\0\0\0")];
    let mut list = List { ask, entries: Vec::new() };
    let mut first = (list.ask)(0, 0);
    let last = first[EAX].min(STATE);
    first[EAX] = last;
    list.add(0, None, first)?;
    list.add_features(allowed)?;
    if last >= STATE && allowed.state != 0 {
        list.add_state(allowed.state)?;
    }
    list.add(HYPERVISOR, None, [HYPERVISOR + 1, SIGNATURE[0], SIGNATURE[1], SIGNATURE[2]])?;
    list.add(HYPERVISOR + 1, None, [0; 4])?;
    list.add_extended(allowed)?;
    Some(list.entries)
}

pub fn answer(entries: &[Entry], leaf: u32, index: u32, xsave_is_on: bool, state_bytes: u32) -> [u32; 4] {
    let is_right = |entry: &&Entry| entry.leaf == leaf && (entry.flags & HAS_INDEX == 0 || entry.index == index);
    let Some(entry) = entries.iter().find(is_right) else { return [0; 4] };
    let mut registers = entry.registers;
    if leaf == FEATURES {
        registers[ECX] = registers[ECX] & !OSXSAVE | if xsave_is_on { OSXSAVE } else { 0 };
    }
    if leaf == STATE && index == 0 {
        registers[EBX] = state_bytes;
    }
    registers
}

pub fn state_bytes(entries: &[Entry], state: u64) -> u32 {
    const LEGACY_AND_HEADER: u32 = 512 + 64;
    let parts = entries.iter().filter(|entry| entry.leaf == STATE && entry.index >= 2 && state >> entry.index & 1 != 0);
    parts.map(|part| part.registers[EAX] + part.registers[EBX]).max().unwrap_or(0).max(LEGACY_AND_HEADER)
}

pub fn is_state_possible(state: u64, allowed: u64) -> bool {
    const X87: u64 = 1;
    const SSE: u64 = 2;
    let has = |part: u64| state & part != 0;
    state & !allowed == 0
        && has(X87)
        && (!has(AVX) || has(SSE))
        && (!has(AVX_512) || has(AVX) && state & AVX_512 == AVX_512)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn everything(leaf: u32, index: u32) -> [u32; 4] {
        match (leaf, index) {
            (CACHES, 3..) => [0; 4],
            (STATE, 2) => [256, 576, 0, 0],
            _ => [u32::MAX; 4],
        }
    }

    #[test]
    fn a_guest_sees_only_what_it_can_use() {
        const VMX: u32 = 1 << 5;
        const X2APIC: u32 = 1 << 21;
        const AVX2: u32 = 1 << 5;
        let small = supported(everything, Allowed { state: 3, invpcid: false, rdtscp: false }).unwrap();
        let ask = |entries: &[Entry], leaf| answer(entries, leaf, 0, false, 0);
        let basic = ask(&small, FEATURES);
        assert_eq!(basic[ECX] & (VMX | X2APIC | OSXSAVE | BASIC_ECX_WITH_AVX), 0);
        assert_eq!(ask(&small, MORE_FEATURES)[EBX] & (AVX2 | INVPCID | MORE_EBX_WITH_AVX_512), 0);
        assert_eq!(ask(&small, EXTENDED + 1)[EDX] & RDTSCP, 0);
        assert_eq!(ask(&small, 0)[EAX], STATE);
        assert_eq!(basic[ECX] & XSAVE, XSAVE);
        let oldest = supported(everything, Allowed { state: 0, invpcid: false, rdtscp: false }).unwrap();
        assert_eq!((ask(&oldest, FEATURES)[ECX] & XSAVE, ask(&oldest, STATE)), (0, [0; 4]));
        assert_eq!(ask(&small, 0x15), [0; 4]);
        let large = supported(everything, Allowed { state: 7, invpcid: true, rdtscp: true }).unwrap();
        assert_eq!(ask(&large, MORE_FEATURES)[EBX] & (AVX2 | INVPCID), AVX2 | INVPCID);
        assert_eq!(answer(&large, FEATURES, 0, true, 0)[ECX] & OSXSAVE, OSXSAVE);
        assert_eq!((state_bytes(&large, 7), state_bytes(&large, 3)), (832, 576));
        assert_eq!(answer(&large, STATE, 0, true, 832)[EBX], 832);
        assert_eq!(large.iter().filter(|entry| entry.leaf == CACHES).count(), 3);
    }

    #[test]
    fn parts_of_the_state_need_each_other() {
        assert!(is_state_possible(1, 7) && is_state_possible(7, 7) && is_state_possible(0xE7, 0xE7));
        assert!(!is_state_possible(6, 7) && !is_state_possible(5, 7) && !is_state_possible(0x27, 0xE7));
        assert!(!is_state_possible(7, 3));
    }
}
