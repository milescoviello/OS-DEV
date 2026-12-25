use core::ffi::{CStr, c_char};
use core::fmt::{self, Write};

use crate::log;
use crate::memory::stacks;

const MOST_CALLS: usize = 24;

const FIRST_GIBIBYTE: core::ops::Range<usize> = 0x1000..0x4000_0000;

unsafe extern "C" {
    static stack_bottom: u8;
    static stack_top: u8;
}

#[repr(C)]
struct Symbol {
    address: u64,
    name: *const c_char,
}

#[cfg(test)]
fn table() -> &'static [Symbol] {
    &[]
}

#[cfg(not(test))]
fn table() -> &'static [Symbol] {
    unsafe extern "C" {
        static symbols: Symbol;
        static symbols_end: Symbol;
    }
    let start = &raw const symbols;
    // SAFETY: the build generates the table between the two, and nothing writes to it.
    unsafe { core::slice::from_raw_parts(start, (&raw const symbols_end).offset_from_unsigned(start)) }
}

fn name(symbol: &Symbol) -> &'static CStr {
    // SAFETY: every name in the table is a C string in the kernel's image.
    unsafe { CStr::from_ptr(symbol.name) }
}

fn nearest(table: &[Symbol], address: u64) -> Option<(&Symbol, u64)> {
    let after = table.partition_point(|symbol| symbol.address <= address);
    let symbol = &table[after.checked_sub(1)?];
    Some((symbol, address - symbol.address))
}

pub struct Name(pub u64);

impl fmt::Display for Name {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let name = nearest(table(), self.0).map_or(c"?", |(symbol, _)| name(symbol));
        name.to_bytes().utf8_chunks().try_for_each(|part| out.write_str(part.valid()))
    }
}

pub struct FunctionName(pub u64);

impl fmt::Display for FunctionName {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let found = nearest(table(), self.0);
        out.write_str(found.and_then(|(symbol, _)| name(symbol).to_str().ok()).unwrap_or("?"))
    }
}

pub fn print_all(out: &mut impl Write) -> fmt::Result {
    table()
        .iter()
        .try_for_each(|symbol| writeln!(out, "{:x} {}", symbol.address, name(symbol).to_bytes().escape_ascii()))
}

pub fn address_of(wanted: &[u8]) -> Option<u64> {
    table().iter().find(|symbol| name(symbol).to_bytes() == wanted).map(|symbol| symbol.address)
}

pub fn start_of_function(address: u64) -> u64 {
    nearest(table(), address).map_or(address, |(symbol, _)| symbol.address)
}

pub struct Place(pub u64);

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match nearest(table(), self.0) {
            Some((_, offset)) => write!(out, "{}+{offset:#x}", Name(self.0)),
            None => write!(out, "{:#018x}", self.0),
        }
    }
}

/// A fault while the kernel reports a fault would stop the report, so only addresses that are always mapped count.
fn is_on_a_stack(frame: usize) -> bool {
    let boot_stack = (&raw const stack_bottom).addr()..(&raw const stack_top).addr();
    frame.is_multiple_of(8)
        && (stacks::is_in_window(frame as u64)
            || [FIRST_GIBIBYTE, boot_stack].iter().any(|stack| stack.contains(&frame)))
}

pub fn print_calls(instruction: u64, frame: u64) {
    log!("  call trace:");
    log!("    [0] {}", Place(instruction));
    let mut frame = frame as usize;
    for depth in 1..=MOST_CALLS {
        if !is_on_a_stack(frame) {
            break;
        }
        // SAFETY: `frame` is an aligned address on a stack, where each function saves these two values.
        let [caller, return_address] = unsafe { core::ptr::with_exposed_provenance::<[u64; 2]>(frame).read() };
        if return_address == 0 {
            break;
        }
        log!("    [{depth}] {}", Place(return_address));
        if caller as usize <= frame {
            break;
        }
        frame = caller as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_belongs_to_the_last_symbol_before_it() {
        let table = [(16, c"first"), (32, c"second")].map(|(address, name)| Symbol { address, name: name.as_ptr() });
        let find = |address| nearest(&table, address).map(|(symbol, offset)| (name(symbol), offset));
        assert_eq!(find(15), None);
        assert_eq!(find(16), Some((c"first", 0)));
        assert_eq!(find(31), Some((c"first", 15)));
        assert_eq!(find(4000), Some((c"second", 3968)));
    }
}
