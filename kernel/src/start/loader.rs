use core::ops::Range;

pub const MULTIBOOT_2: u32 = 0x36D7_6289;
const FIRST_MEGABYTE: u64 = 1 << 20;
pub const USABLE: u32 = 1;
pub const FIRMWARE_TABLES: u32 = 3;
const TRUE_COLOUR: u8 = 1;
const MOST_RANGES: usize = 128;
const MOST_IMAGES: usize = crate::storage::memory::MOST_LOADED;
pub const LONGEST_LINE: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framebuffer {
    pub address: u64,
    pub size: [u32; 2],
    pub row_bytes: u32,
    pub bits: u8,
}

pub struct Report<'a> {
    pub command_line: &'a [u8],
    pub framebuffer: Option<Framebuffer>,
    ranges: [Range<u64>; MOST_RANGES],
    count: usize,
    /// The first place is where the boot loader left the text and the tables of this report.
    kept: [Range<u64>; 1 + MOST_IMAGES],
    image_count: usize,
    pub firmware_tables: Option<&'a [u8]>,
    /// The tables can lie above the last memory that is usable, and the kernel has to map that far.
    pub firmware_memory: Range<u64>,
}

type LowMemory<'a> = dyn Fn(u32, usize) -> &'a [u8];

fn field<const LEN: usize>(bytes: &[u8], at: usize) -> [u8; LEN] {
    bytes.get(at..).and_then(|rest| rest.first_chunk()).copied().unwrap_or([0; LEN])
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(field(bytes, at))
}

fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(field(bytes, at))
}

fn text(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn framebuffer(bytes: &[u8]) -> Option<Framebuffer> {
    let [bits, kind] = field(bytes, 20);
    let size = [number(bytes, 12), number(bytes, 16)];
    (kind == TRUE_COLOUR).then(|| Framebuffer { address: long(bytes, 0), size, row_bytes: number(bytes, 8), bits })
}

impl<'a> Report<'a> {
    const EMPTY: Self = Self {
        command_line: &[],
        framebuffer: None,
        ranges: [const { 0..0 }; MOST_RANGES],
        count: 0,
        kept: [const { 0..0 }; 1 + MOST_IMAGES],
        image_count: 0,
        firmware_tables: None,
        firmware_memory: 0..0,
    };

    pub fn usable_memory(&self) -> &[Range<u64>] {
        &self.ranges[..self.count]
    }

    pub fn disk_images(&self) -> &[Range<u64>] {
        &self.kept_memory()[1..]
    }

    pub fn kept_memory(&self) -> &[Range<u64>] {
        &self.kept[..=self.image_count]
    }

    fn add_image(&mut self, module: &[u8]) {
        let image = u64::from(number(module, 0))..u64::from(number(module, 4));
        if let Some(place) = self.kept.get_mut(1 + self.image_count).filter(|_| !image.is_empty()) {
            *place = image;
            self.image_count += 1;
        }
    }

    fn add(&mut self, range: Range<u64>) {
        if let Some(place) = self.ranges.get_mut(self.count) {
            *place = range;
            self.count += 1;
        }
    }

    fn add_entry(&mut self, entry: &[u8]) {
        let start = long(entry, 0);
        let range = start..start.saturating_add(long(entry, 8));
        match number(entry, 16) {
            USABLE => self.add(range),
            FIRMWARE_TABLES if range.end > self.firmware_memory.end => self.firmware_memory = range,
            _ => {}
        }
    }

    fn assume_memory(&mut self, kib_after_the_first_megabyte: u32) {
        if self.count == 0 {
            self.add(FIRST_MEGABYTE..FIRST_MEGABYTE + u64::from(kib_after_the_first_megabyte) * 1024);
        }
    }

    fn first_version(info: &[u8], low_memory: &LowMemory<'a>) -> Self {
        const HAS_COMMAND_LINE: u32 = 1 << 2;
        const HAS_MODULES: u32 = 1 << 3;
        const MODULE: usize = 16;
        const HAS_MEMORY_MAP: u32 = 1 << 6;
        const HAS_FRAMEBUFFER: u32 = 1 << 12;
        let mut report = Self::EMPTY;
        let has = |flag| number(info, 0) & flag != 0;
        if has(HAS_COMMAND_LINE) && number(info, 16) != 0 {
            report.command_line = text(low_memory(number(info, 16), LONGEST_LINE));
        }
        if has(HAS_MODULES) {
            let modules = low_memory(number(info, 24), (number(info, 20) as usize).min(MOST_IMAGES) * MODULE);
            modules.as_chunks::<MODULE>().0.iter().for_each(|module| report.add_image(module));
        }
        if has(HAS_MEMORY_MAP) {
            let mut map = low_memory(number(info, 48), number(info, 44) as usize);
            while let Some((size, rest)) = map.split_first_chunk() {
                let len = (u32::from_le_bytes(*size) as usize).min(rest.len());
                report.add_entry(&rest[..len]);
                map = &rest[len..];
            }
        }
        report.assume_memory(number(info, 8));
        report.framebuffer = has(HAS_FRAMEBUFFER).then(|| framebuffer(info.get(88..)?)).flatten();
        report
    }

    pub fn second_version(info: &'a [u8]) -> Self {
        const HEADER: usize = 8;
        let mut report = Self::EMPTY;
        let mut memory_kib = 0;
        let mut rest = info.get(HEADER..).unwrap_or_default();
        while let Some(size) = rest.get(4..8).map(|_| number(rest, 4) as usize).filter(|&size| size >= HEADER) {
            let content = rest.get(HEADER..size).unwrap_or_default();
            match number(rest, 0) {
                0 => break,
                1 => report.command_line = text(content),
                3 => report.add_image(content),
                4 => memory_kib = number(content, 4),
                6 => {
                    let size = (number(content, 0) as usize).max(24);
                    content.get(8..).unwrap_or_default().chunks_exact(size).for_each(|entry| report.add_entry(entry));
                }
                8 => report.framebuffer = framebuffer(content),
                14 if report.firmware_tables.is_none() => report.firmware_tables = Some(content),
                15 => report.firmware_tables = Some(content),
                _ => {}
            }
            rest = rest.get(size.next_multiple_of(HEADER)..).unwrap_or_default();
        }
        report.assume_memory(memory_kib);
        report
    }
}

/// # Safety
/// `magic` and `info` are what the boot loader left in its registers. The start of the memory is still mapped at its
/// own address, and what is read stays as it is.
pub unsafe fn read(magic: u32, info: u32) -> Report<'static> {
    const FIRST_VERSION_LEN: usize = 116;
    let low_memory = |start: u32, len| {
        // SAFETY: passed on to the caller.
        unsafe { core::slice::from_raw_parts(core::ptr::with_exposed_provenance(start as usize), len) }
    };
    let (mut report, own) = if magic == MULTIBOOT_2 {
        let tags = low_memory(info, number(low_memory(info, 4), 0) as usize);
        (Report::second_version(tags), tags)
    } else {
        let report = Report::first_version(low_memory(info, FIRST_VERSION_LEN), &low_memory);
        let line = report.command_line;
        (report, line)
    };
    let start = own.as_ptr().addr() as u64;
    report.kept[0] = start..start + own.len() as u64;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &[u8] = b"selftest fbres=800x600\0rest";
    const MAP: [(u64, u64, u32); 4] =
        [(0, 0x9F000, 1), (0xF0000, 0x10000, 2), (0x10_0000, 0x7F0_0000, 1), (0x900_0000, 0x1000, 3)];

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|number| number.to_le_bytes()).collect()
    }

    fn entry(&(start, len, kind): &(u64, u64, u32)) -> Vec<u8> {
        [&start.to_le_bytes()[..], &len.to_le_bytes(), &kind.to_le_bytes()].concat()
    }

    fn screen() -> Vec<u8> {
        [&0xFD00_0000_u64.to_le_bytes()[..], &numbers(&[10_240, 2560, 1440]), &[32, 1]].concat()
    }

    fn assert_is_right(report: &Report) {
        assert_eq!(report.command_line, b"selftest fbres=800x600");
        assert_eq!(report.usable_memory(), [0..0x9F000, 0x10_0000..0x800_0000]);
        assert_eq!(report.firmware_memory, 0x900_0000..0x900_1000);
        let screen = Framebuffer { address: 0xFD00_0000, size: [2560, 1440], row_bytes: 10_240, bits: 32 };
        assert_eq!(report.framebuffer, Some(screen));
        assert_eq!(report.disk_images(), [0x20_0000..0x30_0000, 0x40_0000..0x40_0200]);
    }

    #[test]
    fn the_first_version_is_read() {
        let map: Vec<u8> = MAP.iter().flat_map(|range| [numbers(&[20]), entry(range)].concat()).collect();
        let mut info = vec![0; 116];
        let modules = numbers(&[0x20_0000, 0x30_0000, 0, 0, 0x40_0000, 0x40_0200, 0, 0]);
        let flags = 1 << 2 | 1 << 3 | 1 << 6 | 1 << 12;
        let numbers = [(0, flags), (16, 0x1000), (20, 2), (24, 0x3000), (44, map.len() as u32), (48, 0x2000)];
        for (at, value) in numbers {
            info[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
        }
        info[88..110].copy_from_slice(&screen());
        let low_memory = move |start: u32, len: usize| match start {
            0x1000 => LINE,
            0x3000 => &*Box::leak(modules[..len].to_vec().into_boxed_slice()),
            _ => &*Box::leak(map[..len].to_vec().into_boxed_slice()),
        };
        assert_is_right(&Report::first_version(&info, &low_memory));
    }

    #[test]
    fn the_second_version_is_read() {
        let entries: Vec<u8> = MAP.iter().flat_map(|range| [entry(range), numbers(&[0])].concat()).collect();
        let image = |start, end| (3, [&numbers(&[start, end])[..], b"disk\0"].concat());
        let map = (6, [numbers(&[24, 0]), entries].concat());
        let images = [image(0x20_0000, 0x30_0000), image(0x40_0000, 0x40_0200)];
        let parts = [(1, LINE.to_vec()), map, (8, screen())].into_iter().chain(images).chain([(0, Vec::new())]);
        let mut info = vec![0; 8];
        for (kind, content) in parts {
            info.extend(numbers(&[kind, content.len() as u32 + 8]));
            info.extend(content);
            info.resize(info.len().next_multiple_of(8), 0);
        }
        assert_is_right(&Report::second_version(&info));
    }

    #[test]
    fn without_a_map_the_size_counts() {
        let mut info = vec![0; 116];
        info[8..12].copy_from_slice(&u32::to_le_bytes(1024));
        let report = Report::first_version(&info, &|_, _| &[]);
        assert!(report.usable_memory().iter().eq([&(0x10_0000..0x20_0000)]));
    }

    #[test]
    fn broken_tags_end_the_list() {
        for size in [0, 7, 9, 4000, u32::MAX] {
            assert!(Report::second_version(&numbers(&[16, 0, 6, size])).framebuffer.is_none());
        }
    }
}
