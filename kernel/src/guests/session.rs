use core::arch::{asm, naked_asm};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use guests::controls::field::*;

use super::support::{EXCHANGED, FS_BASE, GS_BASE, SYSENTER, Support, allow_on_this_cpu};
use crate::cpu::{self, MOST_CPUS, fpu, read_register, write_register};
use crate::lock::NoInterrupts;
use crate::memory::frames::Frame;
use crate::memory::{tables, window};
use crate::task::{self, watchpoints};

const PAT: u32 = 0x277;
const EFER: u32 = 0xC000_0080;
const VMXE: u64 = 1 << 13;
const NUMERIC_ERRORS: u64 = 1 << 5;
pub const CR2: usize = 16;
pub const REGISTERS: usize = 17;
const NOTHING_WATCHED: u64 = 0x400;
const NOTHING_HIT: u64 = 0xFFFF_0FF0;
const OWN_VALUES: u64 = 2048;

/// The unit is on only while this lives, with interrupts off, so a task that goes on elsewhere and a kernel that starts
/// the next one never find it on.
pub struct Session {
    form: u64,
    own: Own,
    has_entered: bool,
    is_launched: bool,
    state: Option<u64>,
    _interrupts: NoInterrupts,
}

#[derive(Debug)]
pub struct InstructionError(pub u64);

struct Own {
    data: [u16; 4],
    bases: [u64; 2],
    tables: [TablePointer; 2],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct TablePointer {
    limit: u16,
    base: u64,
}

static REGIONS: [AtomicU64; MOST_CPUS] = [const { AtomicU64::new(0) }; MOST_CPUS];

fn control_registers() -> [u64; 2] {
    let (cr0, cr4): (u64, u64);
    // SAFETY: only reads the registers.
    unsafe { asm!("mov {}, cr0", "mov {}, cr4", out(reg) cr0, out(reg) cr4, options(nomem, nostack)) };
    [cr0, cr4]
}

/// # Safety
/// `value` differs from the register only in `VMXE`.
unsafe fn set_control_4(value: u64) {
    // SAFETY: passed on to the caller.
    unsafe { asm!("mov cr4, {}", in(reg) value, options(nostack)) };
}

fn region_of_this_cpu(support: &Support) -> Option<u64> {
    let region = &REGIONS[cpu::this()];
    if region.load(Relaxed) == 0 {
        let page = Frame::zeroed()?;
        // SAFETY: nobody else knows the page yet.
        unsafe { window::<u32>(page.address()).write(support.revision) };
        region.store(page.into_address(), Relaxed);
    }
    Some(region.load(Relaxed))
}

macro_rules! on_place {
    ($instruction:literal, $address:expr) => {{
        let address: u64 = $address;
        let has_failed: u8;
        // SAFETY: the callers have the unit on or turn it on, and the address is a page of theirs for it.
        unsafe {
            asm!(concat!($instruction, " qword ptr [{}]"), "setbe {}", in(reg) &raw const address,
                out(reg_byte) has_failed, options(nostack))
        };
        has_failed == 0
    }};
}

impl Own {
    fn read() -> Self {
        let [ds, es, fs, gs]: [u16; 4];
        let mut tables = [TablePointer { limit: 0, base: 0 }; 2];
        // SAFETY: only reads the registers.
        let bases = unsafe {
            asm!("mov {:x}, ds", "mov {:x}, es", "mov {:x}, fs", "mov {:x}, gs",
                out(reg) ds, out(reg) es, out(reg) fs, out(reg) gs, options(nomem, nostack));
            asm!("sgdt [{}]", "sidt [{}]", in(reg) &raw mut tables[0], in(reg) &raw mut tables[1], options(nostack));
            [read_register(FS_BASE), read_register(GS_BASE)]
        };
        Self { data: [ds, es, fs, gs], bases, tables }
    }

    /// An exit leaves the tables without their limits, and then a program could load what lies behind them as segments.
    fn restore(&self) {
        let [ds, es, fs, gs] = self.data;
        // SAFETY: these are the values from before the guest ran.
        unsafe {
            asm!("lgdt [{}]", "lidt [{}]", in(reg) &raw const self.tables[0], in(reg) &raw const self.tables[1],
                options(nostack));
            asm!("mov ds, {:x}", "mov es, {:x}", "mov fs, {:x}", "mov gs, {:x}",
                in(reg) ds, in(reg) es, in(reg) fs, in(reg) gs, options(nostack));
            write_register(FS_BASE, self.bases[0]);
            write_register(GS_BASE, self.bases[1]);
        }
    }

    fn task_state(&self) -> (u16, u64) {
        let selector: u16;
        // SAFETY: only reads the register.
        unsafe { asm!("str {:x}", out(reg) selector, options(nomem, nostack)) };
        let descriptor = (self.tables[0].base + u64::from(selector)) as usize;
        let descriptor = core::ptr::with_exposed_provenance::<[u64; 2]>(descriptor);
        // SAFETY: the task register names a descriptor of two words in this table.
        let [low, high] = unsafe { descriptor.read_volatile() };
        (selector, low >> 16 & 0xFF_FFFF | (low >> 56 & 0xFF) << 24 | high << 32)
    }
}

impl Session {
    pub fn begin(support: &Support, form: &Frame) -> Option<Self> {
        Self::open(support, form, false)
    }

    fn open(support: &Support, form: &Frame, is_new: bool) -> Option<Self> {
        let interrupts = NoInterrupts::new();
        let region = region_of_this_cpu(support).filter(|_| allow_on_this_cpu())?;
        let [cr0, cr4] = control_registers();
        // SAFETY: a 64-bit kernel gets floating-point errors as exceptions, which this bit chooses.
        unsafe { asm!("mov cr0, {}", in(reg) cr0 | NUMERIC_ERRORS, options(nostack)) };
        // SAFETY: the CPU has the unit.
        unsafe { set_control_4(cr4 | VMXE) };
        if !on_place!("vmxon", region) {
            // SAFETY: as above.
            unsafe { set_control_4(cr4) };
            return None;
        }
        let form = form.address();
        let own = Own::read();
        let session = Self { form, own, has_entered: false, is_launched: false, state: None, _interrupts: interrupts };
        ((!is_new || on_place!("vmclear", form)) && on_place!("vmptrld", form)).then_some(session)
    }

    pub fn start_form(support: &Support, form: &Frame) -> Option<()> {
        // SAFETY: the form is new, and nobody else knows it yet.
        unsafe { window::<u32>(form.address()).write(support.revision) };
        Self::open(support, form, true).map(drop)
    }

    pub fn get(&self, field: u32) -> u64 {
        let value: u64;
        // SAFETY: a form is loaded, and reading a field changes nothing. One that is not there leaves the zero.
        unsafe { asm!("vmread {}, {}", inout(reg) 0_u64 => value, in(reg) u64::from(field), options(nostack)) };
        value
    }

    pub fn set(&self, field: u32, value: u64) {
        // SAFETY: a form is loaded. The next entry checks everything that is in it.
        unsafe { asm!("vmwrite {}, {}", in(reg) u64::from(field), in(reg) value, options(nostack)) };
    }

    pub fn set_own_state(&self, support: &Support, exchanged: &Frame) {
        let [cr0, cr4] = control_registers();
        let (task_state, base) = self.own.task_state();
        let [descriptors, vectors] = self.own.tables.map(|table| table.base);
        // SAFETY: every 64-bit CPU has these registers.
        let [cs, stack, start] = SYSENTER.map(|number| unsafe { read_register(number) });
        // SAFETY: as above.
        let [types, features] = [PAT, EFER].map(|number| unsafe { read_register(number) });
        for (field, value) in [
            (HOST_CR0, cr0),
            (HOST_CR3, tables::root()),
            (HOST_CR4, cr4),
            (HOST_CS_SELECTOR, cpu::segments::KERNEL_CODE.into()),
            (HOST_SS_SELECTOR, cpu::segments::KERNEL_DATA.into()),
            (HOST_ES_SELECTOR, 0),
            (HOST_DS_SELECTOR, 0),
            (HOST_FS_SELECTOR, 0),
            (HOST_GS_SELECTOR, 0),
            (HOST_TR_SELECTOR, task_state.into()),
            (HOST_TR_BASE, base),
            (HOST_FS_BASE, self.own.bases[0]),
            (HOST_GS_BASE, self.own.bases[1]),
            (HOST_GDTR_BASE, descriptors),
            (HOST_IDTR_BASE, vectors),
            (HOST_SYSENTER_CS, cs),
            (HOST_SYSENTER_ESP, stack),
            (HOST_SYSENTER_EIP, start),
            (HOST_PAT, types),
            (HOST_EFER, features),
        ] {
            self.set(field, value);
        }
        let count = exchanged_count(support);
        for (at, &number) in EXCHANGED[..count].iter().enumerate() {
            // SAFETY: the CPU has the register, and the page has room for this list.
            unsafe {
                let place = window::<[u64; 2]>(exchanged.address() + OWN_VALUES).add(at);
                place.write([number.into(), read_register(number)]);
            }
        }
    }

    pub fn set_lists(&self, support: &Support, exchanged: &Frame) {
        let count = exchanged_count(support) as u64;
        for field in [EXIT_MSR_STORE, ENTRY_MSR_LOAD] {
            self.set(field, exchanged.address());
        }
        self.set(EXIT_MSR_LOAD, exchanged.address() + OWN_VALUES);
        for field in [EXIT_MSR_STORE_COUNT, EXIT_MSR_LOAD_COUNT, ENTRY_MSR_LOAD_COUNT] {
            self.set(field, count);
        }
    }

    pub fn use_state(&mut self, state: u64) {
        let own = fpu::enabled_state();
        if own != state {
            set_enabled_state(state);
            self.state = Some(own);
        }
    }

    pub fn debug_status(&self) -> u64 {
        let status: u64;
        // SAFETY: only reads the register.
        unsafe { asm!("mov {}, dr6", out(reg) status, options(nomem, nostack)) };
        status
    }

    pub fn set_debug_status(&self, status: u64) {
        // SAFETY: the callers set only bits that say what was hit. The kernel clears them when the session ends.
        unsafe { asm!("mov dr6, {}", in(reg) status, options(nomem, nostack)) };
    }

    pub fn watch(&self, [a, b, c, d]: [u64; 4]) {
        // SAFETY: the kernel's own control register has none of them on, and the guest's comes with the entry.
        unsafe {
            asm!("mov dr7, {}", "mov dr0, {}", "mov dr1, {}", "mov dr2, {}", "mov dr3, {}", in(reg) NOTHING_WATCHED,
                in(reg) a, in(reg) b, in(reg) c, in(reg) d, options(nomem, nostack));
        }
    }

    pub fn forget_memory(&self, tables: u64) {
        const ONE: u64 = 1;
        let what = [tables, 0_u64];
        // SAFETY: only drops what this CPU remembers of a guest's memory.
        unsafe { asm!("invept {}, [{}]", in(reg) ONE, in(reg) &raw const what, options(nostack)) };
    }

    pub fn forget_addresses(&self, number: u16) {
        const ONE: u64 = 1;
        let what = [u64::from(number), 0];
        // SAFETY: as above, for the addresses of one virtual CPU.
        unsafe { asm!("invvpid {}, [{}]", in(reg) ONE, in(reg) &raw const what, options(nostack)) };
    }

    pub fn enter(&mut self, registers: &mut [u64; REGISTERS]) -> Result<(), InstructionError> {
        self.has_entered = true;
        // SAFETY: the form names this kernel's own state for the exit, and interrupts are off.
        let has_failed = unsafe { enter_guest(registers.as_mut_ptr(), self.is_launched.into()) };
        self.is_launched = true;
        if has_failed { Err(InstructionError(self.get(INSTRUCTION_ERROR))) } else { Ok(()) }
    }

    /// The exit for a non-maskable interrupt takes it away from the kernel, which has to be told.
    pub fn pass_on_nmi(&self) {
        // SAFETY: the vector has a handler with a stack of its own.
        unsafe { asm!("int 2") };
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = on_place!("vmclear", self.form);
        let [_, cr4] = control_registers();
        // SAFETY: the unit is on, no form is loaded, and nobody needs it until the next session.
        unsafe {
            asm!("vmxoff", options(nostack));
            set_control_4(cr4 & !VMXE);
        }
        if let Some(state) = self.state {
            set_enabled_state(state);
        }
        if self.has_entered {
            self.set_debug_status(NOTHING_HIT);
            self.own.restore();
            // SAFETY: the running task stays while it runs.
            unsafe { task::current().as_ref() }.into_iter().for_each(watchpoints::load_for);
        }
    }
}

fn exchanged_count(support: &Support) -> usize {
    EXCHANGED.len() - usize::from(!support.has_tsc_aux())
}

fn set_enabled_state(state: u64) {
    // SAFETY: the callers pass a combination that this CPU accepts, and the kernel uses none of it.
    unsafe {
        asm!("xsetbv", in("ecx") 0, in("eax") state as u32, in("edx") (state >> 32) as u32, options(nomem, nostack))
    };
}

pub fn exchanged_value(page: &Frame, number: u32) -> Option<*mut u64> {
    let at = EXCHANGED.iter().position(|&known| known == number)?;
    // SAFETY: the list of the guest's values is at the start of the page.
    Some(unsafe { window::<[u64; 2]>(page.address()).add(at) }.cast::<u64>().wrapping_add(1))
}

pub fn fill_exchanged(page: &Frame) {
    for (at, &number) in EXCHANGED.iter().enumerate() {
        // SAFETY: as above.
        unsafe { window::<[u64; 2]>(page.address()).add(at).write([number.into(), 0]) };
    }
}

/// # Safety
/// A form is loaded whose state for the exit is that of this kernel, interrupts are off, and `registers` has room for
/// `REGISTERS` words: the general ones in the order of their numbers, then the address of the last page fault.
#[unsafe(naked)]
unsafe extern "sysv64" fn enter_guest(registers: *mut u64, is_launched: u64) -> bool {
    naked_asm!(
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "push rdi",
        "mov eax, {host_rsp}",
        "vmwrite rax, rsp",
        "lea rdx, [rip + 2f]",
        "mov eax, {host_rip}",
        "vmwrite rax, rdx",
        "mov rax, [rdi + 8 * {cr2}]",
        "mov cr2, rax",
        "test rsi, rsi",
        "mov rax, [rdi]",
        "mov rcx, [rdi + 8]",
        "mov rdx, [rdi + 16]",
        "mov rbx, [rdi + 24]",
        "mov rbp, [rdi + 40]",
        "mov rsi, [rdi + 48]",
        "mov r8, [rdi + 64]",
        "mov r9, [rdi + 72]",
        "mov r10, [rdi + 80]",
        "mov r11, [rdi + 88]",
        "mov r12, [rdi + 96]",
        "mov r13, [rdi + 104]",
        "mov r14, [rdi + 112]",
        "mov r15, [rdi + 120]",
        "mov rdi, [rdi + 56]",
        "jnz 3f",
        "vmlaunch",
        "jmp 4f",
        "3:",
        "vmresume",
        "4:",
        "pop rdi",
        "mov eax, 1",
        "jmp 5f",
        "2:",
        "xchg [rsp], rdi",
        "mov [rdi], rax",
        "mov [rdi + 8], rcx",
        "mov [rdi + 16], rdx",
        "mov [rdi + 24], rbx",
        "mov [rdi + 40], rbp",
        "mov [rdi + 48], rsi",
        "mov [rdi + 64], r8",
        "mov [rdi + 72], r9",
        "mov [rdi + 80], r10",
        "mov [rdi + 88], r11",
        "mov [rdi + 96], r12",
        "mov [rdi + 104], r13",
        "mov [rdi + 112], r14",
        "mov [rdi + 120], r15",
        "pop rax",
        "mov [rdi + 56], rax",
        "mov rax, cr2",
        "mov [rdi + 8 * {cr2}], rax",
        "xor eax, eax",
        "5:",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
        host_rsp = const HOST_RSP,
        host_rip = const HOST_RIP,
        cr2 = const CR2,
    )
}
