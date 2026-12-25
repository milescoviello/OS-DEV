use core::arch::asm;
use core::ffi::{c_int, c_long, c_void};
use core::ptr::{null_mut, with_exposed_provenance_mut};
use std::sync::Mutex;

use crate::memory::{HEAP, HEAP_BYTES, MAPPED, MAPPED_BYTES};
use crate::world::World;

const READ: c_int = 1;
const WRITE: c_int = 2;
const EXECUTE: c_int = 4;
const PRIVATE_FIXED_EMPTY: c_int = 0x02 | 0x10 | 0x20 | 0x4000;
const PAGE: u64 = 4096;

const BAD_INSTRUCTION: c_int = 4;
const BUS: c_int = 7;
const ARITHMETIC: c_int = 8;
const FAULT: c_int = 11;
const CALL: c_int = 31;
const ON_OWN_STACK_WITH_CONTEXT: c_int = 0x0800_0000 | 4;

const INT_0X80: [u8; 2] = [0xCD, 0x80];
const SET_CALL_DISPATCH: c_int = 59;
const ABOVE_THE_PROGRAM: u64 = 1 << 32;
const USER_SPACE: u64 = 1 << 47;

const STACK: u64 = 0x7000_0000;
const STACK_BYTES: u64 = 1 << 20;
const SIGNAL_STACK_BYTES: usize = 1 << 20;

#[repr(C)]
struct Action {
    handler: extern "C" fn(c_int, *mut c_void, *mut Context),
    mask: [u64; 16],
    flags: c_int,
    restorer: usize,
}

#[repr(C)]
struct SignalStack {
    start: *mut c_void,
    flags: c_int,
    size: usize,
}

#[repr(C)]
struct Context {
    flags: u64,
    link: usize,
    stack: SignalStack,
    registers: [u64; 23],
}

const R8: usize = 0;
const R9: usize = 1;
const R10: usize = 2;
const RDI: usize = 8;
const RSI: usize = 9;
const RDX: usize = 12;
const RAX: usize = 13;
const RIP: usize = 16;

unsafe extern "C" {
    fn mmap(at: *mut c_void, len: usize, rights: c_int, flags: c_int, file: c_int, offset: c_long) -> *mut c_void;
    fn mprotect(at: *mut c_void, len: usize, rights: c_int) -> c_int;
    fn sigaction(signal: c_int, new: *const Action, old: *mut Action) -> c_int;
    fn sigaltstack(new: *const SignalStack, old: *mut SignalStack) -> c_int;
    fn prctl(option: c_int, mode: u64, start: u64, len: u64, selector: u64) -> c_int;
}

static WORLD: Mutex<Option<World>> = Mutex::new(None);

fn map(start: u64, len: u64) {
    let at = with_exposed_provenance_mut(start as usize);
    // SAFETY: this process has nothing below 4 GiB but the program.
    let got = unsafe { mmap(at, len as usize, READ | WRITE, PRIVATE_FIXED_EMPTY, -1, 0) };
    assert_eq!(got, at, "no memory at {start:#x}");
}

fn number<const LEN: usize>(bytes: &[u8], at: usize) -> u64 {
    let mut number = [0; 8];
    number[..LEN].copy_from_slice(&bytes[at..at + LEN]);
    u64::from_le_bytes(number)
}

fn load(file: &[u8]) -> u64 {
    assert!(file.starts_with(b"\x7FELF\x02"), "not a 64-bit ELF file");
    let (first, count) = (number::<8>(file, 0x20) as usize, number::<2>(file, 0x38) as usize);
    for header in (0..count).map(|index| &file[first + index * 56..][..56]).filter(|header| number::<4>(header, 0) == 1)
    {
        let [offset, address, _, stored, bytes] = [8, 16, 24, 32, 40].map(|at| number::<8>(header, at));
        if bytes == 0 {
            continue;
        }
        let start = address / PAGE * PAGE;
        let len = (address + bytes).next_multiple_of(PAGE) - start;
        map(start, len);
        crate::memory::write(address, &file[offset as usize..][..stored as usize]);
        let flags = number::<4>(header, 4) as c_int;
        let rights =
            [(4, READ), (2, WRITE), (1, EXECUTE)].map(|(flag, right)| if flags & flag != 0 { right } else { 0 });
        // SAFETY: changes only the pages that were mapped above.
        unsafe { mprotect(with_exposed_provenance_mut(start as usize), len as usize, rights.iter().sum()) };
    }
    number::<8>(file, 0x18)
}

extern "C" fn answer(signal: c_int, _: *mut c_void, context: *mut Context) {
    // SAFETY: the kernel passes a valid context, and the program waits until this returns.
    let registers = unsafe { &mut (*context).registers };
    let mut world = WORLD.try_lock().expect("the runner itself crashed");
    let world = world.as_mut().expect("a world");
    let is_refused_call = signal == FAULT && crate::memory::holds(registers[RIP], &INT_0X80);
    if is_refused_call {
        registers[RIP] += INT_0X80.len() as u64;
    } else if signal != CALL {
        world.end(&format!("crashes with signal {signal} at {:#x}", registers[RIP]));
    }
    let arguments = [RDI, RSI, RDX, R10, R8, R9].map(|register| registers[register]);
    registers[RAX] = world.answer(registers[RAX] as u32, arguments).cast_unsigned();
}

fn catch_signals() {
    let stack = Box::leak(vec![0u8; SIGNAL_STACK_BYTES].into_boxed_slice());
    let stack = SignalStack { start: stack.as_mut_ptr().cast(), flags: 0, size: stack.len() };
    // SAFETY: the stack stays for as long as the process runs.
    assert_eq!(unsafe { sigaltstack(&raw const stack, null_mut()) }, 0);
    for signal in [CALL, FAULT, BUS, ARITHMETIC, BAD_INSTRUCTION] {
        let action = Action { handler: answer, mask: [0; 16], flags: ON_OWN_STACK_WITH_CONTEXT, restorer: 0 };
        // SAFETY: the handler has the type that the flags ask for.
        assert_eq!(unsafe { sigaction(signal, &raw const action, null_mut()) }, 0);
    }
}

/// The programs' `int 0x80` is a system call of Linux too. The kernel sends a signal for every call that comes from below
/// 4 GiB instead of answering it. A Linux without 32-bit programs refuses the instruction, which is a signal as well.
pub fn run(file: &[u8], world: World) -> ! {
    let entry = load(file);
    for (start, len) in [(HEAP, HEAP_BYTES), (MAPPED, MAPPED_BYTES), (STACK, STACK_BYTES)] {
        map(start, len);
    }
    *WORLD.lock().unwrap() = Some(world);
    catch_signals();
    // SAFETY: this only decides who answers calls from the program.
    let status = unsafe { prctl(SET_CALL_DISPATCH, 1, ABOVE_THE_PROGRAM, USER_SPACE - ABOVE_THE_PROGRAM, 0) };
    assert_eq!(status, 0, "this kernel cannot pass a program's calls on");
    // SAFETY: the program never returns, and it has a stack of its own.
    unsafe {
        asm!("mov rsp, {stack}", "xor ebp, ebp", "jmp {entry}", stack = in(reg) STACK + STACK_BYTES - 64, entry = in(reg) entry, options(noreturn));
    }
}
