pub const HEADER: usize = 36;
const APIC_RECORDS: usize = 44;
const CHECKED_ROOT: usize = 20;
const HAS_RESET_REGISTER: u32 = 1 << 10;
const NAME: u8 = 0x08;
const PACKAGE: u8 = 0x12;
const BYTE: u8 = 0x0A;

fn u16_at(table: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*table.get(at..)?.first_chunk()?))
}

fn u32_at(table: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*table.get(at..)?.first_chunk()?))
}

fn u64_at(table: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*table.get(at..)?.first_chunk()?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Root {
    pub short: u32,
    pub long: Option<u64>,
}

impl Root {
    pub const SIZE: usize = 36;

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let checked = bytes.get(..CHECKED_ROOT)?;
        let sum = checked.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
        if !checked.starts_with(b"RSD PTR ") || sum != 0 {
            return None;
        }
        let long = if checked[15] >= 2 { u64_at(bytes, 24).filter(|&address| address != 0) } else { None };
        Some(Self { short: u32_at(bytes, 16)?, long })
    }
}

pub fn table_addresses(list: &[u8]) -> impl Iterator<Item = u64> {
    let size = if list.starts_with(b"XSDT") { 8 } else { 4 };
    let entries = list.get(HEADER..).unwrap_or_default().chunks_exact(size);
    entries.filter_map(move |entry| if size == 8 { u64_at(entry, 0) } else { u32_at(entry, 0).map(u64::from) })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reset {
    pub is_port: bool,
    pub address: u64,
    pub value: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fixed {
    pub power_controls: [u16; 2],
    pub events: u16,
    pub events_len: u8,
    pub command: u16,
    pub turn_on: u8,
    pub reset: Option<Reset>,
    pub definitions: u64,
}

impl Fixed {
    pub fn parse(table: &[u8]) -> Option<Self> {
        let reset = || {
            let has_register = u32_at(table, 112)? & HAS_RESET_REGISTER != 0;
            let (space, address) = (*table.get(116)?, u64_at(table, 120)?);
            let reset = Reset { is_port: space == 1, address, value: *table.get(128)? };
            (has_register && space <= 1 && address != 0).then_some(reset)
        };
        let long = u64_at(table, 140).filter(|address| (1..1 << 32).contains(address));
        Some(Self {
            power_controls: [u16_at(table, 64)?, u16_at(table, 68)?],
            events: u16_at(table, 56)?,
            events_len: *table.get(88)?,
            command: u16_at(table, 48)?,
            turn_on: *table.get(52)?,
            reset: reset(),
            definitions: long.unwrap_or(u32_at(table, 40)?.into()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApicRecord {
    Cpu { id: u8 },
    IoApic { address: u32, first_input: u32 },
    Override { line: u8, input: u32, flags: u16 },
}

pub fn apic_records(table: &[u8]) -> impl Iterator<Item = ApicRecord> {
    let mut rest = table.get(APIC_RECORDS..).unwrap_or_default();
    let records = core::iter::from_fn(move || {
        let len = usize::from(*rest.get(1)?);
        let (record, after) = rest.split_at_checked(len).filter(|_| len >= 2)?;
        rest = after;
        Some(record)
    });
    records.filter_map(|record| match record[0] {
        0 if u32_at(record, 4)? & 3 != 0 => Some(ApicRecord::Cpu { id: record[3] }),
        1 => Some(ApicRecord::IoApic { address: u32_at(record, 4)?, first_input: u32_at(record, 8)? }),
        2 => Some(ApicRecord::Override { line: record[3], input: u32_at(record, 4)?, flags: u16_at(record, 8)? }),
        _ => None,
    })
}

pub fn hpet_address(table: &[u8]) -> Option<u64> {
    u64_at(table, 44).filter(|&address| address != 0)
}

/// Finds the package by its name instead of through the namespace, so that power-off works on a machine whose
/// definitions the parser cannot follow to the end.
pub fn sleep_values(definitions: &[u8]) -> Option<[u8; 2]> {
    let is_wanted = |at: usize| {
        let before = &definitions[..at];
        definitions[at..].starts_with(b"_S5_")
            && definitions[at + 4] == PACKAGE
            && (before.ends_with(&[NAME]) || before.ends_with(&[NAME, b'\\']))
    };
    let start = (HEADER..definitions.len().saturating_sub(8)).find(|&at| is_wanted(at))? + 5;
    let elements = definitions.get(start + usize::from(definitions[start] >> 6) + 2..)?;
    let next = |bytes: &'_ [u8]| -> Option<(u8, usize)> {
        let skip = usize::from(bytes.first() == Some(&BYTE));
        Some((*bytes.get(skip)?, skip + 1))
    };
    let (first, len) = next(elements)?;
    let second = next(&elements[len..]).map_or(0, |(value, _)| value);
    Some([first, second])
}
