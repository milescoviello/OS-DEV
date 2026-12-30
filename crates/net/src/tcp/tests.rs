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
    sides[0].connection =
        Some(Connection::ask([40_000, 80], first, Rules::default(), 0, &mut |segment| link.send(1, segment, 0)));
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
                None => {
                    sides[to].connection =
                        Some(Connection::answer(&segment, Sequence(9), Rules::default(), now, &mut send))
                }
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
            let ends = sides.each_ref().map(|side| side.connection.as_ref().unwrap().end().unwrap());
            assert_eq!(ends, [End::Finished; 2], "seed {seed}");
            return now;
        }
    }
    panic!("seed {seed}: not done, {} and {} bytes arrived", sides[1].received.len(), sides[0].received.len());
}

#[test]
fn every_byte_arrives_once_and_in_order() {
    assert!(exchange_and_close(1, 0, [300_000, 10], 9000) < 5000);
    for seed in 2..400 {
        exchange_and_close(seed, seed as usize % 4 * 8, [60_000 + seed as usize * 700, seed as usize * 900], 5000);
    }
}

#[test]
fn a_slow_reader_slows_the_sender_down() {
    exchange_and_close(50, 0, [200_000, 0], 60);
}

fn open() -> (Connection, Vec<(Sequence, Flags, usize)>) {
    let mut connection = Connection::ask([1, 2], Sequence(99), Rules::default(), 0, &mut |_| {});
    let flags = Flags(Flags::SYN | Flags::ACK);
    connection.receive(&answer(100, flags, 4000), 0, &mut |_| {});
    assert!(connection.is_open());
    (connection, Vec::new())
}

fn answer(acknowledged: u32, flags: Flags, window: u16) -> Segment<'static> {
    let options = Options { largest_segment: Some(LARGEST_SEGMENT), ..Options::default() };
    let acknowledged = Sequence(acknowledged);
    let sequence = Sequence(if flags.has(Flags::SYN) { 499 } else { 500 });
    Segment { from_port: 2, to_port: 1, sequence, acknowledged, flags, window, options, data: &[] }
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
fn much_can_be_on_the_way_to_a_far_peer() {
    let ms = exchange_and_close(60, 0, [3_000_000, 0], 1_000_000);
    assert!(ms < 400, "{ms} ms for 3 MB with 12 ms for each round");
}

fn open_with_ranges() -> Connection {
    let mut connection = Connection::ask([1, 2], Sequence(99), Rules::default(), 0, &mut |_| {});
    let largest_segment = Some(LARGEST_SEGMENT);
    let options = Options { largest_segment, window_shift: Some(7), takes_ranges: true, ..Options::default() };
    let accepted = Segment { options, ..answer(100, Flags(Flags::SYN | Flags::ACK), 60_000) };
    connection.receive(&accepted, 0, &mut |_| {});
    connection
}

#[test]
fn only_what_was_lost_is_sent_again() {
    let (mut connection, mut sent) = (open_with_ranges(), Vec::new());
    let part = |index: usize| Sequence(100).plus(index * LARGEST_PART);
    assert_eq!(connection.write(&[1; 9 * LARGEST_PART], 0, &mut |_| {}), 9 * LARGEST_PART);
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.data.len()));
    let mut hear = |acknowledged: usize, ranges: Ranges, now| {
        let options = Options { ranges, ..Options::default() };
        let heard = Segment { options, ..answer(part(acknowledged).0, Flags(Flags::ACK), 500) };
        connection.receive(&heard, now, &mut send);
    };
    let range = |start, end| Some((part(start), part(end)));
    hear(1, [None; 3], 1);
    hear(1, [range(2, 3), None, None], 2);
    hear(1, [range(2, 4), None, None], 3);
    hear(1, [range(6, 7), range(2, 4), None], 4);
    hear(1, [range(6, 8), range(2, 4), None], 5);
    hear(4, [range(6, 8), None, None], 6);
    let again: Vec<_> = [1, 4, 5].map(|index| (part(index), LARGEST_PART)).into();
    assert_eq!(sent, again);
}

#[test]
fn a_loss_is_noticed_after_gigabytes_without_one() {
    let mut connection = open_with_ranges();
    let mut acknowledged = Sequence(100);
    let round = [1; 10 * LARGEST_PART];
    for _ in 0..(3_u64 << 30) / round.len() as u64 {
        let written = connection.write(&round, 0, &mut |_| {});
        acknowledged = acknowledged.plus(written);
        connection.receive(&answer(acknowledged.0, Flags(Flags::ACK), 5000), 0, &mut |_| {});
    }
    let mut sent = Vec::new();
    connection.write(&round, 0, &mut |_| {});
    for _ in 0..3 {
        let heard = answer(acknowledged.0, Flags(Flags::ACK), 5000);
        connection.receive(&heard, 0, &mut |segment| sent.push((segment.sequence, segment.data.len())));
    }
    assert_eq!(sent.last(), Some(&(acknowledged, LARGEST_PART)));
}

#[test]
fn a_peer_hears_what_arrived_behind_a_gap_and_the_newest_first() {
    let (mut connection, mut sent) = (open_with_ranges(), Vec::new());
    let mut arrive = |start: u32, len: usize| {
        let data = &[5; 100][..len];
        let segment = Segment { sequence: Sequence(500 + start), data, ..answer(100, Flags(Flags::ACK), 500) };
        connection
            .receive(&segment, 1, &mut |segment| sent.push((segment.acknowledged.0 - 500, segment.options.ranges)));
    };
    [100, 200, 400, 600, 800, 0].into_iter().for_each(|start| arrive(start, 100));
    let range = |start: u32, end: u32| Some((Sequence(500 + start), Sequence(500 + end)));
    let answers = [
        (0, [range(100, 200), None, None]),
        (0, [range(100, 300), None, None]),
        (0, [range(400, 500), range(100, 300), None]),
        (0, [range(600, 700), range(100, 300), range(400, 500)]),
        (0, [range(800, 900), range(100, 300), range(400, 500)]),
        (300, [range(800, 900), range(400, 500), range(600, 700)]),
    ];
    assert_eq!(sent, answers);
}

#[test]
fn a_few_segments_that_arrive_together_get_one_answer() {
    let (mut connection, mut sent) = (open_with_ranges(), Vec::new());
    for start in 0..6 {
        let segment = answer(100, Flags(Flags::ACK), 500);
        let segment = Segment { sequence: segment.sequence.plus(start * 100), data: &[5; 100], ..segment };
        connection.receive(&segment, 1, &mut |segment| sent.push(segment.acknowledged));
    }
    connection.tick(1, &mut |segment| sent.push(segment.acknowledged));
    connection.tick(2, &mut |segment| sent.push(segment.acknowledged));
    assert_eq!(sent, [Sequence(900), Sequence(1100)]);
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
    let filled = connection.receiver.window() - LEFT;
    let data = std::vec![7; filled];
    let mut start = 0;
    for part in data.chunks(1440) {
        let segment = Segment { data: part, ..answer(100, Flags(Flags::ACK), 4000) };
        connection.receive(&Segment { sequence: segment.sequence.plus(start), ..segment }, 0, &mut |_| {});
        start += part.len();
    }
    assert_eq!(connection.receiver.window(), LEFT);
    let mut room = std::vec![0; filled];
    assert_eq!(connection.read(&mut room, &mut |segment| sent.push(segment.window)), Read::Data(filled));
    assert_eq!(sent, [connection.receiver.window() as u16]);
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
    let mut connection = Connection::ask([1, 2], Sequence(99), Rules::default(), 0, &mut |_| {});
    (0..10_000).for_each(|now| connection.tick(now, &mut |_| asked += 1));
    assert_eq!((connection.end(), asked), (Some(End::TimedOut), HANDSHAKES));

    let mut connection = Connection::ask([1, 2], Sequence(99), Rules::default(), 0, &mut |_| {});
    connection.receive(&answer(7, Flags(Flags::RST | Flags::ACK), 0), 0, &mut |_| {});
    assert!(connection.is_asking());
    connection.receive(&answer(100, Flags(Flags::RST | Flags::ACK), 0), 0, &mut |_| {});
    assert_eq!(connection.end(), Some(End::Refused));

    let (mut connection, _) = open();
    connection.write(&[1; 10], 0, &mut |_| {});
    (0..60_000).for_each(|now| connection.tick(now, &mut |_| {}));
    assert_eq!(connection.end(), Some(End::TimedOut));
}

#[test]
fn who_talks_to_no_connection_hears_it_and_believes_it() {
    let mut asked = Vec::new();
    let mut connection =
        Connection::ask([1, 2], Sequence(99), Rules::default(), 0, &mut |segment| asked.extend(refusal_of(segment)));
    connection.receive(&asked[0], 0, &mut |_| {});
    assert_eq!(connection.end(), Some(End::Refused));

    let (mut connection, _) = open();
    let mut answers = Vec::new();
    connection.write(&[1; 10], 0, &mut |segment| answers.extend(refusal_of(segment)));
    assert_eq!(refusal_of(&answers[0]), None, "two that know of no connection would never stop");
    connection.receive(&answers[0], 0, &mut |_| {});
    assert_eq!(connection.end(), Some(End::Reset));
}

fn data(sequence: u32) -> Segment<'static> {
    Segment { sequence: Sequence(sequence), data: b"data", ..answer(100, Flags(Flags::ACK), 4000) }
}

#[test]
fn who_closes_without_having_read_everything_resets() {
    const RESET: Flags = Flags(Flags::RST | Flags::ACK);
    let (mut connection, mut sent) = open();
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.flags, segment.data.len()));
    connection.receive(&data(500), 0, &mut |_| {});
    connection.close(Close::AfterSending, 0, &mut send);
    assert_eq!((connection.end(), &sent[..]), (Some(End::Finished), &[(Sequence(100), RESET, 0)][..]));

    let (mut connection, mut sent) = open();
    let mut send = |segment: &Segment| sent.push((segment.sequence, segment.flags, segment.data.len()));
    connection.receive(&data(500), 0, &mut |_| {});
    connection.read(&mut [0; 9], &mut |_| {});
    connection.close(Close::AfterSending, 0, &mut send);
    connection.receive(&data(500), 0, &mut |_| {});
    assert_eq!(connection.end(), None);
    connection.receive(&data(504), 0, &mut send);
    assert_eq!(sent.iter().map(|(_, flags, _)| *flags).collect::<Vec<_>>(), [Flags(Flags::FIN | Flags::ACK), RESET]);

    let (mut connection, mut sent) = open();
    connection.write(&[1; 9000], 0, &mut |_| {});
    connection.close(Close::AtOnce, 0, &mut |segment| sent.push((segment.sequence, segment.flags, segment.data.len())));
    assert_eq!((connection.end(), &sent[..]), (Some(End::Finished), &[(Sequence(4100), RESET, 0)][..]));
}

#[test]
fn a_reset_is_told_once_unless_the_peer_was_done() {
    let reset = |sequence| Segment { sequence: Sequence(sequence), ..answer(100, Flags(Flags::RST), 0) };
    let (mut connection, _) = open();
    connection.receive(&data(500), 0, &mut |_| {});
    connection.receive(&reset(504), 0, &mut |_| {});
    assert!(connection.has_untold_failure() && connection.read(&mut [0; 9], &mut |_| {}) == Read::Data(4));
    assert_eq!([connection.take_failure(), connection.take_failure()], [Some(End::Reset), None]);

    let (mut connection, _) = open();
    connection.receive(&answer(100, Flags(Flags::FIN | Flags::ACK), 4000), 0, &mut |_| {});
    connection.receive(&reset(501), 0, &mut |_| {});
    assert_eq!((connection.end(), connection.take_failure()), (Some(End::Reset), None));
}

#[test]
fn a_connection_keeps_no_more_than_it_is_told_to() {
    const SMALL: Rooms = Rooms { to_send: Some(3000), to_receive: Some(4096) };
    let (mut connection, mut sent) = (open().0, Vec::new());
    connection.limit(SMALL);
    assert_eq!(connection.write(&[1; 9000], 0, &mut |segment| sent.push(segment.data.len())), 3000);
    assert_eq!((connection.room_to_write(), sent), (0, std::vec![LARGEST_PART, LARGEST_PART, 200]));
    let promised = connection.receiver.window();
    connection.receive(&data(500), 0, &mut |_| {});
    assert_eq!(connection.receiver.window(), promised - 4);
    connection.read(&mut [0; 9], &mut |_| {});
    assert_eq!(connection.receiver.window(), promised - 4);
}

fn lens_sent(run: impl FnOnce(&mut dyn FnMut(&Segment))) -> Vec<usize> {
    let mut lens = Vec::new();
    run(&mut |segment| lens.push(segment.data.len()));
    lens
}

fn open_to(largest_segment: Option<u16>, rules: Rules) -> Connection {
    let mut offered = None;
    let mut connection = Connection::ask([1, 2], Sequence(99), rules, 0, &mut |segment| {
        offered = segment.options.largest_segment;
    });
    assert_eq!(offered, Some(rules.largest_segment.unwrap_or(LARGEST_SEGMENT)));
    let options = Options { largest_segment, ..Options::default() };
    let answer = Segment { options, ..answer(100, Flags(Flags::SYN | Flags::ACK), 60_000) };
    connection.receive(&answer, 0, &mut |_| {});
    connection
}

#[test]
fn segments_are_as_small_as_the_peer_or_the_program_wants() {
    let small = Rules { largest_segment: Some(300), ..Rules::default() };
    for (offered, rules, len) in
        [(Some(1000), Rules::default(), 1000), (None, Rules::default(), 536), (Some(1000), small, 300)]
    {
        let mut connection = open_to(offered, rules);
        let sent = lens_sent(|mut send| _ = connection.write(&[1; 2100], 0, &mut send));
        assert_eq!((sent.iter().sum(), sent[0], connection.largest_segment()), (2100, len, len as u16));
    }
}

#[test]
fn a_rest_waits_for_more_when_the_program_wants_it() {
    let corked = Rules { waits_for_whole_segments: true, ..Rules::default() };
    let mut connection = open_to(Some(1000), corked);
    let mut write = |len: usize, now| lens_sent(|mut send| _ = connection.write(&[1; 1000][..len], now, &mut send));
    assert_eq!([write(600, 1), write(600, 2)], [std::vec![], std::vec![1000]]);
    let tick = |connection: &mut Connection, now| lens_sent(|mut send| connection.tick(now, &mut send));
    assert_eq!([tick(&mut connection, 201), tick(&mut connection, 202)], [std::vec![], std::vec![200]]);
    connection.write(&[1; 50], 300, &mut |_| {});
    let sent = lens_sent(|mut send| connection.obey(Rules::default(), 301, &mut send));
    assert_eq!(sent, [50]);
    connection.obey(corked, 302, &mut |_| {});
    connection.write(&[1; 60], 303, &mut |_| {});
    assert_eq!(lens_sent(|mut send| connection.close_after_sending(304, &mut send)), [60, 0]);
}

#[test]
fn a_quiet_peer_is_asked_whether_it_is_there() {
    let questions = Some(Questions { after_ms: 5000, every_ms: 1000, most: 2 });
    let mut connection = open_to(Some(1000), Rules { questions, ..Rules::default() });
    let mut asked = Vec::new();
    let mut tick = |connection: &mut Connection, now| {
        connection.tick(now, &mut |segment| asked.push((now, segment.sequence, segment.flags)));
    };
    tick(&mut connection, 4999);
    tick(&mut connection, 5000);
    connection.receive(&answer(100, Flags(Flags::ACK), 4000), 5500, &mut |_| {});
    for now in [10_499, 10_500, 11_499, 11_500, 12_499, 12_500] {
        assert_eq!(connection.end(), None);
        tick(&mut connection, now);
    }
    let question = |now| (now, Sequence(99), Flags(Flags::ACK));
    let last = (12_500, Sequence(100), Flags(Flags::RST | Flags::ACK));
    assert_eq!(asked, [question(5000), question(10_500), question(11_500), last]);
    assert_eq!((connection.end(), connection.take_failure()), (Some(End::TimedOut), Some(End::TimedOut)));

    let (mut peer, mut answers) = (open_to(Some(1000), Rules::default()), 0);
    let ask = Segment { sequence: Sequence(499), ..answer(100, Flags(Flags::ACK), 4000) };
    peer.receive(&ask, 9, &mut |segment| answers += usize::from(segment.acknowledged == Sequence(500)));
    assert_eq!(answers, 1);
}

#[test]
fn a_program_says_how_long_data_may_stay_unanswered() {
    let mut connection = open_to(Some(1000), Rules { longest_without_answer_ms: Some(700), ..Rules::default() });
    connection.tick(5000, &mut |_| {});
    connection.write(&[1; 10], 5000, &mut |_| {});
    connection.tick(5699, &mut |_| {});
    assert_eq!(connection.end(), None);
    connection.tick(5700, &mut |_| {});
    assert_eq!(connection.end(), Some(End::TimedOut));
}

#[test]
fn a_path_for_smaller_packets_gets_them_at_once() {
    let mut connection = open_to(Some(1460), Rules::default());
    assert_eq!(lens_sent(|mut send| _ = connection.write(&[1; 2000], 0, &mut send)), [1400, 600]);
    assert_eq!(lens_sent(|mut send| connection.use_path(1240, 1, &mut send)), [1200, 800]);
    assert_eq!(lens_sent(|mut send| connection.use_path(1300, 2, &mut send)), [0; 0], "larger ones do not matter");
    connection.use_path(68, 3, &mut |_| {});
    assert_eq!(connection.largest_segment(), 512, "nobody can bring a connection to a stop with that");
}
