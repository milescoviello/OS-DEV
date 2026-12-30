use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use net::Address;
use net::tcp::{Read, Rules};
use net::wire::{Frame, Marks, Route};

use super::datagrams::{self, Line};
use super::stream::{self, Stream, Wishes};
use super::{timer, with};
use crate::wait::Wait;

struct Counting;

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
    static HELD_IN_LAST_WAIT: Cell<Option<usize>> = const { Cell::new(None) };
}

#[global_allocator]
static COUNTING: Counting = Counting;

// SAFETY: passes everything on to the host's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = HELD.try_with(|held| held.set(held.get().wrapping_add(layout.size())));
        // SAFETY: passed on to the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, start: *mut u8, layout: Layout) {
        let _ = HELD.try_with(|held| held.set(held.get().wrapping_sub(layout.size())));
        // SAFETY: passed on to the caller.
        unsafe { System.dealloc(start, layout) }
    }
}

pub fn sleep_until_woken(most_ms: u64) {
    HELD_IN_LAST_WAIT.set(Some(HELD.get()));
    timer::pass(most_ms.div_ceil(10));
}

fn both_ends(port: u16) -> (Stream, Stream) {
    let here = Address([127, 0, 0, 1]);
    let server = (Address::NONE, port);
    let is_new = stream::listen(server, Wishes::default()).is_some();
    let client = with(|network, now| {
        let route = network.wire.route_inside(here).unwrap();
        network.ask_for_connection(route, None, port, Rules::default(), now).unwrap()
    });
    let accepted = Stream::accept(server, 1000).unwrap();
    if is_new {
        stream::stop_listening(server);
    }
    (Stream(client), accepted)
}

/// The frames that the last look at the network leaves behind are not the task's.
fn assert_nothing_was_held_while_waiting() {
    const FRAMES: usize = 4096;
    let (held, now) = (HELD_IN_LAST_WAIT.take().expect("no wait"), HELD.get());
    assert!(held <= now + FRAMES, "a task that is stopped in this wait never frees {} bytes", held - now);
}

#[test]
fn short_connections_do_not_keep_later_ones_out() {
    let _alone = crate::cpu::TEST_TURN.lock();
    for _ in 0..1000 {
        let (client, server) = both_ends(7001);
        client.close();
        server.close();
    }
    let kept = with(|network, _| network.connections.len());
    assert!(kept < 300, "{kept} connections are kept");
}

#[test]
fn a_client_never_gets_the_port_of_a_server() {
    let _alone = crate::cpu::TEST_TURN.lock();
    for port in 45_000..46_000 {
        stream::listen((Address::NONE, port), Wishes::default()).unwrap();
        let (client, server) = both_ends(port);
        client.close();
        server.close();
    }
    (45_000..46_000).for_each(|port| stream::stop_listening((Address::NONE, port)));
}

#[test]
fn a_task_that_waits_for_a_socket_holds_no_memory() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let mut data = vec![1; 4 << 20];
    let (client, server) = both_ends(7);
    assert_eq!(client.read(&mut data, 50), Read::Nothing);
    assert_nothing_was_held_while_waiting();
    assert_eq!(server.write(&data), None);
    assert_nothing_was_held_while_waiting();
}

#[test]
fn what_one_end_writes_the_other_reads_until_the_end() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let (client, server) = both_ends(8);
    assert_eq!(client.write(b"question"), Some(()));
    let mut room = [0; 100];
    assert_eq!(server.read(&mut room, 100), Read::Data(8));
    assert_eq!(&room[..8], b"question");
    client.close();
    assert_eq!(server.read(&mut room, 100), Read::End);
    server.close();
}

#[test]
fn an_echo_brings_the_answer_to_the_one_who_asked() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let here = Address([127, 0, 0, 1]);
    let question = [&[8, 0, 0, 0, 9, 9, 0, 3][..], b"payload"].concat();
    assert_eq!(datagrams::send_echo(Marks::USUAL, here, 0x1234, &question), Some(()));
    assert!(datagrams::receive(0x1234, 0).is_none(), "an echo does not arrive at a port");
    assert!(datagrams::receive(Line::Echo(0x4321), 0).is_none());
    assert_eq!(datagrams::next_len(Line::Echo(0x1234)), Some(question.len()));
    let answer = datagrams::receive(Line::Echo(0x1234), 0).unwrap();
    assert_eq!(
        (answer.from, answer.data[0], &answer.data[4..]),
        (here, 0, &[&[0x12, 0x34, 0, 3][..], b"payload"].concat()[..])
    );
    assert_eq!(datagrams::send_echo(Marks::USUAL, here, 1, b"no question"), None);
}

#[test]
fn a_client_does_not_wait_until_the_server_accepts() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let here = Address([127, 0, 0, 1]);
    let server = (Address::NONE, 10);
    let ask = || {
        with(|network, now| {
            let route = network.wire.route_inside(here).unwrap();
            Stream(network.ask_for_connection(route, None, 10, Rules::default(), now).unwrap())
        })
    };
    stream::listen(server, Wishes::default()).unwrap();
    let start = timer::ms();
    let (first, second) = (ask(), ask());
    assert_eq!((first.wait_for_answer(), second.wait_for_answer()), (Ok(()), Ok(())));
    assert_eq!(first.write(b"early"), Some(()));
    assert!(stream::has_request(server));
    let accepted = Stream::accept(server, 0).unwrap();
    let mut room = [0; 100];
    assert_eq!((accepted.read(&mut room, 0), timer::ms()), (Read::Data(5), start));
    stream::stop_listening(server);
    assert_eq!(second.read(&mut room, 100), Read::End, "nobody will accept it any more");
    assert!(!stream::has_request(server));
    [first, second, accepted].into_iter().for_each(Stream::close);
}

#[test]
fn without_an_address_others_are_out_of_reach_at_once() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let start = timer::ms();
    let refusal = Stream::start((Address([192, 0, 2, 1]), 80), None, Wishes::default()).map(|_| ()).err();
    assert!(matches!(refusal, Some(stream::Failure::Unreachable)) && timer::ms() == start);
}

#[test]
fn a_transfer_inside_the_machine_waits_for_nothing() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let (client, server) = both_ends(9);
    let data: Vec<u8> = (0..1 << 20).map(|at: u32| (at ^ at >> 9) as u8).collect();
    let (start, mut sent, mut received, mut room) = (timer::ms(), 0, Vec::new(), [0; 65_536]);
    while received.len() < data.len() {
        let written = client.write_as(&data[sent..], Wait::GiveUp).unwrap();
        sent += written;
        let read = server.read(&mut room, 1000);
        let Read::Data(len) = read else { panic!("{read:?} after {} of {sent} bytes", received.len()) };
        received.extend_from_slice(&room[..len]);
    }
    assert!(received == data);
    assert_eq!(timer::ms(), start);
    client.close();
    server.close();
}

#[test]
fn what_only_this_computer_can_send_does_not_come_from_outside() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let (here, own, other) = (Address::THIS_COMPUTER, Address([10, 0, 2, 15]), Address([10, 0, 2, 2]));
    let before = with(|network, _| core::mem::replace(&mut network.wire.settings.own, own));
    datagrams::take_port((Address::NONE, 700)).unwrap();
    let arrives = |from, to, is_from_inside| {
        let route = Route { marks: Marks::USUAL, own_mac: [2; 6], own: from, mac: [1; 6], to };
        let frame = Frame::udp(&route, 1, 1000, 700, b"hello").unwrap();
        with(|network, now| network.receive(frame.bytes(), is_from_inside, now));
        datagrams::receive(700, 0).is_some()
    };
    assert_eq!([arrives(other, own, false), arrives(here, here, true), arrives(own, own, true)], [true; 3]);
    assert_eq!([arrives(other, here, false), arrives(here, own, false), arrives(own, own, false)], [false; 3]);
    datagrams::give_port_back((Address::NONE, 700));
    assert!(!arrives(other, own, false), "nobody is there any more");
    with(|network, _| network.wire.settings.own = before);
}

#[test]
fn a_port_without_a_server_refuses_at_once() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let start = timer::ms();
    let client = with(|network, now| {
        let route = network.wire.route_inside(Address::THIS_COMPUTER).unwrap();
        Stream(network.ask_for_connection(route, None, 12, Rules::default(), now).unwrap())
    });
    assert_eq!((client.wait_for_answer(), timer::ms()), (Err(stream::Failure::Refused), start));
    client.close();
}

#[test]
fn a_server_is_only_at_its_own_address() {
    let _alone = crate::cpu::TEST_TURN.lock();
    let (here, own) = (Address::THIS_COMPUTER, Address([10, 0, 2, 15]));
    let before = with(|network, _| core::mem::replace(&mut network.wire.settings.own, own));
    stream::listen((here, 11), Wishes::default()).unwrap();
    assert_eq!(stream::listen((Address::NONE, 11), Wishes::default()), None, "somebody is there");
    let start = |to| Stream::start((to, 11), None, Wishes::default()).map(Stream::close);
    assert_eq!([start(here), start(own)], [Ok(()), Err(stream::Failure::Refused)]);
    stream::listen((own, 11), Wishes::default()).unwrap();
    assert_eq!([start(here), start(own)], [Ok(()); 2]);
    assert!(Stream::accept((own, 11), 0).is_some_and(|stream| stream.own_place() == Some((own, 11))));
    stream::stop_listening((here, 11));
    assert_eq!([start(here), start(own)], [Err(stream::Failure::Refused), Ok(())]);
    stream::stop_listening((own, 11));
    with(|network, _| network.wire.settings.own = before);
}
