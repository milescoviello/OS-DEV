use core::fmt::{self, Display, Formatter, Write};
use core::sync::atomic::Ordering::Relaxed;

use super::layout::Layout;
use super::*;
use crate::linux_calls::as_seen;
use crate::memory::tables::{self, ACCESSED, COPY_ON_WRITE, DIRTY, HUGE, PRESENT, SWAPPED};

struct Access(u8);

struct Name<'a>(&'a Mapping);

#[derive(Default)]
struct Usage {
    resident: u64,
    proportional: u64,
    referenced: u64,
    dirty: u64,
    swapped: u64,
}

impl Display for Access {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result {
        [(READ, 'r'), (WRITE, 'w'), (EXECUTE, 'x')]
            .into_iter()
            .try_for_each(|(bit, letter)| out.write_char(if self.0 & bit != 0 { letter } else { '-' }))
    }
}

impl Display for Name<'_> {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result {
        out.write_str(match &self.0.content {
            Content::HugeZeros => "[mmap-huge]",
            Content::File { .. } => "[mmap-file]",
            _ if self.0.is_locked => "[mmap-locked]",
            _ => "[mmap]",
        })
    }
}

fn heap_beside_the_mappings(process: Process) -> Option<Range<u64>> {
    Some(heap::range(process)).filter(|heap| !heap.is_empty() && !process.is_linux())
}

fn print_line(out: &mut impl Write, range: &Range<u64>, access: &str, offset: u64, name: &[u8]) -> fmt::Result {
    write!(out, "{:x}-{:x} {access} {offset:08x} 00:00 0 ", range.start, range.end)?;
    if !name.is_empty() {
        write!(out, "                 {}", name.escape_ascii())?;
    }
    writeln!(out)
}

/// Programs look for their own files here, and a Linux program has the second disk as its root.
fn shown_to(process: Process, path: &[u8]) -> &[u8] {
    if process.is_linux() { as_seen(path) } else { path }
}

pub fn print_maps(process: Process, out: &mut impl Write) -> fmt::Result {
    let (stack, own_heap) = (&Layout::of(process).stack, heap::range(process));
    if let Some(heap) = heap_beside_the_mappings(process) {
        print_line(out, &heap, "rw-p", 0, b"[heap]")?;
    }
    for mapping in each(process) {
        let file_name;
        let (offset, name) = match &mapping.content {
            Content::File { path, offset, .. } => {
                file_name = path.name();
                (*offset, shown_to(process, file_name.bytes()))
            }
            Content::MemoryFile { offset, .. } => (*offset, &[][..]),
            Content::HugeZeros => (0, &b"[mmap-huge]"[..]),
            Content::Zeros if stack.contains(&mapping.start) => (0, &b"[stack]"[..]),
            Content::Zeros if own_heap.start < mapping.end && mapping.start < own_heap.end => (0, &b"[heap]"[..]),
            Content::Zeros => (0, &[][..]),
        };
        let access = alloc::format!("{}{}", Access(mapping.access), if mapping.is_shared { 's' } else { 'p' });
        print_line(out, &(mapping.start..mapping.end), &access, offset, name)?;
    }
    Ok(())
}

fn usage(process: Process, range: Range<u64>) -> Usage {
    let mut usage = Usage::default();
    let visit = process.visit();
    for (_, entry) in visit.root().into_iter().flat_map(|root| tables::pages(root & ADDRESS, range.clone())) {
        let value = entry.load(Relaxed);
        let size = if value & HUGE != 0 { HUGE_PAGE } else { PAGE };
        if value & PRESENT != 0 {
            usage.resident += size;
            usage.proportional += size / (frames::others(value & ADDRESS) + 1);
            usage.referenced += if value & ACCESSED != 0 { size } else { 0 };
            usage.dirty += if value & DIRTY != 0 { size } else { 0 };
        } else if value & SWAPPED != 0 {
            usage.swapped += size;
        }
    }
    usage
}

/// Every part of the address space with a name, the heap first.
fn for_each_part(process: Process, mut show: impl FnMut(Range<u64>, &dyn Display) -> fmt::Result) -> fmt::Result {
    if let Some(heap) = heap_beside_the_mappings(process) {
        show(heap, &"[heap]")?;
    }
    each(process).try_for_each(|mapping| show(mapping.start..mapping.end, &Name(&mapping)))
}

pub fn print_usage(process: Process, out: &mut impl Write) -> fmt::Result {
    for_each_part(process, |range, name| {
        writeln!(out, "{:#x}-{:#x} rw-p {name}", range.start, range.end)?;
        let usage = usage(process, range);
        let lines = [
            ("Rss", usage.resident),
            ("Pss", usage.proportional),
            ("Referenced", usage.referenced),
            ("Dirty", usage.dirty),
            ("Swap", usage.swapped),
        ];
        lines.iter().try_for_each(|(name, bytes)| writeln!(out, "{name}: {} kB", bytes / 1024))
    })
}

pub fn print_pages(process: Process, out: &mut impl Write) -> fmt::Result {
    for_each_part(process, |range, name| {
        writeln!(out, "{:#x}-{:#x} {name}", range.start, range.end)?;
        let visit = process.visit();
        for (address, entry) in visit.root().into_iter().flat_map(|root| tables::pages(root & ADDRESS, range.clone())) {
            let value = entry.load(Relaxed);
            if value & PRESENT == 0 {
                writeln!(out, "  {address:#x} swap")?;
                continue;
            }
            write!(out, "  {address:#x} pfn={:#x} ", (value & ADDRESS) / PAGE)?;
            let marks = [(COPY_ON_WRITE, "C"), (DIRTY, "D"), (ACCESSED, "A")];
            marks.iter().filter(|(bit, _)| value & bit != 0).try_for_each(|(_, mark)| out.write_str(mark))?;
            writeln!(out)?;
        }
        Ok(())
    })
}
