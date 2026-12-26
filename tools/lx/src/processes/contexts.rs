use std::arch::{asm, global_asm, is_x86_feature_detected};
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::thread::scope;

use crate::linux::Ending::Exit;
use crate::linux::{ANONYMOUS, EINTR, Map, NOTHING, PRIVATE, READ, in_child, last_error};
use crate::memory::PAGE;
use crate::report::Report;
use crate::signals::*;

global_asm!(
    ".globl lx_load, lx_load_site, lx_load_next, lx_store, lx_store_site, lx_store_next, lx_divide, lx_divide_site",
    ".globl lx_divide_next, lx_undefined, lx_undefined_site, lx_undefined_next, lx_vector, lx_vector_site, lx_vector_next",
    "lx_load: push rbx",
    "push r12",
    "movabs rbx, 0x1111111111111111",
    "movabs r12, 0x2222222222222222",
    "lx_load_site: mov rax, [rdi]",
    "lx_load_next: mov [rsi], r12",
    "pop r12",
    "pop rbx",
    "ret",
    "lx_store_site: lx_store: mov qword ptr [rdi], 0x5a",
    "lx_store_next: ret",
    "lx_divide: mov eax, 100",
    "cdq",
    "lx_divide_site: idiv edi",
    "lx_divide_next: ret",
    "lx_undefined_site: lx_undefined: ud2",
    "lx_undefined_next: ret",
    "lx_vector: vmovdqu ymm0, [rsi]",
    "lx_vector_site: mov rax, [rdi]",
    "lx_vector_next: vmovdqu [rdx], ymm0",
    "vzeroupper",
    "ret",
);

unsafe extern "C" {
    fn lx_load(from: *const u8, r12: *mut u64) -> u64;
    fn lx_store(to: *mut u8);
    fn lx_divide(by: c_int) -> c_int;
    fn lx_undefined() -> c_int;
    fn lx_vector(from: *const u8, value: &[u8; 32], out: &mut [u8; 32]);
    fn lx_load_site();
    fn lx_load_next();
    fn lx_store_site();
    fn lx_store_next();
    fn lx_divide_site();
    fn lx_divide_next();
    fn lx_undefined_site();
    fn lx_undefined_next();
    fn lx_vector_site();
    fn lx_vector_next();
    fn sigaltstack(new: *const Stack, old: *mut Stack) -> c_int;
    fn sigsuspend(mask: *const [u64; 16]) -> c_int;
}

const ACCESS_ERROR: i32 = 2;
const NOT_MAPPED: i32 = 1;
const DIVISION: i32 = 1;
const BAD_OPERAND: i32 = 2;
const PAGE_FAULT: i64 = 14;

const RBX: usize = 11;
const RAX: usize = 13;
const R12: usize = 4;
const ERROR_CODE: usize = 19;
const TRAP: usize = 20;
const FAULT_ADDRESS: usize = 22;

#[derive(Clone, Copy, Default)]
struct Seen {
    signal: i32,
    code: i32,
    address: u64,
    at: u64,
    trap: i64,
    error: i64,
    fault_address: u64,
    rbx: i64,
    r12: i64,
    mask: u64,
    mask_inside: u64,
    xmm0: [u8; 16],
    ymm0: [u8; 16],
}

thread_local! {
    static SEEN: Cell<Seen> = const { Cell::new(Seen {
        signal: 0, code: 0, address: 0, at: 0, trap: 0, error: 0, fault_address: 0, rbx: 0, r12: 0, mask: 0, mask_inside: 0,
        xmm0: [0; 16], ymm0: [0; 16],
    }) };
    static CLEARS_VECTORS: Cell<bool> = const { Cell::new(false) };
    static ADDS_TO_MASK: Cell<u64> = const { Cell::new(0) };
}

const ANSWER: u64 = 0xC0_FFEE;
const NEW_R12: u64 = 0xBEEF;

type Place = unsafe extern "C" fn();

/// Goes on behind the instruction that failed, with another result, as a program with its own exceptions does.
extern "C" fn resume(_: c_int, information: *mut u8, context: *mut Context) {
    const PLACES: [(Place, Place, u64); 5] = [
        (lx_load_site, lx_load_next, ANSWER),
        (lx_store_site, lx_store_next, 0),
        (lx_divide_site, lx_divide_next, 42),
        (lx_undefined_site, lx_undefined_next, 7),
        (lx_vector_site, lx_vector_next, 0),
    ];
    const XMM0: usize = 160;
    const YMM0: usize = 576;
    // SAFETY: the kernel gives both structures, and the state of the vector registers behind a pointer in the context.
    let (context, words, vectors) = unsafe {
        let context = &mut *context;
        let vectors = context.float_state.cast::<u8>();
        let part = |at: usize| vectors.add(at).cast::<[u8; 16]>().read_unaligned();
        (context, information.cast::<[i32; 6]>().read(), [part(XMM0), part(YMM0)])
    };
    let registers = &mut context.registers;
    SEEN.set(Seen {
        signal: words[0],
        code: words[2],
        address: u64::from(words[4] as u32) | u64::from(words[5] as u32) << 32,
        at: registers[INSTRUCTION] as u64,
        trap: registers[TRAP],
        error: registers[ERROR_CODE],
        fault_address: registers[FAULT_ADDRESS] as u64,
        rbx: registers[RBX],
        r12: registers[R12],
        mask: context.mask[0],
        mask_inside: blocked(),
        xmm0: vectors[0],
        ymm0: vectors[1],
    });
    let place = PLACES.iter().find(|(site, _, _)| *site as usize as i64 == registers[INSTRUCTION]);
    let Some((_, next, answer)) = place else { std::process::abort() };
    registers[INSTRUCTION] = *next as usize as i64;
    registers[RAX] = *answer as i64;
    registers[R12] = NEW_R12 as i64;
    context.mask[0] |= ADDS_TO_MASK.get();
    if CLEARS_VECTORS.get() {
        // SAFETY: the compiler knows that these registers change.
        unsafe {
            asm!("vzeroall", out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _, out("xmm5") _,
            out("xmm6") _, out("xmm7") _, out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _, out("xmm12") _,
            out("xmm13") _, out("xmm14") _, out("xmm15") _)
        };
    }
}

/// Answers with RAX and R12 as the handler left them.
fn load(from: *const u8) -> (u64, u64) {
    let mut r12 = 0;
    // SAFETY: a fault ends in `resume`.
    let rax = unsafe { lx_load(from, &mut r12) };
    (rax, r12)
}

fn check_faults(report: &mut Report) {
    let hidden = Map::new(PAGE, NOTHING, PRIVATE | ANONYMOUS, None).expect("a page without access");
    let target = hidden.place::<u8>(0x123);
    block(USR2, true);
    report.check_eq(load(target), (ANSWER, NEW_R12), "a handler moves the thread on and changes RAX and R12");
    let seen = SEEN.get();
    let address = target.addr() as u64;
    report.check_eq((seen.signal, seen.code), (SEGV, ACCESS_ERROR), "si_signo and si_code of a page without access");
    report.check_eq([seen.address, seen.fault_address], [address; 2], "si_addr and CR2 are the exact address");
    report.check_eq(seen.at, lx_load_site as *const () as u64, "RIP is the instruction");
    report.check_eq((seen.trap, seen.error & 4), (PAGE_FAULT, 4), "the trap number and the bit for user mode");
    report.check_eq(
        (seen.rbx, seen.r12),
        (0x1111_1111_1111_1111, 0x2222_2222_2222_2222),
        "RBX and R12 are the interrupted ones",
    );
    report.check(
        is_in(seen.mask_inside, SEGV) && is_in(seen.mask, USR2),
        "SIGSEGV is blocked inside, uc_sigmask is from outside",
    );
    block(USR2, false);
    let fixed = Map::new(PAGE, READ, PRIVATE | ANONYMOUS, None).expect("a page for reading");
    // SAFETY: a fault ends in `resume`.
    unsafe { lx_store(fixed.place(8)) };
    let seen = SEEN.get();
    let found = (seen.code, seen.address, seen.error & 2);
    report.check_eq(found, (ACCESS_ERROR, fixed.address() as u64 + 8, 2), "a write to a page for reading");
    load(0x10 as *const u8);
    report.check_eq((SEEN.get().code, SEEN.get().address), (NOT_MAPPED, 0x10), "a read where nothing is mapped");
    // SAFETY: as above.
    let result = unsafe { lx_divide(0) };
    let seen = SEEN.get();
    let site = lx_divide_site as *const () as u64;
    report.check_eq((result, seen.signal, seen.code, seen.address), (42, FPE, DIVISION, site), "a division by zero");
    // SAFETY: as above.
    let result = unsafe { lx_undefined() };
    report.check_eq((result, SEEN.get().signal, SEEN.get().code), (7, ILL, BAD_OPERAND), "an undefined instruction");
    ADDS_TO_MASK.set(bit(USR1));
    load(target);
    ADDS_TO_MASK.set(0);
    report.check(
        is_in(blocked(), USR1) && !is_in(blocked(), SEGV),
        "the mask in the context becomes the mask of the thread",
    );
    block(USR1, false);
    check_vectors(report, target);
    let faults = (0..100_000).filter(|at| load(hidden.place(at % 512 * 8)).0 == ANSWER).count();
    report.check_eq(faults, 100_000, "faults one after another all come back");
}

fn check_vectors(report: &mut Report, target: *const u8) {
    if !is_x86_feature_detected!("avx") {
        return report.say("this processor has no AVX, so nothing is known about its registers");
    }
    let value: [u8; 32] = std::array::from_fn(|at| 0xA0 + at as u8);
    let mut out = [0; 32];
    CLEARS_VECTORS.set(true);
    // SAFETY: a fault ends in `resume`, and the processor has AVX.
    unsafe { lx_vector(target, &value, &mut out) };
    CLEARS_VECTORS.set(false);
    let seen = SEEN.get();
    report.check([seen.xmm0, seen.ymm0].concat() == value, "the context holds both halves of YMM0");
    report.check(out == value, "YMM0 outlives a handler that clears it");
}

fn check_threads(report: &mut Report) {
    const THREADS: usize = 4;
    const FAULTS: usize = 20_000;
    let hidden = Map::new(THREADS * PAGE, NOTHING, PRIVATE | ANONYMOUS, None).expect("pages without access");
    let right = AtomicUsize::new(0);
    scope(|scope| {
        for thread in 0..THREADS {
            let (hidden, right) = (&hidden, &right);
            scope.spawn(move || {
                for at in 0..FAULTS {
                    let from = hidden.place::<u8>(thread * PAGE + at % 512 * 8);
                    let is_right = load(from).0 == ANSWER && SEEN.get().address == from.addr() as u64;
                    right.fetch_add(is_right.into(), Relaxed);
                }
            });
        }
    });
    report.check_eq(right.into_inner(), THREADS * FAULTS, "threads that fault at once get their own si_addr");
}

static STACK_START: AtomicUsize = AtomicUsize::new(0);
static RUNS: AtomicU64 = AtomicU64::new(0);
const ALTERNATE: usize = 64 << 10;

extern "C" fn runs_on_other_stack(signal: c_int, information: *mut u8, context: *mut Context) {
    let here = (&raw const signal).addr();
    let is_there = (STACK_START.load(Relaxed)..STACK_START.load(Relaxed) + ALTERNATE).contains(&here);
    let has_context = !information.is_null() && !context.is_null();
    RUNS.fetch_add(u64::from(is_there) << 8 | u64::from(has_context), Relaxed);
}

extern "C" fn faults_inside(_: c_int, _: *mut u8, _: *mut Context) {
    RUNS.store(load(0x10 as *const u8).0, Relaxed);
}

fn check_stacks(report: &mut Report) {
    let stack = Map::anonymous(ALTERNATE);
    STACK_START.store(stack.address(), Relaxed);
    let new = Stack { start: stack.place::<c_void>(0), flags: 0, len: ALTERNATE };
    // SAFETY: the stack stays mapped until it is switched off below.
    let is_set = unsafe { sigaltstack(&new, std::ptr::null_mut()) } == 0;
    set_action(USR2, runs_on_other_stack as *const () as usize, WITH_CONTEXT | ON_STACK, 0).expect("sigaction");
    raise(USR2);
    report.check(is_set && RUNS.swap(0, Relaxed) == 0x101, "a handler with SA_ONSTACK runs on the other stack");
    let child = in_child(|| {
        raise(USR2);
        i32::from(RUNS.load(Relaxed) != 0x101)
    });
    report.check_eq(child.wait(), Exit(0), "...also in a child");
    const OFF: c_int = 2;
    // SAFETY: no handler runs on it now.
    unsafe { sigaltstack(&Stack { flags: OFF, ..new }, std::ptr::null_mut()) };
    set_action(USR2, 0, 0, 0).expect("sigaction");
}

fn check_suspend(report: &mut Report) {
    count_signal(USR1);
    block(USR1, true);
    raise(USR1);
    // SAFETY: the mask is a whole one.
    let answer = unsafe { sigsuspend(&[0; 16]) };
    report.check_eq(
        (answer, last_error(), taken(USR1)),
        (-1, EINTR, 1),
        "sigsuspend lets a waiting signal in and returns EINTR",
    );
    report.check(is_in(blocked(), USR1), "...and the old mask is back");
    block(USR1, false);
    on_signal(USR1, faults_inside);
    raise(USR1);
    report.check_eq(RUNS.load(Relaxed), ANSWER, "a fault inside the handler of another signal comes back");
}

pub fn lxsigctx(_: &[String]) -> i32 {
    let mut report = Report::new("LXSIGCTX");
    for signal in [SEGV, BUS, FPE, ILL] {
        set_action(signal, resume as *const () as usize, WITH_CONTEXT | RESTART, 0).expect("sigaction");
    }
    check_faults(&mut report);
    check_threads(&mut report);
    check_stacks(&mut report);
    check_suspend(&mut report);
    report.finish()
}
