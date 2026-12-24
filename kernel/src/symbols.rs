use core::ffi::{CStr, c_char, c_ulong};
use core::fmt;

use capi::export;

use crate::bindings::{ksym, ksyms, ksyms_count};
use crate::log;

const MOST_CALLS: usize = 24;

const FIRST_GIBIBYTE: core::ops::Range<usize> = 0x1000..0x4000_0000;
const TASK_STACKS: core::ops::Range<usize> = 0xFFFF_9040_0000_0000..0xFFFF_9080_0000_0000;

unsafe extern "C" {
    static stack_bottom: u8;
    static stack_top: u8;
}

fn table() -> &'static [ksym] {
    // SAFETY: the build generates the table and its length together, and nothing writes to them.
    unsafe { core::slice::from_raw_parts((&raw const ksyms).cast(), usize::try_from(ksyms_count).unwrap_or(0)) }
}

fn name(symbol: &ksym) -> &'static CStr {
    // SAFETY: every name in the table is a C string in the kernel's image.
    unsafe { CStr::from_ptr(symbol.name) }
}

fn nearest(table: &[ksym], address: c_ulong) -> Option<(&ksym, c_ulong)> {
    let after = table.partition_point(|symbol| symbol.addr <= address);
    let symbol = &table[after.checked_sub(1)?];
    Some((symbol, address - symbol.addr))
}

struct Place(c_ulong);

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let Some((symbol, offset)) = nearest(table(), self.0) else { return write!(out, "{:#018x}", self.0) };
        for part in name(symbol).to_bytes().utf8_chunks() {
            out.write_str(part.valid())?;
        }
        write!(out, "+{offset:#x}")
    }
}

/// A fault while the kernel reports a fault would stop the report, so only addresses that are always mapped count.
fn is_on_a_stack(frame: usize) -> bool {
    let boot_stack = (&raw const stack_bottom).addr()..(&raw const stack_top).addr();
    frame.is_multiple_of(8) && [FIRST_GIBIBYTE, TASK_STACKS, boot_stack].iter().any(|stack| stack.contains(&frame))
}

fn print_calls(instruction: c_ulong, frame: c_ulong) {
    log!("  call trace:");
    log!("    [0] {}", Place(instruction));
    let mut frame = frame as usize;
    for depth in 1..=MOST_CALLS {
        if !is_on_a_stack(frame) {
            break;
        }
        // SAFETY: `frame` is an aligned address on a stack, where each function saves these two values.
        let [caller, return_address] = unsafe { core::ptr::with_exposed_provenance::<[c_ulong; 2]>(frame).read() };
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

export! {
    fn backtrace(instruction: c_ulong, frame: c_ulong) { print_calls(instruction, frame) }
}

export! {
    unsafe fn ksym_lookup(address: c_ulong, offset: *mut c_ulong) -> *const c_char {
        let Some((symbol, distance)) = nearest(table(), address) else { return core::ptr::null() };
        if let Some(offset) = offset.as_mut() {
            *offset = distance;
        }
        symbol.name
    }
    unsafe fn ksym_addr(wanted: *const c_char) -> c_ulong {
        if wanted.is_null() {
            return 0;
        }
        let wanted = CStr::from_ptr(wanted);
        table().iter().find(|symbol| name(symbol) == wanted).map_or(0, |symbol| symbol.addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_belongs_to_the_last_symbol_before_it() {
        let table = [(16, c"first"), (32, c"second")].map(|(addr, name)| ksym { addr, name: name.as_ptr() });
        let find = |address| nearest(&table, address).map(|(symbol, offset)| (name(symbol), offset));
        assert_eq!(find(15), None);
        assert_eq!(find(16), Some((c"first", 0)));
        assert_eq!(find(31), Some((c"first", 15)));
        assert_eq!(find(4000), Some((c"second", 3968)));
    }
}
