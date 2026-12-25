use super::{Image, Invalid, RELOCATION, Relocation, half, number, small};

const SECTION: usize = 64;
const SYMBOL: usize = 24;

const RELOCATIONS: u32 = 4;
const SYMBOLS: u32 = 11;

#[derive(Clone, Copy, Debug)]
pub struct Library<'a> {
    image: Image<'a>,
    symbols: &'a [[u8; SYMBOL]],
    names: &'a [u8],
}

struct Section {
    kind: u32,
    offset: u64,
    size: u64,
    link: u32,
}

impl Section {
    fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            kind: half(bytes, 4)?,
            offset: number(bytes, 24)?,
            size: number(bytes, 32)?,
            link: half(bytes, 40)?,
        })
    }
}

fn sections<'a>(image: &Image<'a>) -> impl Iterator<Item = Section> + Clone + use<'a> {
    let bytes = image.bytes;
    let (first, count) = (number(bytes, 40).unwrap_or(0), small(bytes, 60).unwrap_or(0));
    let headers = usize::try_from(first).ok().and_then(|first| bytes.get(first..)).unwrap_or_default();
    headers.as_chunks::<SECTION>().0.iter().take(count.into()).filter_map(|header| Section::read(header))
}

impl<'a> Library<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Invalid> {
        let image = Image::parse(bytes, bytes.len() as u64)?;
        let read = || {
            let symbols = sections(&image).find(|section| section.kind == SYMBOLS)?;
            let names = sections(&image).nth(symbols.link as usize)?;
            let symbols = image.stored(symbols.offset, symbols.size)?.as_chunks().0;
            Some(Self { image, symbols, names: image.stored(names.offset, names.size)? })
        };
        if image.can_move { read().ok_or(Invalid) } else { Err(Invalid) }
    }

    pub fn image(&self) -> &Image<'a> {
        &self.image
    }

    fn name(&self, symbol: &[u8]) -> Option<&'a [u8]> {
        self.names.get(half(symbol, 0)? as usize..)?.split(|&byte| byte == 0).next()
    }

    fn address(symbol: &[u8]) -> Option<u64> {
        const ELSEWHERE: u16 = 0;
        (small(symbol, 6)? != ELSEWHERE).then_some(())?;
        number(symbol, 8).filter(|&address| address != 0)
    }

    pub fn exports(&self) -> impl Iterator<Item = (&'a [u8], u64)> {
        self.symbols.iter().filter_map(|symbol| Some((self.name(symbol)?, Self::address(symbol)?)))
    }

    pub fn relocations(&self, base: u64, find: impl Fn(&[u8]) -> Option<u64>) -> impl Iterator<Item = Relocation> {
        const ADD_SYMBOL: u32 = 1;
        const SYMBOL_OF_DATA: u32 = 6;
        const SYMBOL_OF_CALL: u32 = 7;
        const ADD_BASE: u32 = 8;
        let tables = sections(&self.image).filter(|section| section.kind == RELOCATIONS);
        let entries = tables.filter_map(|table| Some(self.image.stored(table.offset, table.size)?.as_chunks().0));
        entries.flatten().filter_map(move |entry: &[u8; RELOCATION]| {
            let addend = number(entry, 16)?;
            let symbol = || {
                let symbol = self.symbols.get(half(entry, 12)? as usize)?;
                Self::address(symbol).map(|address| base.wrapping_add(address)).or_else(|| find(self.name(symbol)?))
            };
            let value = match half(entry, 8)? {
                ADD_BASE => base.wrapping_add(addend),
                SYMBOL_OF_DATA | SYMBOL_OF_CALL => symbol().unwrap_or(0),
                ADD_SYMBOL => symbol().unwrap_or(0).wrapping_add(addend),
                _ => return None,
            };
            Some(Relocation { address: base.checked_add(number(entry, 0)?)?, value })
        })
    }
}
