use crate::files::open_path::OpenPath;
use std::sync::{MutexGuard, PoisonError};

use super::channels::Pipe;
use super::epoll::Epoll;
use super::event::Event;
use super::file::{Access, RegularFile, Seek};
use super::kinds::Kind;
use super::sockets::{Socket, State};
use super::*;
use crate::files::Path;
use crate::ipc::socket;
use crate::processes::limits::{self, Limit};
use crate::processes::{self, tests::Running};
use abi::{EPOLL_CTL_ADD, EPOLL_CTL_DEL, EPOLL_CTL_MOD, epoll_event};

const TO_READ: u32 = 1;
const ONCE_PER_CHANGE: u32 = 1 << 31;
const ONCE: u32 = 1 << 30;

struct Machine {
    running: Running,
    first: Process,
    second: Process,
    _turn: MutexGuard<'static, ()>,
}

impl Machine {
    fn new() -> Self {
        let turn = crate::cpu::TEST_TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let [first, second] = [100, 101].map(processes::tests::start);
        let mut running = Running::new();
        running.run_as(first);
        Self { running, first, second, _turn: turn }
    }

    fn add(&self, kind: Kind) -> c_int {
        add(self.first, Open::new(kind, false), false).unwrap()
    }

    fn event(&self) -> c_int {
        self.add(Kind::Event(Event::new(0, false).unwrap()))
    }

    fn run_as(&mut self, process: Process) {
        self.running.run_as(process);
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        for process in [self.first, self.second] {
            close_all(process, |_| true);
            limits::start(process);
            processes::tests::end(process);
        }
    }
}

fn read(number: c_int) -> Result<Vec<u8>, Refusal> {
    let mut out = [0; 16];
    transfer::read(number, &mut out).map(|len| out[..len].to_vec())
}

fn post(number: c_int, value: u64) {
    assert_eq!(transfer::write(number, &value.to_ne_bytes()), Ok(8));
}

fn is_readable(process: Process, number: c_int) -> bool {
    get(process, number).unwrap().ready(process, TO_READ) == TO_READ
}

#[test]
fn a_new_descriptor_gets_the_lowest_free_number() {
    let machine = Machine::new();
    let process = machine.first;
    assert_eq!([(); 4].map(|()| machine.event()), [3, 4, 5, 6]);
    close(process, 4).unwrap();
    assert_eq!([machine.event(), machine.event()], [4, 7]);
    assert_eq!(duplicate(process, 3, 1, false), Some(1), "a program can replace its standard output");
    assert_eq!(duplicate(process, 3, MOST, false), None);
    assert_eq!((close(process, 40), get(process, -1).is_none()), (None, true));
    limits::set(process, Limit::Files, 5);
    assert_eq!(add(process, Open::new(Kind::Event(Event::new(0, false).unwrap()), false), false), None);
    close(process, 7).unwrap();
    assert_eq!(machine.event(), 7);
}

#[test]
fn copies_share_the_file_and_its_place() {
    let machine = Machine::new();
    let file = RegularFile::new(
        OpenPath::without_inode(b"/a").unwrap(),
        0,
        Access { may_read: true, may_write: true, appends: false, is_flushed: false, is_link_itself: false },
    );
    let number = machine.add(Kind::File(file));
    let copy = duplicate(machine.first, number, 9, false).unwrap();
    let event = machine.event();
    copy_all(machine.second, machine.first).unwrap();
    let seek = |process, number, offset, from| match &get(process, number).unwrap().kind {
        Kind::File(file) => file.seek(offset, from),
        _ => None,
    };
    const FROM_THE_START: c_int = 0;
    const FROM_HERE: c_int = 1;
    assert_eq!(seek(machine.first, number, 10, FROM_THE_START), Some(10));
    assert_eq!(seek(machine.first, copy, 5, FROM_HERE), Some(15));
    assert_eq!(seek(machine.second, number, 1, FROM_HERE), Some(16));
    assert_eq!(seek(machine.second, number, -17, FROM_HERE), None);
    post(event, 7);
    assert!(is_readable(machine.second, event), "an event that a child inherits is the same event");
    assert_eq!(read(event), Ok(7u64.to_ne_bytes().to_vec()));
    assert!(!is_readable(machine.second, event));
}

#[test]
fn a_pipe_ends_with_the_last_copy_of_its_write_end() {
    let mut machine = Machine::new();
    let ends = Pipe::pair(false).unwrap().map(Kind::Pipe);
    let [reader, writer] = add_pair(machine.first, ends, false, false).unwrap();
    copy_all(machine.second, machine.first).unwrap();
    assert_eq!(transfer::write(writer, b"ab"), Ok(2));
    close(machine.first, writer).unwrap();
    assert_eq!((read(reader), read(reader)), (Ok(b"ab".to_vec()), Err(Refusal::TryAgain)));
    close(machine.second, reader).unwrap();
    machine.run_as(machine.second);
    assert_eq!(transfer::write(writer, b"c"), Ok(1));
    close_all(machine.second, |_| true);
    machine.run_as(machine.first);
    assert_eq!((read(reader), read(reader)), (Ok(b"c".to_vec()), Ok(Vec::new())));
}

#[test]
fn exec_closes_what_asks_for_it() {
    let machine = Machine::new();
    let numbers = [machine.event(), machine.event(), machine.event()];
    change(machine.first, numbers[1], |descriptor| descriptor.ends_at_exec = true).unwrap();
    assert_eq!(duplicate(machine.first, numbers[1], 20, false), Some(20));
    close_all(machine.first, |descriptor| descriptor.ends_at_exec);
    let is_open = |number| get(machine.first, number).is_some();
    assert_eq!([numbers[0], numbers[1], numbers[2], 20].map(is_open), [true, false, true, true]);
}

struct Watcher<'a>(&'a Machine, Epoll);

impl Watcher<'_> {
    fn change(&self, operation: u32, number: c_int, events: u32) -> Result<(), c_int> {
        let open = get(self.0.first, number);
        self.1.change(operation as c_int, number, open, events, number as u64 * 10)
    }

    fn events(&self) -> Vec<(u32, u64)> {
        let mut out = [epoll_event { events: 0, data: 0 }; 4];
        let count = self.1.take_events(self.0.first, &mut out);
        out[..count].iter().map(|event| (event.events, event.data)).collect()
    }
}

#[test]
fn epoll_reports_as_often_as_it_was_asked_to() {
    let machine = Machine::new();
    let watcher = Watcher(&machine, Epoll::new());
    let [always, changes, once] = [machine.event(), machine.event(), machine.event()];
    watcher.change(EPOLL_CTL_ADD, always, TO_READ).unwrap();
    watcher.change(EPOLL_CTL_ADD, changes, TO_READ | ONCE_PER_CHANGE).unwrap();
    watcher.change(EPOLL_CTL_ADD, once, TO_READ | ONCE).unwrap();
    assert_eq!(watcher.events(), []);
    [always, changes, once].iter().for_each(|&number| post(number, 1));
    assert_eq!(watcher.events(), [(TO_READ, 30), (TO_READ, 40), (TO_READ, 50)]);
    assert_eq!(watcher.events(), [(TO_READ, 30)]);
    post(changes, 1);
    assert_eq!(watcher.events(), [(TO_READ, 30), (TO_READ, 40)], "more data is a change");
    read(changes).unwrap();
    assert_eq!(watcher.events(), [(TO_READ, 30)]);
    post(changes, 1);
    watcher.change(EPOLL_CTL_MOD, once, TO_READ).unwrap();
    assert_eq!(watcher.events(), [(TO_READ, 30), (TO_READ, 40), (TO_READ, 50)]);
}

#[test]
fn epoll_forgets_a_file_with_its_last_descriptor() {
    let machine = Machine::new();
    let watcher = Watcher(&machine, Epoll::new());
    let number = machine.event();
    assert_eq!(watcher.change(EPOLL_CTL_MOD, number, TO_READ), Err(-2));
    watcher.change(EPOLL_CTL_ADD, number, TO_READ).unwrap();
    assert_eq!(watcher.change(EPOLL_CTL_ADD, number, TO_READ), Err(-17));
    post(number, 1);
    duplicate(machine.first, number, 30, false).unwrap();
    close(machine.first, number).unwrap();
    assert_eq!(watcher.events(), [(TO_READ, 30)], "the copy keeps the file open");
    assert_eq!(machine.event(), number);
    watcher.change(EPOLL_CTL_ADD, number, TO_READ).unwrap();
    close(machine.first, 30).unwrap();
    assert_eq!(watcher.events(), []);
    post(number, 1);
    assert_eq!(watcher.events(), [(TO_READ, 30)], "the number now stands for the new file");
    watcher.change(EPOLL_CTL_DEL, number, 0).unwrap();
    assert_eq!((watcher.events().len(), watcher.change(EPOLL_CTL_DEL, number, 0)), (0, Err(-2)));
}

#[test]
fn a_file_on_its_way_stays_open() {
    let machine = Machine::new();
    let ends = socket::pair().unwrap();
    let [own, peer] = ends.map(|end| machine.add(Kind::Socket(Socket::new(State::Local { end: Some(end) }))));
    let ends_of_pipe = Pipe::pair(false).unwrap().map(Kind::Pipe);
    let [reader, writer] = add_pair(machine.first, ends_of_pipe, false, false).unwrap();
    socket::send_file(ends[0], get(machine.first, writer).unwrap()).unwrap();
    close(machine.first, writer).unwrap();
    assert_eq!(read(reader), Err(Refusal::TryAgain));
    let received = add(machine.first, socket::receive_file(ends[1]).unwrap(), false).unwrap();
    assert_eq!((transfer::write(received, b"x"), read(reader)), (Ok(1), Ok(b"x".to_vec())));
    socket::send_file(ends[0], get(machine.first, received).unwrap()).unwrap();
    [received, own].iter().for_each(|&number| close(machine.first, number).unwrap());
    assert_eq!(read(reader), Err(Refusal::TryAgain));
    close(machine.first, peer).unwrap();
    assert_eq!(read(reader), Ok(Vec::new()), "it was closed with the connection");
}

#[test]
fn a_file_comes_with_the_bytes_of_its_message() {
    let machine = Machine::new();
    let ends = socket::pair().unwrap();
    let [own, peer] = ends.map(|end| machine.add(Kind::Socket(Socket::new(State::Local { end: Some(end) }))));
    let ends_of_pipe = Pipe::pair(false).unwrap().map(Kind::Pipe);
    let [reader, _] = add_pair(machine.first, ends_of_pipe, false, false).unwrap();
    let pass = || socket::send_file(ends[0], get(machine.first, reader).unwrap()).unwrap();
    let has_file = || socket::receive_read_file(ends[1]).is_some();
    transfer::write(own, b"ab").unwrap();
    pass();
    assert_eq!((read(peer), has_file()), (Ok(b"ab".to_vec()), false), "its message has not come");
    transfer::write(own, b"cd").unwrap();
    transfer::write(own, b"ef").unwrap();
    pass();
    pass();
    transfer::write(own, b"gh").unwrap();
    transfer::write(own, b"ij").unwrap();
    assert_eq!((read(peer), has_file(), has_file()), (Ok(b"cd".to_vec()), true, false));
    assert_eq!((read(peer), has_file(), has_file(), has_file()), (Ok(b"efgh".to_vec()), true, true, false));
    assert_eq!((read(peer), has_file()), (Ok(b"ij".to_vec()), false));
}

#[test]
fn socket_options_are_kept() {
    let socket = Socket::new(State::Datagrams { place: (net::Address::NONE, 0), peer: None, is_echo: false });
    let get = |level, option| {
        let mut out = [0xFF; 16];
        socket.get_option(level, option, &mut out).map(|len| out[..len].to_vec())
    };
    let number = |number: c_int| Ok(number.to_ne_bytes().to_vec());
    let set = |level, option, value: c_int| socket.set_option(level, option, &value.to_ne_bytes());
    assert_eq!([get(1, 3), get(1, 39), get(1, 7)], [number(2), number(2), number(212_992)]);
    assert_eq!([set(1, 7, 10), set(1, 8, 3000), set(1, 8, -1)], [Ok(()), Ok(()), Err(-22)]);
    assert_eq!([get(1, 7), get(1, 8)], [number(2048), number(6000)]);
    assert_eq!([set(1, 2, 1), set(6, 1, 1), set(1, 77, 1)], [Ok(()), Err(-92), Err(-92)]);
    assert_eq!([get(1, 2), get(6, 1), get(1, 9), get(1, 77)], [number(1), Err(-95), number(0), Err(-92)]);
    assert_eq!((get(1, 17), socket.get_option(1, 17, &mut [0; 8])), (Ok(vec![0; 12]), Err(-14)));
}
