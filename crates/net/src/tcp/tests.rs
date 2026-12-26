extern crate std;

use std::collections::VecDeque;
use std::vec::Vec;

use testkit::Rng;

use super::*;

const FIRST_ASKED_MS: u64 = 1000;

struct OnTheWay {
    segment: Segment<'static>,
    data: Vec<u8>,
    arrives: u64,
}

struct Side {
    connection: Option<Connection>,
    to_send: Vec<u8>,
    received: Vec<u8>,
    sent: usize,
    has_closed: bool,
}

struct Link {
    rng: Rng,
    loss_percent: usize,
    on_the_way: VecDeque<(usize, OnTheWay)>,
}

impl Link {
    fn send(&mut self, to: usize, segment: &Segment, now: u64) {
        assert!(segment.data.len() <= LARGEST_PART);
        if self.rng.below(100) < self.loss_percent {
            return;
        }
        for _ in 0..1 + usize::from(self.rng.below(100) < self.loss_percent) {
            let arrives = now + 5 + self.rng.below(if self.loss_percent > 0 { 40 } else { 1 }) as u64;
            let copy = OnTheWay { segment: Segment { data: &[], ..*segment }, data: segment.data.to_vec(), arrives };
            self.on_the_way.push_back((to, copy));
        }
    }
}

fn side(rng: &mut Rng, len: usize) -> Side {
    let to_send = (0..len).map(|_| rng.byte()).collect();
    Side { connection: None, to_send, received: Vec::new(), sent: 0, has_closed: false }
}

fn exchange_and_close(seed: u64, loss_percent: usize, lens: [usize; 2], read_at_once: u32) -> u64 {
    let mut rng = Rng::new(seed);
    let mut sides = lens.map(|len| side(&mut rng, len));
    let mut link = Link { rng: Rng::new(!seed), loss_percent, on_the_way: VecDeque::new() };
    let first = Sequence(u32::MAX - 5000);
    sides[0].connection = Some(Connection::ask(40_000, 80, first, 0, &mut |segment| link.send(1, segment, 0)));
    for now in (0..1_000_000).step_by(2) {
        for _ in 0..link.on_the_way.len() {
            let (to, moving) = link.on_the_way.pop_front().unwrap();
            if moving.arrives > now {
                link.on_the_way.push_back((to, moving));
                continue;
            }
            let segment = Segment { data: &moving.data, ..moving.segment };
            let mut send = |segment: &Segment| link.send(1 - to, segment, now);
            match &mut sides[to].connection {
                Some(connection) => connection.receive(&segment, now, &mut send),
                None => sides[to].connection = Some(Connection::answer(&segment, Sequence(9), now, &mut send)),
            }
        }
        for (index, side) in sides.iter_mut().enumerate() {
            let Some(connection) = &mut side.connection else { continue };
            let mut send = |segment: &Segment| link.send(1 - index, segment, now);
            connection.tick(now, &mut send);
            side.sent += connection.write(&side.to_send[side.sent..], now, &mut send);
            let mut out = std::vec![0; rng.below(read_at_once)];
            if let Read::Data(len) = connection.read(&mut out, &mut send) {
                side.received.extend(&out[..len]);
            }
            if side.sent == side.to_send.len() && !side.has_closed && connection.is_open() {
                connection.close_after_sending(now, &mut send);
                side.has_closed = true;
            }
        }
        let is_done = |side: &Side| side.connection.as_ref().is_some_and(|connection| connection.end().is_some());
        if sides.iter().all(is_done) && sides.iter().all(|side| side.connection.as_ref().unwrap().unread() == 0) {
            assert!(sides[0].received == sides[1].to_send && sides[1].received == sides[0].to_send);
            assert!(sides.iter().all(|side| side.connection.as_ref().unwrap().end() == Some(End::Finished)));
            return now;
        }
    }
    panic!("seed {seed}: not done, {} and {} bytes arrived", sides[1].received.len(), sides[0].received.len());
}

#[test]
fn every_byte_arrives_once_and_in_order() {
    assert!(exchange_and_close(1, 0, [300_000, 10], 9000) < 5000);
    for seed in 2..42 {
        exchange_and_close(seed, seed as usize % 4 * 8, [60_000 + seed as usize * 700, seed as usize * 900], 5000);
    }
}

#[test]
fn a_slow_reader_slows_the_sender_down() {
    exchange_and_close(50, 0, [200_000, 0], 60);
}

fn open() -> (Connection, Vec<(Sequence, Flags, usize)>) {
    let mut connection = Connection::ask(1, 2, Sequence(99), 0, &mut |_| {});
    let flags = Flags(Flags::SYN | Flags::ACK);
    connection.receive(&answer(100, flags, 4000), 0, &mut |_| {});
    assert!(connection.is_open());
    (connection, Vec::new())
}

fn answer(acknowledged: u32, flags: Flags, window: u16) -> Segment<'static> {
    let sequence = Sequence(if flags.has(Flags::SYN) { 499 } else { 500 });
    Segment { from_port: 2, to_port: 1, sequence, acknowledged: Sequence(acknowledged), flags, window, data: &[] }
}

#[test]
fn no_more_is_on_the_way_than_the_peer_has_room_for() {
    let (mut connection, mut sent) = open();
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.flags, segment.data.len()));
    assert_eq!(connection.write(&[1; 9000], 0, &mut send), 9000);
    assert_eq!(sent.iter().map(|(_, _, len)| len).sum::<usize>(), 4000);
}

#[test]
fn three_equal_answers_bring_the_lost_part_at_once() {
    let (mut connection, mut sent) = open();
    connection.write(&[1; 4000], 0, &mut |_| {});
    for now in 1..=3 {
        connection.receive(&answer(100, Flags(Flags::ACK), 4000), now, &mut |segment| {
            sent.push((segment.sequence, segment.flags, segment.data.len()));
        });
    }
    assert_eq!(sent[0], (Sequence(100), Flags(Flags::PSH | Flags::ACK), LARGEST_PART));
    assert!(connection.sender.congestion().1 < 10 * LARGEST_PART);
}

#[test]
fn a_closed_window_is_asked_with_one_byte() {
    let ((mut connection, _), mut sent) = (open(), Vec::new());
    let ack = |acknowledged, window| answer(acknowledged, Flags(Flags::ACK), window);
    connection.receive(&ack(100, 0), 0, &mut |_| {});
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.data.len()));
    assert_eq!(connection.write(&[1; 5000], 0, &mut send), 5000);
    connection.tick(FIRST_ASKED_MS - 1, &mut send);
    connection.tick(FIRST_ASKED_MS, &mut send);
    connection.receive(&ack(100, 0), FIRST_ASKED_MS + 1, &mut send);
    connection.receive(&ack(101, 2000), FIRST_ASKED_MS + 2, &mut send);
    assert_eq!(sent, [(Sequence(100), 1), (Sequence(101), LARGEST_PART), (Sequence(1501), 2000 - LARGEST_PART)]);
}

#[test]
fn a_peer_with_a_whole_frame_hears_of_new_room() {
    const LEFT: usize = 1407;
    let ((mut connection, _), mut sent) = (open(), Vec::new());
    let filled = usize::from(connection.receiver.window()) - LEFT;
    let data = std::vec![7; filled];
    let mut start = 0;
    for part in data.chunks(1440) {
        let segment = Segment { data: part, ..answer(100, Flags(Flags::ACK), 4000) };
        connection.receive(&Segment { sequence: segment.sequence.plus(start), ..segment }, 0, &mut |_| {});
        start += part.len();
    }
    assert_eq!(usize::from(connection.receiver.window()), LEFT);
    let mut room = std::vec![0; filled];
    assert_eq!(connection.read(&mut room, &mut |segment| sent.push(segment.window)), Read::Data(filled));
    assert_eq!(sent, [connection.receiver.window()]);
}

#[test]
fn an_end_that_stops_writing_can_still_read() {
    let (mut connection, mut sent) = open();
    connection.write(&[1; 10], 0, &mut |_| {});
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.flags, segment.data.len()));
    connection.close_after_sending(0, &mut send);
    assert_eq!(connection.write(&[1; 10], 0, &mut send), 0);
    assert!(connection.is_open() && !connection.takes_data() && connection.room_to_write() == 0);
    assert_eq!(sent, [(Sequence(110), Flags(Flags::FIN | Flags::ACK), 0)]);
    let data = Segment { data: b"answer", ..answer(111, Flags(Flags::ACK), 4000) };
    connection.receive(&data, 1, &mut |_| {});
    let mut room = [0; 10];
    assert_eq!(connection.read(&mut room, &mut |_| {}), Read::Data(6));
    assert_eq!(connection.read(&mut room, &mut |_| {}), Read::Nothing);
    connection.stop_reading();
    assert_eq!(connection.read(&mut room, &mut |_| {}), Read::End);
}

#[test]
fn connections_that_get_no_answer_end() {
    let mut asked = 1;
    let mut connection = Connection::ask(1, 2, Sequence(99), 0, &mut |_| {});
    (0..10_000).for_each(|now| connection.tick(now, &mut |_| asked += 1));
    assert_eq!((connection.end(), asked), (Some(End::TimedOut), HANDSHAKES));

    let mut connection = Connection::ask(1, 2, Sequence(99), 0, &mut |_| {});
    connection.receive(&answer(7, Flags(Flags::RST | Flags::ACK), 0), 0, &mut |_| {});
    assert!(connection.is_asking());
    connection.receive(&answer(100, Flags(Flags::RST | Flags::ACK), 0), 0, &mut |_| {});
    assert_eq!(connection.end(), Some(End::Refused));

    let (mut connection, _) = open();
    connection.write(&[1; 10], 0, &mut |_| {});
    (0..60_000).for_each(|now| connection.tick(now, &mut |_| {}));
    assert_eq!(connection.end(), Some(End::TimedOut));
}
