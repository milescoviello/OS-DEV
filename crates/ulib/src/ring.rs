use alloc::boxed::Box;
use core::ffi::CStr;

use crate::bindings::*;
use crate::calls::call;

pub enum Step<'a> {
    Nothing,
    WriteFile(&'a CStr, &'a [u8]),
    ReadFile(&'a CStr, &'a mut [u8]),
    FillWithRandom(&'a mut [u8]),
    Write(i32, &'a [u8]),
    Read(i32, &'a mut [u8]),
}

fn input(bytes: &[u8]) -> [u64; 2] {
    [bytes.as_ptr().addr() as u64, bytes.len() as u64]
}

fn output(bytes: &mut [u8]) -> [u64; 2] {
    [bytes.as_mut_ptr().expose_provenance() as u64, bytes.len() as u64]
}

fn entry(step: Step, ends_batch_on_failure: bool) -> io_sqe {
    let name = |name: &CStr| name.as_ptr().addr() as u64;
    let number = |descriptor: i32| i64::from(descriptor).cast_unsigned();
    let (op, a, [b, c]) = match step {
        Step::Nothing => (IO_NOP, 0, [0; 2]),
        Step::WriteFile(file, bytes) => (IO_WRITEFILE, name(file), input(bytes)),
        Step::ReadFile(file, room) => (IO_READFILE, name(file), output(room)),
        Step::FillWithRandom(room) => (IO_GETRANDOM, 0, output(room)),
        Step::Write(descriptor, bytes) => (IO_WRITE, number(descriptor), input(bytes)),
        Step::Read(descriptor, room) => (IO_READ, number(descriptor), output(room)),
    };
    io_sqe { op, flags: if ends_batch_on_failure { IOSQE_IO_LINK } else { 0 }, a, b, c, user_data: 0 }
}

pub fn run<const LEN: usize>(steps: [(Step, bool); LEN]) -> Option<[i64; LEN]> {
    const { assert!(LEN <= IO_RING_N as usize) };
    // SAFETY: the ring consists of numbers.
    let mut ring: Box<io_ring> = Box::new(unsafe { core::mem::zeroed() });
    for (index, (place, (step, is_linked))) in ring.sqe.iter_mut().zip(steps).enumerate() {
        *place = io_sqe { user_data: index as u64, ..entry(step, is_linked) };
    }
    ring.sq_tail = LEN as u32;
    let start = (&raw mut *ring).expose_provenance() as u64;
    // SAFETY: each entry has the address and length of a slice that is borrowed until this returns.
    let count = unsafe { call(SYS_io_uring_enter, [start, 0, 0, 0, 0, 0]) };
    let mut results = [i64::MIN; LEN];
    for done in ring.cqe.iter().take(LEN) {
        *results.get_mut(done.user_data as usize)? = done.res;
    }
    (count == LEN as i64 && ring.cq_tail == LEN as u32).then_some(results)
}
