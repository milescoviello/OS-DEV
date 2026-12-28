use alloc::vec::Vec;
use core::ops::Range;

use super::Process;
use super::limits::{self, Limit};
use crate::cpu::Registers;
use crate::mappings::{self, heap, layout::Layout};
use crate::memory::{PAGE, tables, window};
use crate::{files, log};

const LARGEST: u64 = 2 << 20;
const FILE_HEADER: u64 = 64;
const PART_HEADER: u64 = 56;
const NOTE_HEADER: usize = 20;
const NOTE: usize = 336;
const BEFORE_REGISTERS: usize = 112;
const REGISTERS: usize = 27;

type Region = Range<u64>;

struct Image(Vec<u8>);

impl Image {
    fn numbers<const LEN: usize>(&mut self, numbers: impl IntoIterator<Item = [u8; LEN]>) {
        numbers.into_iter().for_each(|number| self.0.extend_from_slice(&number));
    }

    fn header(&mut self, parts: u16) {
        const CORE: u16 = 4;
        const X86_64: u16 = 62;
        self.0.extend_from_slice(b"\x7FELF\x02\x01\x01");
        self.0.resize(16, 0);
        self.numbers([CORE, X86_64].map(u16::to_le_bytes));
        self.numbers([1u32.to_le_bytes()]);
        self.numbers([0, FILE_HEADER, 0].map(u64::to_le_bytes));
        self.numbers([0u32.to_le_bytes()]);
        self.numbers([FILE_HEADER as u16, PART_HEADER as u16, parts, 0, 0, 0].map(u16::to_le_bytes));
    }

    fn part(&mut self, kind: u32, access: u32, place: [u64; 4], align: u64) {
        let [offset, address, stored, size] = place;
        self.numbers([kind, access].map(u32::to_le_bytes));
        self.numbers([offset, address, 0, stored, size, align].map(u64::to_le_bytes));
    }

    fn note(&mut self, registers: &Registers) {
        const STATUS: u32 = 1;
        let r = registers;
        let values: [u64; REGISTERS - 6] = [
            r.r15, r.r14, r.r13, r.r12, r.rbp, r.rbx, r.r11, r.r10, r.r9, r.r8, r.rax, r.rcx, r.rdx, r.rsi, r.rdi,
            r.rax, r.rip, r.cs, r.rflags, r.rsp, r.ss,
        ];
        let end = self.0.len() + NOTE_HEADER + NOTE;
        self.numbers([5, NOTE as u32, STATUS].map(u32::to_le_bytes));
        self.0.extend_from_slice(b"CORE\0\0\0\0");
        self.0.resize(self.0.len() + BEFORE_REGISTERS, 0);
        self.numbers(values.map(u64::to_le_bytes));
        self.0.resize(end, 0);
    }

    fn memory(&mut self, root: u64, region: &Region) {
        for page in region.clone().step_by(PAGE as usize) {
            let len = (region.end - page).min(PAGE) as usize;
            match tables::translate(root, page) {
                // SAFETY: the page belongs to the running program, which waits for this.
                Some(frame) => self.0.extend_from_slice(unsafe { core::slice::from_raw_parts(window(frame), len) }),
                None => self.0.resize(self.0.len() + len, 0),
            }
        }
    }
}

fn data_start(regions: &[Region]) -> u64 {
    FILE_HEADER + (1 + regions.len() as u64) * PART_HEADER + (NOTE_HEADER + NOTE) as u64
}

fn size(regions: &[Region]) -> u64 {
    data_start(regions) + regions.iter().map(|region| region.end - region.start).sum::<u64>()
}

fn build(regions: &[Region], registers: &Registers, root: u64) -> Option<Vec<u8>> {
    const LOADED: u32 = 1;
    const NOTES: u32 = 4;
    const READ_AND_WRITE: u32 = 6;
    let mut image = Image(Vec::new());
    image.0.try_reserve_exact(size(regions) as usize).ok()?;
    image.header(1 + regions.len() as u16);
    let mut offset = data_start(regions);
    let note_len = (NOTE_HEADER + NOTE) as u64;
    image.part(NOTES, 0, [offset - note_len, 0, note_len, 0], 0);
    for region in regions {
        let len = region.end - region.start;
        image.part(LOADED, READ_AND_WRITE, [offset, region.start, len, len], PAGE);
        offset += len;
    }
    image.note(registers);
    regions.iter().for_each(|region| image.memory(root, region));
    Some(image.0)
}

pub fn write(process: Process, registers: &Registers) -> Option<()> {
    let stack = registers.rsp & !(PAGE - 1);
    let whole_stack = &Layout::of(process).stack;
    let stack = whole_stack.contains(&stack).then_some(stack..whole_stack.end);
    let heap = Some(heap::range(process)).filter(|heap| !heap.is_empty() && !process.is_linux());
    let mut regions = Vec::new();
    regions.try_reserve_exact(2 + mappings::count(process)).ok()?;
    regions.extend(stack.into_iter().chain(heap));
    mappings::for_each_range(process, |range| {
        if regions.len() < regions.capacity() && !whole_stack.contains(&range.start) {
            regions.push(range);
        }
    });
    let most = limits::get(process, Limit::Core).min(LARGEST);
    if size(&regions) > most {
        regions.truncate(1);
    }
    let is_small_enough = size(&regions) <= most;
    let image = is_small_enough.then(|| build(&regions, registers, process.root()))??;
    files::write(b"/tmp/core", &image).ok()?;
    log!("[core] wrote /tmp/core ({} bytes) for pid {} at rip={:#x}", image.len(), process.id(), registers.rip);
    Some(())
}
