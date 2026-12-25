use crate::Entry;
use crate::inflate::inflate;

const LOCAL_FILE: u32 = 0x0403_4B50;
const DIRECTORY_ENTRY: u32 = 0x0201_4B50;
const DIRECTORY_END: u32 = 0x0605_4B50;
const LOCAL_HEADER: usize = 30;
const ENTRY_HEADER: usize = 46;
const END_HEADER: usize = 22;
const ENCRYPTED: usize = 1;
const STORED: usize = 0;
const DEFLATED: usize = 8;

fn u16_at(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]).into()
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    signature(&bytes[at..]) as usize
}

fn signature(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn directory(archive: &[u8]) -> Option<(usize, &[u8])> {
    let last = archive.len().checked_sub(END_HEADER)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    let at = (first..=last).rev().find(|&at| {
        signature(&archive[at..]) == DIRECTORY_END && at + END_HEADER + u16_at(archive, at + 20) <= archive.len()
    })?;
    let (entries, size, start) = (u16_at(archive, at + 10), u32_at(archive, at + 12), u32_at(archive, at + 16));
    Some((entries, archive[..at].get(start..start + size)?))
}

struct Record<'a> {
    header: &'a [u8],
    name: &'a [u8],
}

fn next_record<'a>(directory: &mut &'a [u8]) -> Option<Record<'a>> {
    let header = directory.get(..ENTRY_HEADER).filter(|header| signature(header) == DIRECTORY_ENTRY)?;
    let name_len = u16_at(header, 28);
    let name = directory.get(ENTRY_HEADER..ENTRY_HEADER + name_len)?;
    *directory = directory.get(ENTRY_HEADER + name_len + u16_at(header, 30) + u16_at(header, 32)..)?;
    Some(Record { header, name })
}

pub fn list(archive: &[u8]) -> Option<impl Iterator<Item = Entry<'_>>> {
    let (count, mut directory) = directory(archive)?;
    let records = core::iter::from_fn(move || next_record(&mut directory)).take(count);
    Some(records.map(|Record { header, name }| Entry {
        name,
        size: u32_at(header, 24),
        is_directory: name.ends_with(b"/"),
    }))
}

pub fn extract(archive: &[u8], room: &mut [u8], mut file: impl FnMut(&[u8], &[u8])) -> Option<usize> {
    let (entries, mut directory) = directory(archive)?;
    let mut count = 0;
    for _ in 0..entries {
        let Record { header: entry, name } = next_record(&mut directory)?;
        let (flags, method) = (u16_at(entry, 8), u16_at(entry, 10));
        if name.ends_with(b"/") || flags & ENCRYPTED != 0 || !matches!(method, STORED | DEFLATED) {
            continue;
        }
        let (packed_len, len, local) = (u32_at(entry, 20), u32_at(entry, 24), u32_at(entry, 42));
        let local = archive.get(local..)?;
        let header = local.get(..LOCAL_HEADER).filter(|header| signature(header) == LOCAL_FILE)?;
        let start = LOCAL_HEADER + u16_at(header, 26) + u16_at(header, 28);
        let packed = local.get(start..start + packed_len)?;
        let data = if method == STORED {
            let data = room.get_mut(..packed.len())?;
            data.copy_from_slice(packed);
            data
        } else {
            let limit = len.min(room.len());
            let unpacked = inflate(packed, &mut room[..limit]).filter(|&unpacked| unpacked == len)?;
            &mut room[..unpacked]
        };
        file(name, data);
        count += 1;
    }
    Some(count)
}
