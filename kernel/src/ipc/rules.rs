use core::ffi::{CStr, c_int};
use core::ptr::null_mut;
use std::sync::{MutexGuard, PoisonError};

use super::board::{self, Board, Counter};
use super::file_lock::*;
use super::queue::*;
use super::semaphore::*;
use super::socket::*;
use super::system_v::*;
use super::terminal::*;
use super::watch::*;
use crate::bindings::sembuf;
use crate::lock::Lock;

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
    // SAFETY: the names are C strings, and each buffer has the size passed with it.
    unsafe {
        let queue = mqueue_open(c"/rules".as_ptr(), 4, 64);
        assert_eq!(mqueue_send(queue, c"lo".as_ptr().cast(), 2, 1), 2);
        assert_eq!(mqueue_send(queue, c"hi".as_ptr().cast(), 2, 9), 2);
        let mut priority = 0;
        assert_eq!(received(|out, room| mqueue_receive(queue, out.cast(), room, &raw mut priority)), b"hi");
        assert_eq!(priority, 9);
        assert_eq!(received(|out, room| mqueue_receive(queue, out.cast(), room, null_mut())), b"lo");
        assert_eq!(mqueue_unlink(c"/rules".as_ptr()), 0);
    }
}

#[test]
fn a_semaphore_is_made_only_when_asked() {
    let _turn = turn();
    // SAFETY: the names are C strings.
    unsafe {
        assert_eq!(sem_named_open(c"/missing".as_ptr(), 0, 1), -1);
        let semaphore = sem_named_open(c"/rules".as_ptr(), CREATE, 1);
        assert!(semaphore >= 0);
        assert_eq!(sem_named_open(c"/rules".as_ptr(), CREATE | ONLY_NEW, 1), -1);
        assert_eq!([sem_named_trywait(semaphore), sem_named_trywait(semaphore)], [0, -1]);
        assert_eq!([sem_named_post(semaphore), sem_named_trywait(semaphore)], [0, 0]);
        assert_eq!([sem_named_close(semaphore), sem_named_unlink(c"/rules".as_ptr())], [0, 0]);
    }
}

#[test]
fn locks_exclude_and_end_with_their_owner() {
    const SHARED: c_int = 1 | 4;
    const ALONE: c_int = 2 | 4;
    let _turn = turn();
    // SAFETY: the name is a C string.
    let lock = |owner, operation| unsafe { flock_op(c"/rules.lock".as_ptr(), owner, operation) };
    assert_eq!([lock(101, ALONE), lock(102, ALONE), lock(101, 8)], [0, -1, 0]);
    assert_eq!([lock(101, SHARED), lock(102, SHARED), lock(103, ALONE)], [0, 0, -1]);
    flock_release_pid(101);
    flock_release_pid(102);
    assert_eq!([lock(103, ALONE), lock(103, 8)], [0, 0]);
}

#[test]
fn a_watch_sees_only_its_own_path() {
    let _turn = turn();
    // SAFETY: the names are C strings, and each buffer has the size passed with it.
    unsafe {
        let watcher = inotify_new();
        let watch = inotify_add(watcher, c"/rules.watch".as_ptr(), u32::MAX);
        inotify_feed(b'w'.cast_signed(), c"/another/path".as_ptr());
        assert_eq!(inotify_ready(watcher), 0);
        inotify_feed(b'w'.cast_signed(), c"/rules.watch".as_ptr());
        assert_eq!(inotify_ready(watcher), 1);
        assert!(!received(|out, room| inotify_read(watcher, out.cast(), room)).is_empty());
        assert_eq!([inotify_ready(watcher), inotify_rm(watcher, watch)], [0, 0]);
        inotify_free(watcher);
    }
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
    let master = pty_open();
    let slave = master | 1;
    pty_ctl(master, 0, 0);
    // SAFETY: each buffer has the size passed with it.
    unsafe {
        assert_eq!(pty_write(master, c"AB".as_ptr().cast(), 2), 2);
        assert_eq!(received(|out, room| pty_read(slave, out.cast(), room)), b"AB");
    }
    assert_eq!([pty_ready(slave), pty_close(master), pty_close(slave)], [0, 0, 0]);
}

fn send(end: c_int, bytes: &[u8]) -> i64 {
    // SAFETY: the pointer and the length are those of the bytes.
    unsafe { unix_send(end, bytes.as_ptr().cast(), bytes.len() as u64) }
}

fn receive_from(end: c_int) -> Vec<u8> {
    // SAFETY: the buffer has the size passed with it.
    received(|out, room| unsafe { unix_recv(end, out.cast(), room) })
}

fn pair() -> [c_int; 2] {
    let mut ends = [-1; 2];
    let [first, second] = ends.each_mut();
    // SAFETY: both can be written to.
    assert_eq!(unsafe { unix_socketpair(first, second) }, 0);
    ends
}

#[test]
fn a_closed_socket_ends_the_data_of_its_peer() {
    let _turn = turn();
    let [a, b] = pair();
    assert_eq!([send(a, b"ping"), send(b, b"pong")], [4, 4]);
    assert_eq!([receive_from(b), receive_from(a)], [b"ping", b"pong"]);
    assert_eq!(unix_close(b), 0);
    assert_eq!(receive_from(a), b"");
    unix_close(a);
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
    unix_close(a);
    unix_close(b);
}

#[test]
fn a_released_name_can_be_used_again() {
    let _turn = turn();
    // SAFETY: the names are C strings.
    let (listen, connect) =
        (|name: &CStr| unsafe { unix_listen(name.as_ptr()) }, |name: &CStr| unsafe { unix_connect(name.as_ptr()) });
    let listener = listen(c"/run/rules");
    assert_eq!([unix_unlisten(listener), connect(c"/run/rules")], [0, -1]);
    let listener = listen(c"/run/rules");
    assert!(listener >= 0);
    unix_unlisten(listener);
    let long = std::ffi::CString::new([b'n'; 199]).unwrap();
    assert_eq!(listen(&long), -1);
}

#[test]
fn system_v_changes_all_or_nothing_and_picks_by_kind() {
    const KEY: c_int = 0x1C5E1F;
    const DOES_NOT_WAIT: i16 = 0o4000;
    const REMOVE: c_int = 0;
    const SET: c_int = 16;
    const GET: c_int = 12;
    let _turn = turn();
    let set = sysv_semget(KEY, 1, 0o1000);
    assert_eq!(sysv_semctl(set, 0, SET, 3), 0);
    let change = |by| {
        let mut change = sembuf { sem_num: 0, sem_op: by, sem_flg: DOES_NOT_WAIT };
        // SAFETY: one change is passed.
        unsafe { sysv_semop(set, &raw mut change, 1) }
    };
    assert_eq!([change(-1), change(-9), sysv_semctl(set, 0, GET, 0), sysv_semctl(set, 0, REMOVE, 0)], [0, -1, 2, 0]);

    let queue = sysv_msgget(KEY, 0o1000);
    let mut kind = 0;
    // SAFETY: each buffer has the size passed with it.
    unsafe {
        assert_eq!(sysv_msgsnd(queue, 7, c"seven".as_ptr().cast(), 5, 0), 0);
        assert_eq!(sysv_msgsnd(queue, 9, c"nine".as_ptr().cast(), 4, 0), 0);
        let mut take = |wanted| {
            received(|out, room| sysv_msgrcv(queue, wanted, out.cast(), room as c_int, &raw mut kind, 0).into())
        };
        assert_eq!([take(9), take(7)], [&b"nine"[..], b"seven"]);
    }
    assert_eq!(sysv_msgctl(queue, REMOVE), 0);
}
