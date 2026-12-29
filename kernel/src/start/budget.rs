use core::arch::x86_64::__cpuid;
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::cpu::{self, fault, start as other_cpus};
use crate::linux_calls::waiting;
use crate::mappings::fault::COUNTS;
use crate::storage::{ata::STATISTICS, known_names};
use crate::task::{self, account};
use crate::{cards, display, log};

static START: AtomicU64 = AtomicU64::new(0);

const MILLION: u64 = 1_000_000;

pub fn start() {
    START.store(cpu::time_stamp(), Relaxed);
}

struct Hypervisor;

impl fmt::Display for Hypervisor {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        const HAS_HYPERVISOR: u32 = 1 << 31;
        const NAME_LEAF: u32 = 0x4000_0000;
        if __cpuid(1).ecx & HAS_HYPERVISOR == 0 {
            return out.write_str("BARE METAL (no hypervisor-present bit)");
        }
        let leaf = __cpuid(NAME_LEAF);
        if leaf.eax < NAME_LEAF {
            return out.write_str("a hypervisor that declines to name itself");
        }
        let name = [leaf.ebx, leaf.ecx, leaf.edx].map(u32::to_le_bytes);
        match name.as_flattened() {
            [b'T', b'C', b'G', ..] => out.write_str("QEMU TCG -- every guest instruction is EMULATED"),
            [b'K', b'V', b'M', ..] => out.write_str("KVM -- guest code runs NATIVE on the host CPU"),
            name => write!(out, "{}", name.escape_ascii()),
        }
    }
}

fn report_disk() -> u64 {
    let [commands, by_dma, sectors, hits, cycles] =
        [&STATISTICS.commands, &STATISTICS.commands_by_dma, &STATISTICS.sectors, &STATISTICS.hits, &STATISTICS.cycles]
            .map(|count| count.load(Relaxed));
    let cycles = cycles + STATISTICS.hit_cycles.load(Relaxed);
    log!(
        "[budget]   disk     {:7} Mcycles elapsed   {commands} commands ({by_dma} by DMA), {sectors} sectors ({} KiB), \
         {hits} cache hits",
        cycles / MILLION,
        sectors / 2
    );
    if let Some(sectors) = sectors.checked_div(commands) {
        log!(
            "[budget]                                 {sectors} sectors per command -- 1 means every multi-sector \
             request is being shredded"
        );
    }
    cycles
}

fn report_faults() -> u64 {
    let [count, cycles, repaired] =
        [&fault::FAULTS, &fault::FAULT_CYCLES, &fault::REPAIRED_FAULTS].map(|count| count.load(Relaxed));
    log!(
        "[budget]   faults   {:7} Mcycles elapsed   {count} ring-3 faults, {repaired} repaired by demand paging",
        cycles / MILLION
    );
    let [from_files, empty, copied, outdated] =
        [&COUNTS.from_files, &COUNTS.empty, &COUNTS.copied, &COUNTS.outdated].map(|count| count.load(Relaxed));
    log!("[budget]     {from_files:8} MAJOR   filled from a file (16-page readahead in front of them)");
    log!("[budget]     {empty:8} MINOR   demand-zero anonymous: no readahead, no disk");
    log!("[budget]     {copied:8} COW     a write to a page inherited from a fork");
    log!("[budget]     {outdated:8} STALE   the PTE already allowed it: a stale TLB entry, invalidated and retried");
    let unknown = count.saturating_sub(from_files + empty + copied + outdated);
    if unknown > 0 {
        log!("[budget]     {unknown:8} UNCLASSIFIED -- faults the handler took that none of the above explains");
    }
    let repairs = task::REPAIRS.load(Relaxed);
    if repairs > 0 {
        log!("[budget]     {repairs:8} threads ran with a wrong thread pointer, which was loaded again");
    }
    if copied > from_files + empty {
        log!("[budget]     COPY-ON-WRITE DOMINATES: the cost is fork, not the disk and not demand-zero");
    }
    cycles
}

fn report_stacks() {
    if let Some(account::Deepest { name, left, size }) = account::deepest_stack() {
        let used = (size - left) * 100 / size;
        let name = name.split(|&byte| byte == 0).next().filter(|name| !name.is_empty()).unwrap_or(b"?").escape_ascii();
        let warning = if left < size / 8 {
            "  <-- UNDER 12% LEFT: an interrupt at that depth can write past the bottom"
        } else {
            ""
        };
        log!(
            "[budget]   kstack   {left} byte(s) free at the deepest sample, of {size} ({used}% used), in \
             '{name}'{warning}"
        );
    }
    let [samples, elsewhere] = [&account::STACK_SAMPLES, &account::SAMPLES_ELSEWHERE].map(|count| count.load(Relaxed));
    log!("[budget]   kstack   from {samples} on-stack sample(s), {elsewhere} discarded off-stack");
}

fn report_console() -> u64 {
    let display::console::Statistics { lines, scrolls, cycles } = display::console::statistics();
    log!("[budget]   console  {:7} Mcycles elapsed   {lines} lines, {scrolls} full-screen scrolls", cycles / MILLION);
    cycles
}

fn report_unknown(named: u64, busy: u64) {
    const TOLERATED_PERCENT: u64 = 25;
    let percent = (named * 100 / busy).min(100);
    let unknown_percent = 100 - percent;
    log!(
        "[budget]   the largest NAMED cost is {} Mcycles against {} Mcycles busy: at most {percent}%",
        named / MILLION,
        busy / MILLION
    );
    let verdict = if unknown_percent > TOLERATED_PERCENT {
        "THE BUDGET CANNOT SAY WHERE THAT WENT. Do not draw a conclusion from it; go instrument it."
    } else {
        "within tolerance: the named buckets do explain this boot."
    };
    let unknown = busy.saturating_sub(named) / MILLION;
    log!("[budget]   UNATTRIBUTED {unknown} Mcycles = {unknown_percent}% of busy -- {verdict}");
}

fn report_shape(idle: u64, available: u64) {
    const MOSTLY_IDLE_PERCENT: u64 = 60;
    let percent = (idle * 100).checked_div(available).unwrap_or(0);
    if percent < MOSTLY_IDLE_PERCENT {
        return log!(
            "[budget]   SHAPE: {percent}% of core-time was IDLE, so this boot is THROUGHPUT-bound: the named work is \
             on the critical path"
        );
    }
    log!(
        "[budget]   SHAPE: {percent}% of core-time was IDLE, so this boot is LATENCY-bound: making the named work \
         cheaper cannot"
    );
    log!("[budget]          move the wall clock. Find what the critical path WAITS FOR.");
}

pub fn report(when: &str) {
    let elapsed = cpu::time_stamp() - START.load(Relaxed);
    let cpus = cpu::count().max(1);
    let available = elapsed * cpus as u64;
    let idle = other_cpus::IDLE_CYCLES.load(Relaxed);
    let busy = available.saturating_sub(idle);
    log!("\n[budget] {when}");
    log!(
        "[budget]   {} Mcycles wall x {cpus} cores = {} Mcycles available, {} idle, {} BUSY",
        elapsed / MILLION,
        available / MILLION,
        idle / MILLION,
        busy / MILLION
    );
    log!("[budget]   these are ELAPSED sums and overlap each other and idle -- upper bounds,");
    log!("[budget]   not shares. The COUNTS are exact; reason from those.");
    let disk = report_disk();
    let faults = report_faults();
    report_stacks();
    waiting::log_naps();
    known_names::log_use();
    let named = disk.max(faults) + report_console();
    log!("[budget]   running under: {Hypervisor}");
    if busy > 0 {
        report_unknown(named, busy);
        report_shape(idle, available);
        cards::report();
    }
}
