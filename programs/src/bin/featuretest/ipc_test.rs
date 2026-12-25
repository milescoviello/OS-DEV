use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use alloc::format;
use alloc::vec::Vec;

use ulib::memory::Mapping;
use ulib::process::{Fork, fork, wait_for};
use ulib::system::*;
use ulib::{files, program, sleep_ms, thread, uptime_ms};

use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("message queue: the highest priority first", highest_priority_first),
    ("message queue: settings", queue_has_settings),
    ("message queue: removal and the limit", queues_are_removed),
    ("message queue: removal wakes a reader", removal_wakes_reader),
    ("System V semaphores: all or nothing", semaphores_change_together),
    ("named semaphore: it holds another process", named_semaphore_waits),
    ("System V messages: chosen by type", messages_by_type),
    ("System V memory: two views of a segment", segment_has_two_views),
    ("System V limits: removed ones make room", removed_ones_make_room),
    ("wait channel: /proc/sched names it", wait_channel_has_a_name),
];

const PAGE: usize = 4096;

fn take(queue: i32) -> Option<(Vec<u8>, u32)> {
    let mut room = [0; 63];
    let mut priority = 0;
    let len = receive(queue, &mut room, &mut priority)?;
    Some((room[..len as usize].into(), priority))
}

fn highest_priority_first() -> Outcome {
    const NAME: Name = Name(b"/order");
    let queue = expect(open_queue(NAME, 8, 64), "queue")? as i32;
    let sent: [(&[u8], u32); 5] =
        [(b"low", 1), (b"high", 9), (b"middle", 5), (b"over a byte", 300), (b"below it", 200)];
    for (message, priority) in sent {
        check(send(queue, message, priority).is_some(), "a message was refused")?;
    }
    for priority in [300, 200, 9, 5, 1] {
        let expected = sent.iter().find(|(_, own)| *own == priority).map(|&(message, own)| (message.to_vec(), own));
        check(take(queue) == expected, "another message came first")?;
    }
    check(remove_queue(NAME).is_some(), "it cannot be removed")
}

fn queue_has_settings() -> Outcome {
    const NAME: Name = Name(b"/settings");
    const NEVER_WAIT: i64 = 1;
    let queue = expect(open_queue(NAME, 8, 64), "queue")? as i32;
    let settings = || {
        let mut now = mq_attr::empty();
        queue_settings(queue, &mut now).map(|_| [now.mq_maxmsg, now.mq_msgsize, now.mq_curmsgs, now.mq_flags])
    };
    check(settings() == Some([8, 64, 0, 0]), "it begins with other settings")?;
    let mut before = mq_attr::empty();
    let changed = change_queue(queue, &mq_attr { mq_flags: NEVER_WAIT, ..mq_attr::empty() }, &mut before);
    check(changed.is_some() && before.mq_flags == 0, "they cannot be changed")?;
    check((0..8).all(|_| send(queue, b"x", 0).is_some()), "it is full too early")?;
    check(settings().is_some_and(|now| now[2] == 8), "it does not count its messages")?;
    check(send(queue, b"y", 0).is_none(), "a full queue took a message")?;
    check((0..8).all(|_| take(queue).is_some()) && take(queue).is_none(), "an empty queue gave a message")?;
    check(remove_queue(NAME).is_some(), "it cannot be removed")
}

fn queues_are_removed() -> Outcome {
    const MOST: usize = 16;
    check(remove_queue(Name(b"/nobody made this")).is_none(), "a queue that does not exist was removed")?;
    let names: Vec<_> = (0..MOST).map(|index| format!("/many{index}")).collect();
    let made = names.iter().take_while(|name| open_queue(Name(name.as_bytes()), 4, 16).is_some()).count();
    let is_full = open_queue(Name(b"/one more"), 4, 16).is_none();
    let removed = names.iter().filter(|name| remove_queue(Name(name.as_bytes())).is_some()).count();
    check(made == MOST && is_full, "there is room for another number of queues")?;
    check(removed == made, "some cannot be removed")?;
    let again = open_queue(Name(b"/one more"), 4, 16).is_some() && remove_queue(Name(b"/one more")).is_some();
    check(again, "removed queues make no room")
}

fn removal_wakes_reader() -> Outcome {
    const NAME: Name = Name(b"/wake");
    const RUNNING: i32 = 2;
    static RESULT: AtomicI32 = AtomicI32::new(RUNNING);
    let queue = expect(open_queue(NAME, 4, 16), "queue")? as i32;
    let id = thread::spawn(64 << 10, move || RESULT.store(take(queue).is_some().into(), Relaxed));
    let id = expect(id, "thread")?;
    sleep_ms(100);
    check(RESULT.load(Relaxed) == RUNNING, "the reader did not wait")?;
    check(remove_queue(NAME).is_some(), "it cannot be removed")?;
    check(thread::join(id) && RESULT.load(Relaxed) == 0, "the reader got a message")
}

const fn change(sem_num: i16, sem_op: i16, flags: u32) -> sembuf {
    sembuf { sem_num, sem_op, sem_flg: flags as i16 }
}

fn semaphores_change_together() -> Outcome {
    let set = expect(semaphore_set(IPC_PRIVATE as i32, 2, IPC_CREAT), "semaphores")? as i32;
    let value = || control_semaphore(set, 0, GETVAL, 0);
    control_semaphore(set, 0, SETVAL, 3);
    control_semaphore(set, 1, SETVAL, 0);
    check(change_semaphores(set, &[change(0, -2, 0)], 1).is_some() && value() == Some(1), "it was not lowered")?;
    check(change_semaphores(set, &[change(0, -2, IPC_NOWAIT)], 1).is_none(), "it went below zero")?;
    let both = [change(0, -1, IPC_NOWAIT), change(1, -1, IPC_NOWAIT)];
    check(change_semaphores(set, &both, 2).is_none(), "one of two impossible changes was made")?;
    check(value() == Some(1), "half of the change was made")?;
    check(control_semaphore(set, 0, IPC_RMID, 0).is_some(), "they cannot be removed")
}

fn named_semaphore_waits() -> Outcome {
    const NAME: Name = Name(b"/named");
    let semaphore = expect(open_semaphore(NAME, O_CREAT, 0), "semaphore")? as i32;
    let mut value = -1;
    check(try_semaphore(semaphore).is_none(), "it can be taken at 0")?;
    check(semaphore_value(semaphore, &mut value).is_some() && value == 0, "it has another value")?;
    match expect(fork(), "child")? {
        Fork::Child => {
            let start = uptime_ms();
            let own = open_semaphore(NAME, 0, 0);
            let is_taken = own.is_some_and(|own| wait_for_semaphore(own as i32).is_some());
            program::exit((!is_taken || uptime_ms() - start < 100).into())
        }
        Fork::Parent { child } => {
            sleep_ms(200);
            check(post_semaphore(semaphore).is_some(), "it cannot be raised")?;
            check(wait_for(child) == Some(0), "the child did not wait, or failed")?;
        }
    }
    close_semaphore(semaphore);
    check(remove_semaphore(NAME).is_some(), "it cannot be removed")?;
    check(open_semaphore(NAME, 0, 0).is_none(), "it is still there")
}

fn messages_by_type() -> Outcome {
    const KEY: i32 = 42;
    let queue = expect(message_queue(KEY, IPC_CREAT), "queue")? as i32;
    for kind in [3, 1, 2] {
        check(send_typed(queue, &[kind, kind + 100], 1, 0).is_some(), "a message was refused")?;
    }
    for (wanted, expected) in [(0, 3), (2, 2), (-2, 1)] {
        let mut message = [0; 2];
        let len = receive_typed(queue, &mut message, 8, wanted);
        check(len == Some(1) && message == [expected, expected + 100], "another message came")?;
    }
    check(remove_message_queue(queue, IPC_RMID).is_some(), "it cannot be removed")
}

fn new_segment(size: usize) -> Option<i32> {
    memory_segment(IPC_PRIVATE as i32, size, IPC_CREAT).map(|segment| segment as i32)
}

fn segment_has_two_views() -> Outcome {
    let segment = expect(new_segment(PAGE), "segment")?;
    let mut first = expect(Mapping::segment(segment, PAGE), "first view")?;
    let second = expect(Mapping::segment(segment, PAGE), "second view")?;
    check(first.start() != second.start(), "both are at the same place")?;
    first.bytes_mut()[..6].copy_from_slice(b"shared");
    check(second.bytes().starts_with(b"shared"), "the second shows something else")?;
    check(first.leave_segment() && second.leave_segment(), "a view cannot be left")?;
    check(remove_memory_segment(segment, IPC_RMID).is_some(), "it cannot be removed")
}

fn fills_up(make: impl Fn() -> Option<i32>, remove: impl Fn(i32) -> Option<u64>) -> Outcome {
    const MORE_THAN_FIT: usize = 40;
    let made: Vec<i32> = core::iter::from_fn(&make).take(MORE_THAN_FIT).collect();
    let is_full = !made.is_empty() && made.len() < MORE_THAN_FIT;
    let mut removed = made.iter().filter(|&&id| remove(id).is_some());
    let has_room = removed.next().is_some() && make().is_some_and(|id| remove(id).is_some());
    let others = removed.count();
    check(is_full, "there is no limit")?;
    check(has_room, "a removed one makes no room")?;
    check(others + 1 == made.len(), "some cannot be removed")
}

fn removed_ones_make_room() -> Outcome {
    const TOO_LARGE: usize = 512 << 10;
    let remove_segment = |segment| remove_memory_segment(segment, IPC_RMID);
    fills_up(|| new_segment(PAGE), remove_segment)?;
    let new_queue = || message_queue(IPC_PRIVATE as i32, IPC_CREAT).map(|queue| queue as i32);
    fills_up(new_queue, |queue| remove_message_queue(queue, IPC_RMID))?;
    for _ in 0..20 {
        let segment = expect(new_segment(PAGE), "segment after others were used")?;
        let is_left = Mapping::segment(segment, PAGE).is_some_and(Mapping::leave_segment);
        check(is_left && remove_segment(segment).is_some(), "a used segment cannot be removed")?;
    }
    check(new_segment(TOO_LARGE).is_none(), "a segment can be too large")
}

fn wait_channel_has_a_name() -> Outcome {
    const WANTED: &[u8] = b"system_v::change_set";
    let set = expect(semaphore_set(IPC_PRIVATE as i32, 1, IPC_CREAT), "semaphore")? as i32;
    match expect(fork(), "child")? {
        Fork::Child => program::exit(change_semaphores(set, &[change(0, -1, 0)], 1).is_none().into()),
        Fork::Parent { child } => {
            sleep_ms(200);
            let text = files::read_start("/proc/sched", 64 << 10).unwrap_or_default();
            change_semaphores(set, &[change(0, 1, 0)], 1);
            let code = wait_for(child);
            control_semaphore(set, 0, IPC_RMID, 0);
            check(code == Some(0), "the child was not woken")?;
            check(text.windows(WANTED.len()).any(|part| part == WANTED), "it does not say where the child waits")
        }
    }
}
