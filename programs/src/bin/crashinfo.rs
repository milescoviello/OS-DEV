#![no_std]
#![no_main]

extern crate alloc;

use core::ops::Range;

use ulib::Color::*;
use ulib::console::write;
use ulib::{files, print, program, set_color, sleep_ms};

const TEXT: Range<u64> = 0x4000_0000..0x4400_0000;
const STACK_END: u64 = 0x5008_0000;

const REGISTERS: [(&str, usize); 16] = [
    ("rax", 10),
    ("rbx", 5),
    ("rcx", 11),
    ("rdx", 12),
    ("rsi", 13),
    ("rdi", 14),
    ("rbp", BASE),
    ("rsp", STACK),
    ("r8 ", 9),
    ("r9 ", 8),
    ("r10", 7),
    ("r11", 6),
    ("r12", 3),
    ("r13", 2),
    ("r14", 1),
    ("r15", 0),
];
const BASE: usize = 4;
const INSTRUCTION: usize = 16;
const FLAGS: usize = 18;
const STACK: usize = 19;

fn number<const BYTES: usize>(data: &[u8], at: u64) -> Option<u64> {
    let bytes = data.get(usize::try_from(at).ok()?..)?.first_chunk::<BYTES>()?;
    Some(bytes.iter().rev().fold(0, |number, &byte| number << 8 | u64::from(byte)))
}

fn region(address: u64) -> &'static str {
    match address {
        0 => " <- NULL",
        0x4000_0000..0x4400_0000 => " <- text",
        0x4400_0000..0x5000_0000 => " <- heap",
        0x5000_0000..STACK_END => " <- stack",
        0x6000_0000..0x8000_0000 => " <- mmap",
        0x8000_0000 => " <- vdso",
        _ => "",
    }
}

struct Segment {
    kind: u64,
    offset: u64,
    address: u64,
    size: u64,
}

struct Core<'a> {
    data: &'a [u8],
}

impl<'a> Core<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        const CORE_FILE: u64 = 4;
        (data.starts_with(b"\x7FELF") && number::<2>(data, 16)? == CORE_FILE).then_some(Self { data })
    }

    fn segment_count(&self) -> u64 {
        number::<2>(self.data, 56).unwrap_or(0)
    }

    fn segments(&self) -> impl Iterator<Item = Segment> {
        const HEADER: u64 = 56;
        let start = number::<8>(self.data, 32).unwrap_or(0);
        (0..self.segment_count()).filter_map(move |index| {
            let field = start.checked_add(index * HEADER)?;
            Some(Segment {
                kind: number::<4>(self.data, field)?,
                offset: number::<8>(self.data, field + 8)?,
                address: number::<8>(self.data, field + 16)?,
                size: number::<8>(self.data, field + 32)?,
            })
        })
    }

    fn registers(&self) -> Option<[u64; 27]> {
        const NOTE: u64 = 4;
        const PROCESS_STATUS: u64 = 1;
        const NOTE_HEADER: u64 = 12;
        const REGISTERS_START: u64 = 112;
        for segment in self.segments().filter(|segment| segment.kind == NOTE) {
            let mut at = segment.offset;
            let end = segment.offset.checked_add(segment.size)?;
            while at.checked_add(NOTE_HEADER)? <= end {
                let name_size = number::<4>(self.data, at)?.next_multiple_of(4);
                let description = at + NOTE_HEADER + name_size;
                if number::<4>(self.data, at + 8)? == PROCESS_STATUS {
                    let mut registers = [0; 27];
                    for (register, index) in registers.iter_mut().zip(0..) {
                        *register = number::<8>(self.data, description + REGISTERS_START + index * 8)?;
                    }
                    return Some(registers);
                }
                at = description + number::<4>(self.data, at + 4)?.next_multiple_of(4);
            }
        }
        None
    }

    fn word_at(&self, address: u64) -> Option<u64> {
        const LOADED: u64 = 1;
        let inside = |segment: &Segment| {
            let offset = address.checked_sub(segment.address)?;
            (offset.checked_add(8)? <= segment.size).then_some(segment.offset.checked_add(offset)?)
        };
        let mut places =
            self.segments().filter(|segment| segment.kind == LOADED).filter_map(|segment| inside(&segment));
        places.find_map(|place| number::<8>(self.data, place))
    }
}

fn print_backtrace(core: &Core, registers: &[u64; 27]) {
    const DEEPEST: usize = 32;
    print!(in Cyan, "\nbacktrace (frame-pointer walk):\n");
    print!(in Green, "  #0  {:#x}{}\n", registers[INSTRUCTION], region(registers[INSTRUCTION]));
    let mut frame = registers[BASE];
    for depth in 1..=DEEPEST {
        let caller = core.word_at(frame).zip(frame.checked_add(8).and_then(|place| core.word_at(place)));
        let Some((next, address)) = caller.filter(|&(_, address)| address != 0) else {
            if depth == 1 {
                print!("  (frame pointers omitted by the crashed program)\n");
            }
            return;
        };
        print!("  #{depth}  {address:#x}{}\n", region(address));
        if next <= frame {
            return;
        }
        frame = next;
    }
}

fn print_text_addresses(core: &Core, stack: u64) {
    const MOST: usize = 12;
    print!(in Cyan, "\ntext addresses on the stack (heuristic, RSP up):\n");
    set_color(Green);
    let places = (stack & !7..STACK_END).step_by(8);
    let found = places.filter_map(|place| Some((place, core.word_at(place)?))).filter(|(_, word)| TEXT.contains(word));
    let mut count = 0;
    for (place, word) in found.take(MOST) {
        print!("  {place:#x}: {word:#x} <- text\n");
        count += 1;
    }
    if count == 0 {
        print!("  (none captured)\n");
    }
}

fn explain(name: &[u8]) -> Result<(), &'static str> {
    const MOST_BYTES: usize = 2 << 20;
    let data = files::read_start(name, MOST_BYTES).filter(|data| !data.is_empty());
    let Some(data) = data else {
        print!("crashinfo: cannot read ");
        write(name);
        return Err("\n  (run 'crash' first to generate /tmp/core)\n");
    };
    let Some(core) = Core::parse(&data) else {
        print!("crashinfo: ");
        write(name);
        return Err(" is not an ELF core dump\n");
    };
    print!(in Cyan, "crashinfo:");
    print!(in Green, " ");
    write(name);
    print!("  ({} bytes, {} segments)\n", data.len(), core.segment_count());
    let registers = core.registers().ok_or("crashinfo: no NT_PRSTATUS register block found\n")?;
    print!(in Red, "\nfaulted at RIP=");
    print!(in Green, "{:#x}{}\n", registers[INSTRUCTION], region(registers[INSTRUCTION]));
    print!(in Cyan, "registers:\n");
    set_color(Green);
    for [(left, a), (right, b)] in REGISTERS.as_chunks().0 {
        print!("  {left}={:#x}  {right}={:#x}\n", registers[*a], registers[*b]);
    }
    print!("  rflags={:#x}\n", registers[FLAGS]);
    print_backtrace(&core, &registers);
    print_text_addresses(&core, registers[STACK]);
    Ok(())
}

fn run() -> i32 {
    let mut room = [0; 95];
    let result = explain(match &*program::argument(&mut room) {
        [] => b"/tmp/core",
        name => name,
    });
    if let Err(message) = result {
        print!("{message}");
        sleep_ms(5000);
        return 1;
    }
    sleep_ms(25_000);
    0
}

ulib::main!(run);
