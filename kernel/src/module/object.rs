use alloc::vec::Vec;

const RELOCATABLE: u16 = 1;
const X86_64: u16 = 62;
const FILE_HEADER: usize = 64;
const SECTION_HEADER: usize = 64;
const SYMBOL: usize = 24;
const RELOCATION: usize = 24;
const MOST_SECTIONS: usize = 64;
const LARGEST_ALIGN: u64 = 4096;

const CONTENT: u32 = 1;
const SYMBOLS: u32 = 2;
const RELOCATIONS: u32 = 4;
const ZEROS: u32 = 8;
const IS_LOADED: u64 = 0x2;

const ABSOLUTE_64: u32 = 1;
const RELATIVE_32: u32 = 2;
const CALL_32: u32 = 4;
const UNSIGNED_32: u32 = 10;
const SIGNED_32: u32 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotAnObject,
    WrongKind,
    BadSections,
    TooLarge,
    BadSymbols,
    BadRelocation,
    UnknownSymbol,
}

struct Section<'a> {
    kind: u32,
    flags: u64,
    size: usize,
    align: u64,
    link: usize,
    info: usize,
    bytes: &'a [u8],
}

struct Symbol<'a> {
    name: &'a [u8],
    section: usize,
    value: u64,
}

pub struct Loaded {
    pub bytes: Vec<u8>,
    pub start: Option<usize>,
    pub end: Option<usize>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn part(bytes: &[u8], start: u64, size: u64) -> Option<&[u8]> {
    let start = usize::try_from(start).ok()?;
    bytes.get(start..start.checked_add(usize::try_from(size).ok()?)?)
}

fn section<'a>(image: &'a [u8], header: &[u8]) -> Option<Section<'a>> {
    let (kind, start, size) = (u32_at(header, 4)?, u64_at(header, 24)?, u64_at(header, 32)?);
    Some(Section {
        kind,
        flags: u64_at(header, 8)?,
        size: usize::try_from(size).ok()?,
        align: u64_at(header, 48)?.max(1),
        link: u32_at(header, 40)? as usize,
        info: u32_at(header, 44)? as usize,
        bytes: if kind == ZEROS { &[] } else { part(image, start, size)? },
    })
}

fn sections(image: &[u8]) -> Result<Vec<Section<'_>>, Error> {
    let file = image.get(..FILE_HEADER).filter(|file| file.starts_with(b"\x7FELF")).ok_or(Error::NotAnObject)?;
    let kind = (u16_at(file, 16), u16_at(file, 18));
    if kind != (Some(RELOCATABLE), Some(X86_64)) {
        return Err(Error::WrongKind);
    }
    let read = || {
        let (start, size, count) = (u64_at(file, 40)?, u16_at(file, 58)?, usize::from(u16_at(file, 60)?));
        if usize::from(size) != SECTION_HEADER || !(1..=MOST_SECTIONS).contains(&count) {
            return None;
        }
        let headers = part(image, start, (count * SECTION_HEADER) as u64)?;
        let mut sections = Vec::new();
        sections.try_reserve_exact(count).ok()?;
        for header in headers.as_chunks::<SECTION_HEADER>().0 {
            sections.push(section(image, header)?);
        }
        Some(sections)
    };
    read().ok_or(Error::BadSections)
}

fn symbols<'a>(sections: &[Section<'a>]) -> Option<impl Fn(usize) -> Option<Symbol<'a>> + use<'a>> {
    let table = sections.iter().find(|section| section.kind == SYMBOLS)?;
    let (entries, names) = (table.bytes, sections.get(table.link)?.bytes);
    Some(move |number: usize| {
        let entry = entries.as_chunks::<SYMBOL>().0.get(number)?;
        let name = names.get(u32_at(entry, 0)? as usize..)?;
        Some(Symbol {
            name: name.split(|&byte| byte == 0).next()?,
            section: u16_at(entry, 6)?.into(),
            value: u64_at(entry, 8)?,
        })
    })
}

/// Lays the module out as if its first byte were at `base`. Nothing runs before every part of it is in place.
pub fn load(image: &[u8], base: u64, room: usize, find: impl Fn(&[u8]) -> Option<u64>) -> Result<Loaded, Error> {
    let sections = sections(image)?;
    let mut bytes = Vec::new();
    let mut places = [None; MOST_SECTIONS];
    for (place, section) in places.iter_mut().zip(&sections) {
        if section.flags & IS_LOADED == 0 || section.kind != CONTENT && section.kind != ZEROS {
            continue;
        }
        if !section.align.is_power_of_two() || section.align > LARGEST_ALIGN {
            return Err(Error::BadSections);
        }
        let at = ((base + bytes.len() as u64).next_multiple_of(section.align) - base) as usize;
        let end = at.checked_add(section.size).filter(|&end| end <= room).ok_or(Error::TooLarge)?;
        bytes.try_reserve(end - bytes.len()).map_err(|_| Error::TooLarge)?;
        bytes.resize(at, 0);
        bytes.extend_from_slice(section.bytes);
        bytes.resize(end, 0);
        *place = Some(at);
    }

    let symbol = symbols(&sections).ok_or(Error::BadSymbols)?;
    let place_of = |section: usize| places.get(section).copied().flatten();
    for section in sections.iter().filter(|section| section.kind == RELOCATIONS) {
        let Some(target) = place_of(section.info) else { continue };
        let size = sections[section.info].size;
        for entry in section.bytes.as_chunks::<RELOCATION>().0 {
            let fix = || {
                let (offset, info) = (usize::try_from(u64_at(entry, 0)?).ok()?, u64_at(entry, 8)?);
                let symbol = symbol((info >> 32) as usize)?;
                let address = match place_of(symbol.section) {
                    Some(place) => base + place as u64,
                    None if symbol.section == 0 => {
                        return Some(find(symbol.name).map(|address| (offset, info, address)));
                    }
                    None => 0,
                };
                Some(Some((offset, info, address.wrapping_add(symbol.value))))
            };
            let (offset, info, address) = fix().ok_or(Error::BadRelocation)?.ok_or(Error::UnknownSymbol)?;
            let value = address.wrapping_add(u64_at(entry, 16).ok_or(Error::BadRelocation)?);
            let own = (base + target as u64).wrapping_add(offset as u64);
            relocate(&mut bytes[target..target + size], offset, info as u32, value, own).ok_or(Error::BadRelocation)?;
        }
    }

    let count = sections.iter().find(|section| section.kind == SYMBOLS).map_or(0, |table| table.bytes.len() / SYMBOL);
    let entry = |name: &[u8]| {
        let mut named = (0..count).filter_map(&symbol).filter(|symbol| symbol.name == name);
        let place = named.find_map(|symbol| place_of(symbol.section)?.checked_add(usize::try_from(symbol.value).ok()?));
        place.filter(|&place| place < bytes.len())
    };
    let (start, end) = (entry(b"mod_init"), entry(b"mod_exit"));
    Ok(Loaded { start, end, bytes })
}

fn relocate(section: &mut [u8], offset: usize, kind: u32, value: u64, own_address: u64) -> Option<()> {
    let value = match kind {
        ABSOLUTE_64 => value,
        RELATIVE_32 | CALL_32 => value.wrapping_sub(own_address),
        UNSIGNED_32 | SIGNED_32 => value,
        _ => return None,
    };
    let bytes = value.to_le_bytes();
    let bytes = if kind == ABSOLUTE_64 { &bytes[..] } else { &bytes[..4] };
    section.get_mut(offset..offset.checked_add(bytes.len())?)?.copy_from_slice(bytes);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::Rng;

    const BASE: u64 = 0xFFFF_FFFF_8010_0000;
    const TIMER: u64 = 0xFFFF_FFFF_8000_1234;

    fn put(image: &mut [u8], at: usize, bytes: &[u8]) {
        image[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn header(kind: u32, flags: u64, start: usize, size: usize, link: u32, info: u32, align: u64) -> [u8; 64] {
        let mut header = [0; 64];
        put(&mut header, 4, &kind.to_le_bytes());
        put(&mut header, 8, &flags.to_le_bytes());
        put(&mut header, 24, &(start as u64).to_le_bytes());
        put(&mut header, 32, &(size as u64).to_le_bytes());
        put(&mut header, 40, &link.to_le_bytes());
        put(&mut header, 44, &info.to_le_bytes());
        put(&mut header, 48, &align.to_le_bytes());
        header
    }

    fn object() -> Vec<u8> {
        const NAMES: &[u8] = b"\0mod_init\0mod_exit\0timer_ms\0";
        let symbol = |name: u32, section: u16, value: u64| {
            [&name.to_le_bytes()[..], &[0x12, 0], &section.to_le_bytes(), &value.to_le_bytes(), &[0; 8]].concat()
        };
        let relocation = |offset: u64, symbol: u64, kind: u64, addend: i64| {
            [offset.to_le_bytes(), (symbol << 32 | kind).to_le_bytes(), addend.to_le_bytes()].concat()
        };
        let symbols = [symbol(0, 0, 0), symbol(1, 1, 0), symbol(10, 1, 4), symbol(19, 0, 0), symbol(0, 2, 8)].concat();
        let relocations = [relocation(0, 3, 4, -4), relocation(8, 4, 1, 1)].concat();
        let parts: [&[u8]; 4] = [&[0xCC; 16], &symbols, NAMES, &relocations];
        let mut image = vec![0; 64];
        let mut starts = Vec::new();
        for part in parts {
            starts.push((image.len(), part.len()));
            image.extend_from_slice(part);
        }
        let start = image.len() as u64;
        image.extend_from_slice(&[0; 64]);
        image.extend_from_slice(&header(CONTENT, IS_LOADED, starts[0].0, starts[0].1, 0, 0, 16));
        image.extend_from_slice(&header(ZEROS, IS_LOADED, 0, 32, 0, 0, 64));
        image.extend_from_slice(&header(SYMBOLS, 0, starts[1].0, starts[1].1, 4, 0, 8));
        image.extend_from_slice(&header(3, 0, starts[2].0, starts[2].1, 0, 0, 1));
        image.extend_from_slice(&header(RELOCATIONS, 0, starts[3].0, starts[3].1, 3, 1, 8));
        put(&mut image, 0, b"\x7FELF");
        put(&mut image, 16, &[1, 0, 62, 0]);
        put(&mut image, 40, &start.to_le_bytes());
        put(&mut image, 58, &[64, 0, 6, 0]);
        image
    }

    fn find(name: &[u8]) -> Option<u64> {
        (name == b"timer_ms").then_some(TIMER)
    }

    #[test]
    fn a_module_calls_the_kernel_and_reaches_its_own_data() {
        let loaded = load(&object(), BASE, 4096, find).expect("the module");
        assert_eq!((loaded.bytes.len(), loaded.start, loaded.end), (96, Some(0), Some(4)));
        let call = i32::from_le_bytes(*loaded.bytes.first_chunk().expect("a call"));
        assert_eq!(BASE.wrapping_add(4).wrapping_add_signed(call.into()), TIMER);
        assert_eq!(u64_at(&loaded.bytes, 8), Some(BASE + 64 + 8 + 1));
    }

    #[test]
    fn a_module_that_needs_something_unknown_or_too_much_room_is_refused() {
        assert_eq!(load(&object(), BASE, 4096, |_| None).err(), Some(Error::UnknownSymbol));
        assert_eq!(load(&object(), BASE, 80, find).err(), Some(Error::TooLarge));
        assert_eq!(load(b"\x7FELF", BASE, 4096, find).err(), Some(Error::NotAnObject));
    }

    #[test]
    fn damaged_modules_never_panic() {
        let (object, mut rng) = (object(), Rng::new(43));
        for _ in 0..50_000 {
            let mut damaged = object.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(damaged.len() as u32);
                damaged[at] = rng.byte();
            }
            damaged.truncate(1 + rng.below(object.len() as u32 * 2));
            let _ = load(&damaged, BASE, 4096, find);
        }
    }
}
