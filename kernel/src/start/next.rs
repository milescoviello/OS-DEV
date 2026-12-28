use alloc::vec::Vec;
use core::arch::{asm, global_asm};
use core::ops::Range;

use elf::kernel::Kernel;

use super::loader::{self, Framebuffer, MULTIBOOT_2, Report, USABLE};
use crate::cpu::{self, interrupt, io_apic, local_apic};
use crate::lock::Lock;
use crate::memory::{PAGE, frames, window};
use crate::once::Once;
use crate::storage::boot_volume;
use crate::storage::memory::{LOWEST_NEW_PAGE, is_table, sparse_disks};
use crate::storage::mount::ext2;
use crate::{files, intel, log, pci, serial, storage, task};

// The first megabyte belongs to the kernel, and these places in it have no other use.
const REPORT: u64 = 0x1_0000;
const TABLES: u64 = 0x2_0000;
const CODE: u64 = 0x2_6000;
const END: u64 = CODE + PAGE;

const FOUR_GIB: u64 = 1 << 32;
const ROOM_FOR_THE_MAP: u64 = 16 << 20;
const LARGEST_FILE: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    File,
    NotAKernel,
    Memory,
}

struct Kept {
    command_line: Vec<u8>,
    memory: Vec<Range<u64>>,
    images: Vec<Range<u64>>,
    framebuffer: Option<Framebuffer>,
    firmware_tables: Option<Vec<u8>>,
    firmware_memory: Range<u64>,
}

static KEPT: Once<Kept> = Once::new();
static ROOM: Lock<Room> = Lock::new(Room(0..0));

/// The next kernel reads only below 4 GiB at first, and programs use that memory up on a machine that runs for long.
struct Room(Range<u64>);

impl Room {
    const SIZE: u64 = 64 << 20;

    fn take(&mut self, size: u64) -> Option<Range<u64>> {
        let end = self.0.start.checked_add(size).filter(|&end| end <= self.0.end)?;
        Some(core::mem::replace(&mut self.0.start, end)..end)
    }

    fn give_back(&mut self, run: &Range<u64>) -> bool {
        let is_next = run.end == self.0.start;
        if is_next {
            self.0.start = run.start;
        }
        is_next
    }
}

pub fn keep(report: &Report) {
    KEPT.get(|| Kept {
        command_line: report.command_line.to_vec(),
        memory: report.usable_memory().to_vec(),
        images: report.disk_images().iter().filter(|image| !is_table(image)).cloned().collect(),
        framebuffer: report.framebuffer,
        firmware_tables: report.firmware_tables.map(<[u8]>::to_vec),
        firmware_memory: report.firmware_memory.clone(),
    });
    if frames::bytes_spanned() > FOUR_GIB
        && let Some(start) = frames::aligned_run(Room::SIZE / PAGE)
    {
        *ROOM.lock() = Room(start..start + Room::SIZE);
    }
}

pub fn is_usable_memory(range: &Range<u64>) -> bool {
    KEPT.done().is_none_or(|kept| kept.memory.iter().any(|own| overlap(own, range)))
}

pub fn is_firmware_memory(address: u64) -> bool {
    KEPT.done().is_some_and(|kept| kept.firmware_memory.contains(&address))
}

fn release(run: &Range<u64>) {
    if !ROOM.lock().give_back(run) {
        frames::release_run(run.start, (run.end - run.start) / PAGE);
    }
}

fn numbers(numbers: &[u32]) -> impl Iterator<Item = u8> {
    numbers.iter().flat_map(|number| number.to_le_bytes())
}

struct Tags(Vec<u8>);

impl Tags {
    fn new() -> Self {
        Self(alloc::vec![0; 8])
    }

    fn add(&mut self, kind: u32, content: impl Iterator<Item = u8>) {
        let start = self.0.len();
        self.0.extend(numbers(&[kind, 0]));
        self.0.extend(content);
        let size = (self.0.len() - start) as u32;
        self.0[start + 4..start + 8].copy_from_slice(&size.to_le_bytes());
        self.0.resize(self.0.len().next_multiple_of(8), 0);
    }

    fn finish(mut self) -> Vec<u8> {
        self.add(0, core::iter::empty());
        let size = self.0.len() as u32;
        self.0[..4].copy_from_slice(&size.to_le_bytes());
        self.0
    }
}

impl Kept {
    /// The same list that GRUB makes, so that a kernel cannot tell the two apart.
    fn tags(&self, command_line: &[u8], images: &[Range<u64>]) -> Vec<u8> {
        const COMMAND_LINE: u32 = 1;
        const MODULE: u32 = 3;
        const MEMORY_MAP: u32 = 6;
        const FRAMEBUFFER: u32 = 8;
        const FIRMWARE_TABLES: u32 = 15;
        const ENTRY: u32 = 24;
        const TRUE_COLOUR: u8 = 1;
        let mut tags = Tags::new();
        tags.add(COMMAND_LINE, command_line.iter().copied().chain([0]));
        for image in images {
            tags.add(MODULE, numbers(&[image.start as u32, image.end as u32]).chain([0]));
        }
        let entry = |(range, kind): (&Range<u64>, u32)| {
            let [start, len] = [range.start, range.end - range.start].map(u64::to_le_bytes);
            [start, len, (u64::from(kind)).to_le_bytes()].concat()
        };
        let usable = self.memory.iter().map(|range| (range, USABLE));
        let entries = usable.chain([(&self.firmware_memory, loader::FIRMWARE_TABLES)]).flat_map(entry);
        tags.add(MEMORY_MAP, numbers(&[ENTRY, 0]).chain(entries));
        if let Some(Framebuffer { address, size: [width, height], row_bytes, bits }) = self.framebuffer {
            let sizes = [row_bytes, width, height];
            let place = address.to_le_bytes().into_iter().chain(numbers(&sizes));
            tags.add(FRAMEBUFFER, place.chain([bits, TRUE_COLOUR, 0, 0]));
        }
        if let Some(tables) = &self.firmware_tables {
            tags.add(FIRMWARE_TABLES, tables.iter().copied());
        }
        tags.finish()
    }

    fn has_low_memory(&self) -> bool {
        self.memory.iter().any(|range| range.start <= REPORT && END <= range.end)
    }
}

// Runs in the first megabyte, because the new kernel overwrites the old one. Multiboot starts a kernel in 32-bit mode
// without paging.
global_asm!(
    ".pushsection .rodata",
    ".balign 16",
    ".set next_copy, {code}",
    "next_start:",
    ".code64",
    "cld",
    "movq $(next_copy + {page}), %rsp",
    "movl %edx, %ebp",
    "rep movsb",
    "lgdt next_table(%rip)",
    "pushq $8",
    "leaq 1f(%rip), %rax",
    "pushq %rax",
    "lretq",
    ".code32",
    "1:",
    "movw $16, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %fs",
    "movw %ax, %gs",
    "movw %ax, %ss",
    "movl %cr0, %eax",
    "andl $0x7FFFFFFF, %eax",
    "movl %eax, %cr0",
    "movl $0xC0000080, %ecx",
    "xorl %eax, %eax",
    "xorl %edx, %edx",
    "wrmsr",
    "movl %eax, %cr4",
    "movl $0x11, %eax",
    "movl %eax, %cr0",
    "movl ${magic}, %eax",
    "movl ${report}, %ebx",
    "jmp *%ebp",
    ".balign 8",
    "next_segments:",
    ".quad 0",
    ".quad 0x00CF9A000000FFFF",
    ".quad 0x00CF92000000FFFF",
    "next_table:",
    ".word next_table - next_segments - 1",
    ".quad next_copy + next_segments - next_start",
    "next_end:",
    ".code64",
    ".popsection",
    code = const CODE,
    page = const PAGE,
    magic = const MULTIBOOT_2,
    report = const REPORT,
    options(att_syntax),
);

unsafe extern "C" {
    static next_start: u8;
    static next_end: u8;
}

pub struct Prepared {
    pages: Range<u64>,
    memory: Range<u64>,
    entry: u32,
    command_line: Vec<u8>,
}

struct HandOver {
    tables: Runs,
    _moved: Runs,
    tags: Vec<u8>,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        release(&self.pages);
    }
}

fn overlap(one: &Range<u64>, other: &Range<u64>) -> bool {
    one.start < other.end && other.start < one.end
}

struct Runs(Vec<Range<u64>>);

impl Drop for Runs {
    fn drop(&mut self) {
        self.0.iter().rev().for_each(release);
    }
}

fn run_away_from(memory: &Range<u64>, size: u64, end: u64) -> Option<Range<u64>> {
    const TRIES: usize = 8;
    let pages = size.div_ceil(PAGE);
    if let Some(run) = ROOM.lock().take(pages * PAGE) {
        // SAFETY: the run belongs to the caller from here on.
        unsafe { window::<u8>(run.start).write_bytes(0, (pages * PAGE) as usize) };
        return Some(run);
    }
    let mut unusable = Runs(Vec::new());
    unusable.0.try_reserve_exact(TRIES).ok()?;
    for _ in 0..TRIES {
        let start = frames::zeroed_run(pages)?;
        let run = start..start + pages * PAGE;
        if (run.end <= memory.start || memory.end <= run.start) && run.end <= end {
            return Some(run);
        }
        unusable.0.push(run);
    }
    None
}

impl Prepared {
    fn new(file: &[u8], command_line: &[u8]) -> Result<Self, Refused> {
        let kernel = Kernel::parse(file).map_err(|_| Refused::NotAKernel)?;
        let kept = KEPT.done().filter(|kept| kept.has_low_memory()).ok_or(Refused::Memory)?;
        let memory = kernel.memory();
        // The firmware can have pieces of its own in what the boot loader gave to this kernel, which are as good.
        let rest = memory.start.max(frames::end_of_image())..memory.end;
        let is_there =
            rest.is_empty() || kept.memory.iter().any(|range| range.start <= rest.start && rest.end <= range.end);
        let is_packed = |image: &Range<u64>| sparse_disks().any(|disk| disk.image() == image.start);
        let is_free = !kept.images.iter().any(|image| overlap(image, &memory) && is_packed(image));
        if !is_there || !is_free || memory.end > LOWEST_NEW_PAGE - ROOM_FOR_THE_MAP {
            log!("[next] {memory:#x?} is not free: there {is_there}, without packed images {is_free}");
            return Err(Refused::Memory);
        }
        let pages = run_away_from(&memory, memory.end - memory.start, FOUR_GIB).ok_or(Refused::Memory)?;
        for (place, data) in kernel.parts() {
            // SAFETY: the run is as long as the kernel's memory, which holds all of its parts, and nobody else has it.
            unsafe {
                let to = window::<u8>(pages.start + (place - memory.start));
                to.copy_from_nonoverlapping(data.as_ptr(), data.len());
            }
        }
        Ok(Self { pages, memory, entry: kernel.entry(), command_line: command_line.to_vec() })
    }

    /// Nobody may write to the disks from here on.
    fn hand_over(&self) -> Option<HandOver> {
        let mut tables = Runs(Vec::new());
        for disk in sparse_disks() {
            tables.0.push(run_away_from(&self.memory, disk.table_size(), FOUR_GIB)?);
        }
        let kept = KEPT.done()?;
        let mut moved = Runs(Vec::new());
        let mut images = kept.images.clone();
        for image in images.iter_mut().filter(|image| overlap(image, &self.memory)) {
            *image = self.move_away(image)?;
            moved.0.push(image.clone());
        }
        images.extend_from_slice(&tables.0);
        let tags = kept.tags(&self.command_line, &images);
        (tags.len() as u64 <= TABLES - REPORT).then_some(HandOver { tables, _moved: moved, tags })
    }

    /// The boot loader puts an image right behind the kernel that it starts, and the next kernel can be longer.
    fn move_away(&self, image: &Range<u64>) -> Option<Range<u64>> {
        let len = image.end - image.start;
        let new = run_away_from(&self.memory, len, FOUR_GIB)?;
        // SAFETY: the run is long enough and nobody else has it, and nobody writes to the disks any more.
        unsafe {
            window::<u8>(new.start).copy_from_nonoverlapping(window::<u8>(image.start), len as usize);
        }
        Some(new.start..new.start + len)
    }

    /// # Safety
    /// This is the only CPU that still runs, and its interrupts are off.
    unsafe fn enter(&self, HandOver { tables: disks, tags, .. }: &HandOver) -> ! {
        const PRESENT_WRITABLE: u64 = 0b11;
        const HUGE: u64 = 1 << 7;
        const ENTRIES: usize = 512;
        const UPPER_HALF: usize = ENTRIES / 2;
        const TOP: usize = 0;
        const SECOND: usize = ENTRIES;
        const THIRD: usize = 2 * ENTRIES;
        const GIBIBYTES: usize = 4;
        let tables = window::<u64>(TABLES);
        // SAFETY: these pages are below 1 MiB and used by nothing else. The upper half stays as it is, because this code
        // runs there until it jumps.
        unsafe {
            tables.write_bytes(0, (2 + GIBIBYTES) * ENTRIES);
            let old = window::<u64>(crate::memory::tables::root());
            tables.add(UPPER_HALF).copy_from_nonoverlapping(old.add(UPPER_HALF), UPPER_HALF);
            tables.add(TOP).write((TABLES + PAGE) | PRESENT_WRITABLE);
            for index in 0..GIBIBYTES {
                tables.add(SECOND + index).write((TABLES + (2 + index as u64) * PAGE) | PRESENT_WRITABLE);
            }
            for index in 0..GIBIBYTES * ENTRIES {
                tables.add(THIRD + index).write((index as u64) << 21 | HUGE | PRESENT_WRITABLE);
            }
            for (disk, table) in sparse_disks().zip(&disks.0) {
                disk.write_table(table.start);
            }
            window::<u8>(REPORT).copy_from_nonoverlapping(tags.as_ptr(), tags.len());
            let (start, end) = (&raw const next_start, &raw const next_end);
            window::<u8>(CODE).copy_from_nonoverlapping(start, end.addr() - start.addr());
            asm!(
                "mov cr3, {tables}",
                "jmp {code}",
                tables = in(reg) TABLES,
                code = in(reg) CODE,
                in("rsi") self.pages.start,
                in("rdi") self.memory.start,
                in("rcx") self.memory.end - self.memory.start,
                in("edx") self.entry,
                options(noreturn),
            )
        }
    }
}

/// A device that still writes into memory would write into the new kernel.
fn quiet_devices() {
    const BRIDGE: u8 = 0x06;
    const DISPLAY: u8 = 0x03;
    let others = pci::found().iter().filter(|found| ![BRIDGE, DISPLAY].contains(&found.class_id));
    others.for_each(|found| pci::of(found).keep_from_memory());
    intel::stop();
}

fn read_file(path: &[u8]) -> Result<Vec<u8>, Refused> {
    let size = files::status(path, true).map_err(|_| Refused::File)?.0.size;
    let mut file = Vec::new();
    if size > LARGEST_FILE || file.try_reserve_exact(size as usize).is_err() {
        return Err(Refused::File);
    }
    file.resize(size as usize, 0);
    let mut done = 0;
    while done < file.len() {
        match files::read_at(path, done as u64, &mut file[done..]) {
            Ok(len) if len > 0 => done += len,
            _ => return Err(Refused::File),
        }
    }
    Ok(file)
}

/// A trial belongs to one kernel, and the other options to the machine.
pub fn command_line(more: &[u8]) -> Vec<u8> {
    let old = KEPT.done().map(|kept| kept.command_line.as_slice()).unwrap_or_default();
    let words = old.split(|&byte| byte == b' ').filter(|word| !word.starts_with(super::trial::OPTION));
    let words: Vec<&[u8]> = words.chain([more]).filter(|word| !word.is_empty()).collect();
    words.join(&b' ')
}

pub fn prepare(path: &[u8], command_line: &[u8]) -> Result<Prepared, Refused> {
    let prepared = Prepared::new(&read_file(path)?, command_line)?;
    log!("[next] {} is ready to start instead of this kernel", path.escape_ascii());
    Ok(prepared)
}

pub fn start(prepared: &Prepared) -> Refused {
    const FIRST_CPU: u32 = 1;
    // A start interrupt restarts the first CPU of the machine instead of parking it.
    if task::set_own_affinity(FIRST_CPU) != 0 || cpu::this() != 0 {
        log!("[next] this task cannot run on the first CPU");
        return Refused::Memory;
    }
    log!("[next] starting the next kernel");
    storage::flush_all();
    // Another CPU that is parked in the middle of a change would leave half of it.
    let _still = (ext2::stop_changes(), boot_volume::stop_changes());
    let Some(hand_over) = prepared.hand_over() else {
        log!("[next] no room for what the next kernel has to know");
        return Refused::Memory;
    };
    serial::send_all_now();
    interrupt::disable();
    quiet_devices();
    local_apic::park_others();
    io_apic::mask_all();
    local_apic::stop_timer();
    interrupt::take_the_last();
    // SAFETY: the others are parked, and interrupts are off.
    unsafe { prepared.enter(&hand_over) }
}

#[cfg(test)]
mod tests {
    use super::super::loader::Report;
    use super::*;

    #[test]
    fn the_room_is_there_again_after_a_kernel_that_did_not_start() {
        let mut room = Room(0x400_0000..0x800_0000);
        for _ in 0..3 {
            let kernel = room.take(0x300_0000).unwrap();
            let table = room.take(0x80_0000).unwrap();
            assert_eq!((kernel.start, table.start), (0x400_0000, 0x700_0000));
            assert_eq!(room.take(0x100_0000), None);
            assert!(room.give_back(&table) && room.give_back(&kernel));
        }
        assert!(!room.give_back(&(0x1000..0x2000)));
        assert_eq!(Room(0..0).take(0x1000), None);
    }

    #[test]
    fn the_next_kernel_reads_the_same_report() {
        let screen = Framebuffer { address: 0xE000_0000, size: [1366, 768], row_bytes: 5504, bits: 32 };
        let kept = Kept {
            command_line: Vec::new(),
            memory: vec![0..0x9_F000, 0x10_0000..0x8000_0000, 1 << 32..5 << 30],
            images: vec![0x4000_0000..0x4400_0000, 0x4800_0000..0x4800_0200],
            framebuffer: Some(screen),
            firmware_tables: Some(b"RSD PTR and so on".to_vec()),
            firmware_memory: 0x8000_0000..0x8000_4000,
        };
        let table = 0x5000_0000..0x5000_0200;
        let images = [&kept.images[..], core::slice::from_ref(&table)].concat();
        let tags = kept.tags(b"netcon nodisk", &images);
        let report = Report::second_version(&tags);
        assert_eq!(report.command_line, b"netcon nodisk");
        assert_eq!(report.usable_memory(), kept.memory);
        assert_eq!(report.disk_images(), images);
        assert_eq!(report.framebuffer, kept.framebuffer);
        assert_eq!(report.firmware_memory, kept.firmware_memory);
        assert_eq!(report.firmware_tables, kept.firmware_tables.as_deref());
        assert!(kept.has_low_memory());
    }
}
