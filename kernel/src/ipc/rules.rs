use core::ffi::c_int;
use std::sync::{MutexGuard, PoisonError};

use super::board::{self, Board, Counter};
use super::file_lock::*;
use super::semaphore::*;
use super::socket::unix_shutdown;
use super::system_v::*;
use super::tests::{read_from_socket, send_to_socket};
use super::{queue, semaphore, socket, system_v, terminal, watch};
use crate::descriptors::programs::read_terminal;
use crate::lock::Lock;
use abi::sembuf;

fn turn() -> MutexGuard<'static, ()> {
    crate::cpu::TEST_TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn received(read: impl FnOnce(*mut u8, u64) -> i64) -> Vec<u8> {
    let mut out = [0; 64];
    let len = read(out.as_mut_ptr(), out.len() as u64);
    out[..usize::try_from(len).unwrap()].to_vec()
}

#[test]
fn the_most_important_message_comes_first() {
    let _turn = turn();
    let number = queue::open(b"/rules", 4, 64).unwrap() as c_int;
    assert_eq!([queue::send(number, b"lo", 1), queue::send(number, b"hi", 9)], [2, 2]);
    let mut out = [0; 8];
    for (text, priority) in [(b"hi", 9), (b"lo", 1)] {
        assert_eq!(queue::receive(number, &mut out), Some((2, priority)));
        assert_eq!(&out[..2], text);
    }
    assert_eq!(queue::unlink(b"/rules"), Some(()));
}

#[test]
fn a_semaphore_is_made_only_when_asked() {
    let _turn = turn();
    assert_eq!(semaphore::open(b"/missing", 0, 1), None);
    let number = semaphore::open(b"/rules", CREATE, 1).unwrap() as c_int;
    assert_eq!(semaphore::open(b"/rules", CREATE | ONLY_NEW, 1), None);
    assert_eq!([try_wait(number), try_wait(number)], [0, -1]);
    assert_eq!([post(number), try_wait(number)], [0, 0]);
    assert_eq!((close(number), semaphore::unlink(b"/rules")), (0, Some(())));
}

#[test]
fn locks_exclude_and_end_with_their_owner() {
    const SHARED: c_int = 1 | 4;
    const ALONE: c_int = 2 | 4;
    let _turn = turn();
    let lock = |id, operation| lock_file(Place::File(b"/rules.lock"), Owner::Process(id), operation).is_ok();
    assert_eq!([lock(101, ALONE), lock(102, ALONE), lock(101, 8)], [true, false, true]);
    assert_eq!([lock(101, SHARED), lock(102, SHARED), lock(103, ALONE)], [true, true, false]);
    flock_release_pid(101);
    flock_release_pid(102);
    assert_eq!([lock(103, ALONE), lock(103, 8)], [true; 2]);
}

#[test]
fn a_part_of_a_range_can_be_given_up() {
    const FILE: Place = Place::File(b"/rules.range");
    let _turn = turn();
    let set = |id, kind, start, len| lock_range(FILE, Owner::Process(id), kind, Range { start, len }, false);
    let free = |start| find_conflict(FILE, Owner::Process(102), READ_RANGE, Range { start, len: 1 }).is_none();
    let all_free = || (0..8).map(free).collect::<Vec<_>>();
    assert_eq!([set(101, WRITE_RANGE, 0, 8), set(101, UNLOCK_RANGE, 2, 2), set(101, READ_RANGE, 5, 1)], [Ok(()); 3]);
    assert_eq!(all_free(), [false, false, true, true, false, true, false, false]);
    assert_eq!(set(102, WRITE_RANGE, 5, 1), Err(Refusal::Taken));
    assert_eq!([set(101, WRITE_RANGE, 2, 4), set(101, UNLOCK_RANGE, 8, -1)], [Ok(()); 2]);
    let found = find_conflict(FILE, Owner::Process(102), READ_RANGE, Range { start: 3, len: 1 });
    assert_eq!(found, Some((Owner::Process(101), WRITE_RANGE, Range { start: 0, len: 7 })));
    assert_eq!(set(101, WRITE_RANGE, 2, -3), Err(Refusal::NoRange));
    flock_release_pid(101);
    assert_eq!(all_free(), [true; 8]);
}

#[test]
fn a_watch_sees_only_its_own_path() {
    let _turn = turn();
    let mut out = [0; 64];
    let watcher = watch::new().unwrap();
    let id = watch::add(watcher, b"/rules.watch", u32::MAX).unwrap();
    watch::note(b'w', b"/another/path");
    assert_eq!(watch::unread(watcher), Some(0));
    watch::note(b'w', b"/rules.watch");
    assert_eq!(watch::read(watcher, &mut out), Some(48));
    assert_eq!((watch::unread(watcher), watch::remove(watcher, id)), (Some(0), Some(())));
    watch::end(watcher);
}

#[test]
fn an_event_adds_up_until_it_is_read() {
    static EVENTS: Board<Counter> = Lock::new([const { None }; 8]);
    let mut out = [0; 8];
    assert!(!board::is_ready(&EVENTS, b"rules"));
    assert_eq!(board::write(&EVENTS, b"rules", b"2"), Some(1));
    assert_eq!(board::write(&EVENTS, b"rules", b"40"), Some(2));
    assert!(board::is_ready(&EVENTS, b"rules"));
    assert_eq!(board::read(&EVENTS, b"rules", &mut out), Some(3));
    assert_eq!(&out[..3], b"42\n");
    assert!(!board::is_ready(&EVENTS, b"rules"));
}

#[test]
fn a_terminal_passes_what_the_master_writes() {
    let _turn = turn();
    let master = terminal::open().unwrap();
    let slave = master | 1;
    terminal::control(master, 0, 0);
    let mut out = [0; 8];
    assert_eq!(terminal::write(master, b"AB"), Some(2));
    assert_eq!((read_terminal(slave, &mut out), &out[..2]), (Some(2), &b"AB"[..]));
    assert!(!terminal::can_read(slave));
    assert!(terminal::close(master) && terminal::close(slave));
}

fn send(end: c_int, bytes: &[u8]) -> i64 {
    send_to_socket(end, bytes, false)
}

fn receive_from(end: c_int) -> Vec<u8> {
    let mut out = [0; 64];
    let len = read_from_socket(end, &mut out);
    out[..usize::try_from(len).unwrap()].to_vec()
}

fn pair() -> [c_int; 2] {
    socket::pair().unwrap()
}

#[test]
fn a_closed_socket_ends_the_data_of_its_peer() {
    let _turn = turn();
    let [a, b] = pair();
    assert_eq!([send(a, b"ping"), send(b, b"pong")], [4, 4]);
    assert_eq!([receive_from(b), receive_from(a)], [b"ping", b"pong"]);
    assert_eq!(socket::close(b), Some(()));
    assert_eq!(receive_from(a), b"");
    socket::close(a);
}

#[test]
fn a_half_closed_socket_still_receives() {
    const NO_MORE_WRITES: c_int = 1;
    let _turn = turn();
    let [a, b] = pair();
    assert_eq!([send(a, b"hi"), unix_shutdown(a, NO_MORE_WRITES).into()], [2, 0]);
    assert_eq!([receive_from(b), receive_from(b)], [&b"hi"[..], b""]);
    assert_eq!([send(a, b"x"), send(b, b"yo")], [-1, 2]);
    assert_eq!(receive_from(a), b"yo");
    socket::close(a);
    socket::close(b);
}

#[test]
fn a_released_name_can_be_used_again() {
    let _turn = turn();
    let listener = socket::listen(b"/run/rules").unwrap();
    assert_eq!((socket::stop_listening(listener), socket::connect(b"/run/rules")), (Some(()), None));
    let listener = socket::listen(b"/run/rules").unwrap();
    socket::stop_listening(listener).unwrap();
    assert_eq!(socket::listen(&[b'n'; 199]), None);
}

#[test]
fn system_v_changes_all_or_nothing_and_picks_by_kind() {
    const KEY: c_int = 0x1C5E1F;
    const DOES_NOT_WAIT: i16 = 0o4000;
    const REMOVE: c_int = 0;
    const SET: c_int = 16;
    const GET: c_int = 12;
    let _turn = turn();
    let set = semget(KEY, 1, 0o1000);
    assert_eq!(semctl(set, 0, SET, 3), 0);
    let change = |by| system_v::change_set(set, &[sembuf { sem_num: 0, sem_op: by, sem_flg: DOES_NOT_WAIT }]);
    assert_eq!([change(-1), change(-9), semctl(set, 0, GET, 0), semctl(set, 0, REMOVE, 0)], [0, -1, 2, 0]);

    let queue = msgget(KEY, 0o1000);
    assert_eq!([system_v::send(queue, 7, b"seven", 0), system_v::send(queue, 9, b"nine", 0)], [0, 0]);
    let take = |wanted| system_v::receive(queue, wanted, 0).unwrap().bytes;
    assert_eq!([take(9), take(7)], [&b"nine"[..], b"seven"]);
    assert_eq!(msgctl(queue, REMOVE), 0);
}
