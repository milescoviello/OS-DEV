use alloc::vec::Vec;

use super::heap::Value;
use super::tree::{Field, FieldPlace, Region, What};
use super::{Error, Machine, Result, Space};
use crate::namespace::{Kind, Name};

const SYSTEM_MEMORY: u8 = 0;
const SYSTEM_PORTS: u8 = 1;
const PCI_SETTINGS: u8 = 2;
const EMBEDDED_CONTROLLER: u8 = 3;
const SECOND_BUS: u64 = 0x19;
const ADDRESS: Name = *b"_ADR";
const BUS_NUMBER: Name = *b"_BBN";

const KEEPS_REST: u8 = 0;
const SETS_REST: u8 = 1;

struct Part {
    at: u64,
    unit: usize,
    shift: usize,
    bits: usize,
    done: usize,
}

fn mask(bits: usize) -> u64 {
    if bits >= 64 { u64::MAX } else { (1 << bits) - 1 }
}

/// A field without a size of access is read with the smallest one that holds it, because some registers do something
/// when they are read.
fn unit_of(field: &Field, most: usize) -> usize {
    match field.flags & 15 {
        width @ 2..=4 => (1 << (width - 1)).min(most),
        0 => {
            let holds = |bytes: usize| field.at / (bytes * 8) == (field.at + field.bits - 1) / (bytes * 8);
            [1, 2, 4, 8].into_iter().find(|&bytes| bytes >= most || holds(bytes)).unwrap_or(most)
        }
        _ => 1,
    }
}

fn parts(field: &Field, unit: usize) -> impl Iterator<Item = Part> {
    let (at, bits) = (field.at, field.bits);
    let mut done = 0;
    core::iter::from_fn(move || {
        let place = at + done;
        let shift = place % (unit * 8);
        let part =
            Part { at: (place / 8 / unit * unit) as u64, unit, shift, bits: (unit * 8 - shift).min(bits - done), done };
        done += part.bits;
        (part.bits != 0).then_some(part)
    })
}

pub fn get_bits(bytes: &[u8], at: usize, bits: usize) -> u64 {
    (0..bits.min(64)).fold(0, |value, bit| {
        let place = at + bit;
        let is_set = bytes.get(place / 8).is_some_and(|byte| byte >> (place % 8) & 1 != 0);
        value | u64::from(is_set) << bit
    })
}

pub fn set_bits(bytes: &mut [u8], at: usize, bits: usize, value: u64) {
    for bit in 0..bits.min(64) {
        let place = at + bit;
        if let Some(byte) = bytes.get_mut(place / 8) {
            *byte = *byte & !(1 << (place % 8)) | ((value >> bit & 1) as u8) << (place % 8);
        }
    }
}

impl Machine<'_, '_> {
    /// Behind a bridge, the bus has the number that the bridge was given.
    fn pci_place(&mut self, node: usize, depth: usize) -> Result<(u8, u8, u8)> {
        let mut device = node;
        while !matches!(self.tree.node(device).what, What::Place(Kind::Device)) {
            if device == self.tree.node(device).parent {
                return Err(Error::NoDevice);
            }
            device = self.tree.node(device).parent;
        }
        let address = self.integer_in(device, ADDRESS)?.unwrap_or(0);
        let parent = self.tree.node(device).parent;
        let bus = if let Some(bus) = self.integer_in(parent, BUS_NUMBER)? {
            bus as u8
        } else if depth != 0 && self.tree.child(parent, ADDRESS).is_some() && self.is_bridge(parent) {
            let (bus, slot, function) = self.pci_place(parent, depth - 1)?;
            self.host.read(Space::Pci { bus, slot, function }, SECOND_BUS, 1).ok_or(Error::Hardware)? as u8
        } else {
            0
        };
        Ok((bus, (address >> 16) as u8, address as u8))
    }

    /// The first bridge has a name for its kind, and no address on a bus above it.
    fn is_bridge(&self, node: usize) -> bool {
        self.tree.child(node, *b"_HID").is_none()
    }

    fn integer_in(&mut self, node: usize, name: Name) -> Result<Option<u64>> {
        let Some(child) = self.tree.child(node, name) else { return Ok(None) };
        let value = self.call(child, &[])?;
        self.integer(value).map(Some)
    }

    fn space_of(&mut self, region: usize) -> Result<(Space, Region, usize)> {
        let What::Region(own) = self.tree.node(region).what else { return Err(Error::NotAField) };
        Ok(match own.space {
            SYSTEM_MEMORY => (Space::Memory, own, 8),
            SYSTEM_PORTS => (Space::Ports, own, 4),
            PCI_SETTINGS => {
                let (bus, slot, function) = self.pci_place(region, 8)?;
                (Space::Pci { bus, slot, function }, own, 4)
            }
            EMBEDDED_CONTROLLER => (Space::Controller, own, 1),
            space => return Err(Error::Space(space)),
        })
    }

    fn read_part(&mut self, (space, region): (Space, Region), part: &Part) -> Result<u64> {
        if part.at >= region.len {
            return Err(Error::OutOfRegion);
        }
        self.host.read(space, region.start + part.at, part.unit).ok_or(Error::Hardware)
    }

    pub fn read_field(&mut self, field: &Field) -> Result<Value> {
        let mut value = Vec::new();
        value.try_reserve_exact(field.bits.div_ceil(8)).map_err(|_| Error::NoMemory)?;
        value.resize(field.bits.div_ceil(8), 0);
        match field.place {
            FieldPlace::Region(region) => self.read_region(region, field, &mut value)?,
            FieldPlace::InBank { region, bank, value: number } => {
                self.write_node(bank, number)?;
                self.read_region(region, field, &mut value)?;
            }
            FieldPlace::Behind { index, data } => {
                for part in parts(field, unit_of(field, 4)) {
                    self.write_node(index, part.at)?;
                    let whole = self.read_node(data)?;
                    set_bits(&mut value, part.done, part.bits, whole >> part.shift);
                }
            }
        }
        if field.bits > 64 {
            return Ok(Value::Buffer(self.heap.bytes_of(&value)?));
        }
        Ok(Value::Integer(get_bits(&value, 0, field.bits)))
    }

    fn read_region(&mut self, region: usize, field: &Field, value: &mut [u8]) -> Result<()> {
        let (space, own, most) = self.space_of(region)?;
        for part in parts(field, unit_of(field, most)) {
            let whole = self.read_part((space, own), &part)?;
            set_bits(value, part.done, part.bits, whole >> part.shift);
        }
        Ok(())
    }

    fn with_rest(
        &mut self,
        field: &Field,
        part: &Part,
        value: u64,
        read: impl FnOnce(&mut Self) -> Result<u64>,
    ) -> Result<u64> {
        let own = mask(part.bits) << part.shift;
        let value = value << part.shift & own;
        if part.bits == part.unit * 8 {
            return Ok(value);
        }
        Ok(match field.flags >> 5 & 3 {
            KEEPS_REST => read(self)? & !own | value,
            SETS_REST => mask(part.unit * 8) & !own | value,
            _ => value,
        })
    }

    pub fn write_field(&mut self, field: &Field, value: &[u8]) -> Result<()> {
        match field.place {
            FieldPlace::Region(region) => self.write_region(region, field, value),
            FieldPlace::InBank { region, bank, value: number } => {
                self.write_node(bank, number)?;
                self.write_region(region, field, value)
            }
            FieldPlace::Behind { index, data } => {
                for part in parts(field, unit_of(field, 4)) {
                    self.write_node(index, part.at)?;
                    let own = get_bits(value, part.done, part.bits);
                    let whole = self.with_rest(field, &part, own, |machine| machine.read_node(data))?;
                    self.write_node(index, part.at)?;
                    self.write_node(data, whole)?;
                }
                Ok(())
            }
        }
    }

    fn write_region(&mut self, region: usize, field: &Field, value: &[u8]) -> Result<()> {
        let (space, own, most) = self.space_of(region)?;
        for part in parts(field, unit_of(field, most)) {
            let bits = get_bits(value, part.done, part.bits);
            let whole = self.with_rest(field, &part, bits, |machine| machine.read_part((space, own), &part))?;
            if part.at >= own.len {
                return Err(Error::OutOfRegion);
            }
            self.host.write(space, own.start + part.at, part.unit, whole).ok_or(Error::Hardware)?;
        }
        Ok(())
    }

    fn read_node(&mut self, node: usize) -> Result<u64> {
        let value = self.load_node(node)?;
        self.integer(value)
    }

    fn write_node(&mut self, node: usize, value: u64) -> Result<()> {
        self.store_node(node, Value::Integer(value))
    }
}
