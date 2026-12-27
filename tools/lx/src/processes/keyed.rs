use std::ffi::{c_int, c_long};
use std::thread::sleep;
use std::time::Duration;

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;
use crate::waits::syscall;

const PRIVATE: c_int = 0;
const CREATES: c_int = 0o1000;
const ONLY_NEW: c_int = 0o2000;
const DOES_NOT_WAIT: c_int = 0o4000;

const REMOVE: c_int = 0;
const LOOK: c_int = 2;
const ENOMSG: i32 = 42;

fn call(number: c_long, a: [usize; 5]) -> Result<i64, i32> {
    // SAFETY: the callers pass numbers, or memory of their own that is large enough.
    let answer = unsafe { syscall(number, a[0], a[1], a[2], a[3], a[4]) };
    if answer < 0 { Err(last_error()) } else { Ok(answer) }
}

const fn word(number: c_int) -> usize {
    number as usize
}

fn check_segments(report: &mut Report) {
    const GET: c_long = 29;
    const ATTACH: c_long = 30;
    const CONTROL: c_long = 31;
    const DETACH: c_long = 67;
    let key = 0x4C58_0000 | std::process::id() as c_int & 0xFFFF;
    let get = |flags| call(GET, [word(key), 10_000, word(flags | 0o600), 0, 0]);
    report.check_eq(get(0), Err(ENOENT), "a segment that nobody made is not there");
    let id = get(CREATES | ONLY_NEW).expect("shmget") as usize;
    report.check_eq((get(0), get(CREATES | ONLY_NEW)), (Ok(id as i64), Err(EEXIST)), "its key leads to it");
    let start = call(ATTACH, [id, 0, 0, 0, 0]).expect("shmat") as usize as *mut u32;
    let attached = || {
        let mut words = [0_u64; 14];
        call(CONTROL, [id, word(LOOK), (&raw mut words).addr(), 0, 0]).expect("shmctl");
        // SAFETY: the kernel has written them.
        let words = unsafe { (&raw const words).read_volatile() };
        (words[6], words[11])
    };
    report.check_eq(attached(), (10_000, 1), "shmctl tells its size and who has it");
    let child = in_child(|| {
        let own = call(ATTACH, [id, 0, 0, 0, 0]).expect("shmat") as usize as *mut u32;
        // SAFETY: both places lead to the segment, which has room for them.
        unsafe {
            start.write_volatile(7);
            own.add(1).write_volatile(own.read_volatile() + 1);
        }
        0
    });
    report.check_eq(child.wait(), Exit(0), "a child has it too");
    // SAFETY: as above.
    let found = unsafe { [start.read_volatile(), start.add(1).read_volatile()] };
    report.check_eq((found, attached().1), ([7, 8], 1), "...and shares it, until it ends");
    report.check_eq(call(CONTROL, [id, word(REMOVE), 0, 0, 0]), Ok(0), "it can be removed while it is used");
    report.check_eq((get(0), attached().1), (Err(ENOENT), 1), "...which hides it");
    report.check_eq(call(DETACH, [start.addr(), 0, 0, 0, 0]), Ok(0), "...until everybody has let it go");
    report.check_eq(call(ATTACH, [id, 0, 0, 0, 0]), Err(EINVAL), "...and then it is gone");
}

fn check_queues(report: &mut Report) {
    const GET: c_long = 68;
    const SEND: c_long = 69;
    const RECEIVE: c_long = 70;
    const CONTROL: c_long = 71;
    #[repr(C)]
    struct Message(c_long, [u8; 16]);
    let id = call(GET, [word(PRIVATE), word(0o600), 0, 0, 0]).expect("msgget") as usize;
    let send = |kind: c_long, text: &[u8; 4]| {
        let mut message = Message(kind, [0; 16]);
        message.1[..4].copy_from_slice(text);
        call(SEND, [id, (&raw const message).addr(), 4, 0, 0])
    };
    let receive = |room: usize, wanted: c_long, flags: c_int| {
        let mut message = Message(0, [0; 16]);
        let len = call(RECEIVE, [id, (&raw mut message).addr(), room, wanted as usize, word(flags)])?;
        // SAFETY: the kernel has written it.
        let message = unsafe { (&raw const message).read_volatile() };
        Ok((message.0, message.1[..len as usize].to_vec()))
    };
    let sent = [send(3, b"abcd"), send(1, b"efgh"), send(2, b"ijkl"), send(0, b"none")];
    report.check_eq(sent, [Ok(0), Ok(0), Ok(0), Err(EINVAL)], "messages with a kind above 0 go into a queue");
    report.check_eq(receive(16, 2, 0), Ok((2, b"ijkl".to_vec())), "one kind can be asked for");
    report.check_eq(receive(16, -3, 0), Ok((1, b"efgh".to_vec())), "...or the lowest up to one");
    report.check_eq(receive(2, 0, 0), Err(E2BIG), "a message that does not fit stays");
    report.check_eq(receive(2, 0, 0o10000), Ok((3, b"ab".to_vec())), "...unless it may be cut");
    report.check_eq(receive(16, 0, DOES_NOT_WAIT), Err(ENOMSG), "an empty queue says so");
    let child = in_child(|| {
        sleep(Duration::from_millis(30));
        i32::from(send(5, b"late").is_err())
    });
    report.check_eq(receive(16, 0, 0), Ok((5, b"late".to_vec())), "...or its reader waits");
    report.check_eq(child.wait(), Exit(0), "...for another program");
    report.check_eq(call(CONTROL, [id, word(REMOVE), 0, 0, 0]), Ok(0), "a queue can be removed");
}

fn check_semaphores(report: &mut Report) {
    const GET: c_long = 64;
    const CHANGE: c_long = 65;
    const CONTROL: c_long = 66;
    const CHANGE_WITHIN: c_long = 220;
    const UNDO: i16 = 0x1000;
    const VALUE: c_int = 12;
    const SET: c_int = 16;
    const SET_ALL: c_int = 17;
    let id = call(GET, [word(PRIVATE), 2, word(0o600), 0, 0]).expect("semget") as usize;
    let change = |changes: &[[i16; 3]]| call(CHANGE, [id, changes.as_ptr().addr(), changes.len(), 0, 0]);
    let value = |place: usize| call(CONTROL, [id, place, word(VALUE), 0, 0]);
    let values = [2_u16, 0];
    call(CONTROL, [id, 0, word(SET_ALL), values.as_ptr().addr(), 0]).expect("semctl");
    let quick = DOES_NOT_WAIT as i16;
    report.check_eq(change(&[[0, -1, quick], [1, -1, quick]]), Err(EAGAIN), "changes that cannot all be made");
    report.check_eq([value(0), value(1)], [Ok(2), Ok(0)], "...are not made at all");
    let child = in_child(|| {
        change(&[[0, -2, UNDO]]).expect("semop");
        change(&[[1, 1, 0]]).expect("semop");
        0
    });
    report.check_eq(change(&[[1, -1, 0]]), Ok(0), "a semaphore wakes the one that waits for it");
    report.check_eq(child.wait(), Exit(0), "...from another program");
    report.check_eq(value(0), Ok(2), "...whose change is undone when it ends");
    let (time, one) = ([0_u64, 20_000_000], [[1_i16, -1, 0]]);
    let late = call(CHANGE_WITHIN, [id, one.as_ptr().addr(), 1, time.as_ptr().addr(), 0]);
    report.check_eq(late, Err(EAGAIN), "a wait can have an end");
    report.check_eq(call(CONTROL, [id, 1, word(SET), 5, 0]).and_then(|_| value(1)), Ok(5), "a value can be set");
    report.check_eq(call(CONTROL, [id, 0, word(REMOVE), 0, 0]), Ok(0), "a set can be removed");
    report.check_eq(value(0), Err(EINVAL), "...and is gone");
}

pub fn lxkeyed(_: &[String]) -> i32 {
    let mut report = Report::new("LXKEYED");
    check_segments(&mut report);
    check_queues(&mut report);
    check_semaphores(&mut report);
    report.finish()
}
