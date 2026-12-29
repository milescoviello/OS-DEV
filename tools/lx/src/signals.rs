use std::ffi::{c_int, c_void};
use std::mem::zeroed;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::SeqCst};

use crate::linux::result;
use crate::waits::thread_id;

pub const ILL: i32 = 4;
pub const BUS: i32 = 7;
pub const FPE: i32 = 8;
pub const SEGV: i32 = 11;

pub const INSTRUCTION: usize = 16;

#[repr(C)]
pub struct Context {
    pub flags: u64,
    pub link: *mut Self,
    pub stack: Stack,
    pub registers: [i64; 23],
    pub float_state: *mut c_void,
    pub reserved: [u64; 8],
    pub mask: [u64; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stack {
    pub start: *mut c_void,
    pub flags: c_int,
    pub len: usize,
}

pub type Handler = extern "C" fn(c_int, *mut u8, *mut Context);

pub const WITH_CONTEXT: i32 = 4;
pub const ON_STACK: i32 = 0x0800_0000;
pub const RESTART: i32 = 0x1000_0000;
pub const NOT_BLOCKED: i32 = 0x4000_0000;

#[repr(C)]
struct Action {
    handler: usize,
    mask: [u64; 16],
    flags: c_int,
    restorer: usize,
}

unsafe extern "C" {
    fn sigaction(signal: c_int, new: *const Action, old: *mut Action) -> c_int;
}

pub fn set_action(signal: i32, handler: usize, flags: i32, mask: u64) -> Result<i32, i32> {
    // SAFETY: all zeros is a valid action.
    let mut action: Action = unsafe { zeroed() };
    (action.handler, action.flags, action.mask[0]) = (handler, flags, mask);
    // SAFETY: the handlers of the probes only touch atomics and the context the kernel gives them.
    result(unsafe { sigaction(signal, &action, std::ptr::null_mut()) })
}

pub fn on_signal(signal: i32, handler: Handler) {
    set_action(signal, handler as *const () as usize, WITH_CONTEXT | NOT_BLOCKED, 0).expect("sigaction");
}

pub const KILL: i32 = 9;
pub const USR1: i32 = 10;
pub const USR2: i32 = 12;
pub const PIPE: i32 = 13;
pub const ALARM: i32 = 14;
pub const WINCH: i32 = 28;
pub const IGNORE: usize = 1;

unsafe extern "C" {
    #[link_name = "raise"]
    pub fn send_to_self(signal: c_int) -> c_int;
    fn pthread_sigmask(how: c_int, new: *const [u64; 16], old: *mut [u64; 16]) -> c_int;
    fn sigpending(set: *mut [u64; 16]) -> c_int;
}

pub fn raise(signal: i32) {
    // SAFETY: the probe has a handler for it, or means to end.
    unsafe { send_to_self(signal) };
}

pub const fn bit(signal: i32) -> u64 {
    1 << (signal - 1)
}

pub fn is_in(set: u64, signal: i32) -> bool {
    set & bit(signal) != 0
}

pub fn block(signal: i32, is_blocked: bool) {
    let mut set = [0; 16];
    set[0] = bit(signal);
    // SAFETY: both sets are whole ones.
    unsafe { pthread_sigmask(i32::from(!is_blocked), &set, std::ptr::null_mut()) };
}

pub fn blocked() -> u64 {
    let mut set = [0; 16];
    // SAFETY: as above.
    unsafe { pthread_sigmask(0, std::ptr::null(), &mut set) };
    set[0]
}

pub fn pending() -> u64 {
    let mut set = [0; 16];
    // SAFETY: as above.
    unsafe { sigpending(&mut set) };
    set[0]
}

pub fn handler_of(signal: i32) -> usize {
    // SAFETY: all zeros is a valid action, and the kernel writes a whole one.
    unsafe {
        let mut action: Action = zeroed();
        sigaction(signal, std::ptr::null(), &mut action);
        action.handler
    }
}

static TAKEN: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
static LAST_THREAD: AtomicI32 = AtomicI32::new(0);

pub extern "C" fn count(signal: c_int, _: *mut u8, _: *mut Context) {
    LAST_THREAD.store(thread_id(), SeqCst);
    TAKEN[signal as usize].fetch_add(1, SeqCst);
}

pub fn count_signal(signal: i32) {
    TAKEN[signal as usize].store(0, SeqCst);
    on_signal(signal, count);
}

pub fn taken(signal: i32) -> u32 {
    TAKEN[signal as usize].load(SeqCst)
}

pub fn thread_of_last() -> i32 {
    LAST_THREAD.load(SeqCst)
}
