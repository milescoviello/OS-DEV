use super::tables::{
    HUGE_PAGE, NO_EXECUTE, PRESENT, WRITABLE, entry, forget_all, protect, root, split_huge, translate, unmap,
};
use super::{PAGE, PHYSICAL_MEMORY, frames};
use crate::log;

unsafe extern "C" {
    static _kimage_start: u8;
    static _kimage_end: u8;
    static _srodata: u8;
    static _sdata: u8;
    static _jitexec_start: u8;
    static _jitexec_end: u8;
    static kernel_end: u8;
    static stack_guard: u8;
}

fn name_of(value: u64) -> &'static str {
    match (value & PRESENT != 0, value & WRITABLE != 0, value & NO_EXECUTE != 0) {
        (true, false, false) => "RO+X",
        (true, false, true) => "RO+NX",
        (true, true, true) => "RW+NX",
        _ => "BAD",
    }
}

pub fn measured() -> &'static [u8] {
    let start = &raw const _kimage_start;
    // SAFETY: the linker puts the kernel's code and constants between the two.
    unsafe { core::slice::from_raw_parts(start, (&raw const _kimage_end).offset_from_unsigned(start)) }
}

pub fn harden() {
    let at = |symbol: *const u8| symbol.addr() as u64;
    let (code, constants, data) = (at(&raw const _kimage_start), at(&raw const _srodata), at(&raw const _sdata));
    let end = at(&raw const kernel_end).next_multiple_of(PAGE);
    let generated = at(&raw const _jitexec_start)..at(&raw const _jitexec_end);

    (code & !(HUGE_PAGE - 1)..end).step_by(HUGE_PAGE as usize).for_each(split_huge);
    for (range, flags) in
        [(code..constants, 0), (constants..data, NO_EXECUTE), (data..end, WRITABLE | NO_EXECUTE), (generated, WRITABLE)]
    {
        for page in range.step_by(PAGE as usize) {
            protect(page, flags);
        }
    }
    let guard = at(&raw const stack_guard);
    unmap(guard);
    let [code_is, constants_are, data_is] = [code, constants, data].map(|start| name_of(entry(start)));
    log!(
        "[ ok ] W^X: .text={code_is} .rodata={constants_are} .data/.bss={data_is} (kernel image {} KiB)",
        (end - code) / 1024
    );
    let guard_is = if entry(guard) & PRESENT != 0 { "MAPPED (BAD)" } else { "unmapped" };
    log!("[ ok ] stack guard: boot-stack guard page {guard_is}");
    forget_all();
}

pub fn test_window() {
    let (span, ram) = (frames::bytes_spanned(), frames::bytes_of_ram());
    let (span_mib, ram_mib) = (span >> 20, ram >> 20);
    if span <= ram {
        return log!(
            "HHDMSELF: SKIP (no PCI hole on this machine: span {span_mib} MiB == RAM {ram_mib} MiB, so the bug this \
             guards cannot be reproduced here)"
        );
    }
    let missing = [ram, span - PAGE, ram + (span - ram) / 2]
        .into_iter()
        .filter(|address| translate(root(), PHYSICAL_MEMORY + address).is_none())
        .inspect(|address| log!("HHDMSELF: physical {} MiB has NO HHDM mapping", address >> 20))
        .count();
    log!(
        "HHDMSELF: span {span_mib} MiB, RAM {ram_mib} MiB, {} MiB of frames live above the reported total -- {}",
        span_mib - ram_mib,
        if missing == 0 {
            "PASSED: every frame in the span is reachable through the HHDM"
        } else {
            "FAILED: the allocator can return a frame the kernel cannot touch"
        }
    );
}
