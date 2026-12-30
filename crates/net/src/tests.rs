extern crate std;

use std::format;
use std::string::String;
use std::vec::Vec;

use testkit::{Fold, Recording, Rng};

use crate::filter::{Direction, Filter, Packet};
use crate::tcp::{Flags, LARGEST_SEGMENT, Options, Ranges, Segment, Sequence};
use crate::wire::{Arp, Content, Frame, Marks, Received, Route, Undelivered, Why, parse};
use crate::{Address, Mac, dhcp, dns, put};

const OWN_MAC: Mac = [2, 0, 0, 0, 0, 1];
const OWN: Address = Address([10, 0, 2, 15]);
const NAME_SERVER: Address = Address([10, 0, 2, 3]);

fn any(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.byte()).collect()
}

fn any_mac(rng: &mut Rng) -> Mac {
    core::array::from_fn(|_| rng.byte())
}

fn any_address(rng: &mut Rng) -> Address {
    Address(core::array::from_fn(|_| rng.byte()))
}

fn build(rng: &mut Rng, fold: &mut Fold, udp_number: &mut u16, bytes: &mut [u8]) {
    let (mac, to) = (any_mac(rng), any_address(rng));
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: OWN, mac, to };
    let (from_port, to_port) = (rng.next_u64() as u16, rng.next_u64() as u16);
    let (sequence, acknowledged) = (rng.next_u64() as u32, rng.next_u64() as u32);
    let len = rng.below(1400);
    bytes[..64].copy_from_slice(&any(rng, 64));
    let (flags, number) = (Flags(rng.byte() & 31), rng.next_u64() as u16);
    let data = |rng: &mut Rng| if rng.below(4) != 0 { &bytes[..len] } else { &[] };
    let (sequence_number, acknowledged_number) = (Sequence(sequence), Sequence(acknowledged));
    let segment = Segment {
        from_port,
        to_port,
        sequence: sequence_number,
        acknowledged: acknowledged_number,
        flags,
        window: 32_768,
        options: Options { largest_segment: Some(LARGEST_SEGMENT), ..Options::default() },
        data: data(rng),
    };
    fold.bytes(Frame::tcp(&route, number, &segment).bytes());
    *udp_number += 1;
    fold.bytes(Frame::udp(&route, *udp_number, from_port, to_port, data(rng)).unwrap().bytes());
    fold.bytes(Frame::echo(&route, 0x1234, from_port).bytes());
    let request = Arp { is_request: true, from_mac: mac, from: to, to: OWN };
    fold.bytes(Frame::answer(OWN_MAC, OWN, &request).bytes());
    fold.number(1);
    fold.bytes(Frame::ask_for(OWN_MAC, OWN, to).bytes());

    let everyone =
        Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: Address::NONE, mac: [0xFF; 6], to: Address::EVERYONE };
    let server = Address([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let offer = dhcp::Lease {
        kind: dhcp::Kind::Offer,
        address: to,
        server: Some(server),
        mask: None,
        router: None,
        name_server: None,
        seconds: None,
    };
    for question in [dhcp::Question::Address { before: None }, dhcp::Question::Offered(&offer)] {
        let mut message = [0; dhcp::LARGEST_MESSAGE];
        let len = dhcp::write_message(&mut message, OWN_MAC, sequence, question);
        let frame = Frame::udp(&everyone, 0, dhcp::CLIENT_PORT, dhcp::SERVER_PORT, &message[..len]).unwrap();
        fold.bytes(frame.bytes());
    }
}

fn read_name(rng: &mut Rng, fold: &mut Fold, port: &mut u16) {
    const HOSTS: [&[u8]; 4] = [b"example.com", b"a.b.c.example", b"x", b"ends.with.a.dot."];
    const ID: u16 = 0x2A2A;
    let records = rng.below(6);
    let mut message =
        [&[0x2A, 0x2A, 0x81, 0, 0, 0, 0, records as u8, 0, 0, 0, 0][..], b"\x07example\x03com\0\0\x01\0\x01"].concat();
    for _ in 0..records {
        message.extend(if rng.below(2) != 0 { &[0xC0, 12][..] } else { b"\x03www\0" });
        let kind = [1, 5, 28, 1][rng.below(4)];
        let size = if kind == 1 && rng.below(4) != 0 { 4 } else { rng.below(40) };
        message.extend([0, kind, 0, 0, 0, 0, 0, 0, 0, size as u8]);
        message.extend(any(rng, size));
    }
    if rng.below(3) == 0 {
        message.truncate(12 + rng.below(message.len() as u32 - 11));
    }
    let host = HOSTS[rng.below(4)];
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: OWN, mac: any_mac(rng), to: NAME_SERVER };
    *port += 1;
    let mut query = [0; dns::LARGEST_QUERY];
    let len = dns::write_query(&mut query, ID, host).unwrap();
    fold.bytes(Frame::udp(&route, 0x42, 5353 + *port % 256, 53, &query[..len]).unwrap().bytes());
    let answer = dns::read_answer(&message, ID);
    let address = if let dns::Answer::Address(address) = answer { Some(address) } else { None };
    fold.number(if address.is_some() { 0 } else { -1 });
    fold.bytes(&address.unwrap_or_default().0);
}

fn read_lease(rng: &mut Rng, fold: &mut Fold) {
    let transaction = rng.next_u64() as u32;
    let mut message = std::vec![0; 240];
    message[0] = if rng.below(10) != 0 { 2 } else { 1 };
    put(&mut message, 4, &if rng.below(10) != 0 { transaction } else { 7 }.to_be_bytes());
    put(&mut message, 16, &any(rng, 4));
    put(&mut message, 236, &[0x63, 0x82, 0x53, 0x63]);
    message.extend([53, 1, [2, 5, 6][rng.below(3)]]);
    for _ in 0..rng.below(8) {
        let kind = [1, 3, 6, 54, 0, 12, 51][rng.below(7)];
        let size = match kind {
            12 => rng.below(12),
            _ if rng.below(5) != 0 => 4,
            _ => rng.below(9),
        };
        message.push(kind);
        if kind != 0 {
            message.push(size as u8);
            message.extend(any(rng, size));
        }
    }
    if rng.below(3) != 0 {
        message.push(255);
    } else {
        message.truncate(message.len() - rng.below(4));
    }
    let Some(lease) = dhcp::read_message(&message, transaction) else { return fold.number(0) };
    fold.number(lease.kind as u8);
    fold.bytes(&lease.address.0);
    for address in [lease.server, lease.mask, lease.router, lease.name_server] {
        fold.bytes(&address.unwrap_or_default().0);
    }
}

fn filter(rng: &mut Rng, fold: &mut Fold, filter: &mut Filter) {
    if rng.below(12) == 0 {
        filter.control(b"flush");
    }
    let action = ["drop", "allow", "drop", "refuse"][rng.below(4)];
    let direction = ["in", "out", "both"][rng.below(3)];
    let protocol = ["tcp", "udp", "icmp", "any"][rng.below(4)];
    let port = ["", " 80", " 53", " 70000", " 443 "][rng.below(5)];
    filter.control(format!("{action} {direction} {protocol}{port}").as_bytes());
    for _ in 0..8 {
        let mut frame = [0; 60];
        frame[12] = 8;
        frame[14] = 0x45 + rng.below(2) as u8;
        frame[23] = [1, 6, 17, 50][rng.below(4)];
        frame[14 + usize::from(frame[14] & 15) * 4 + 3] = [80, 53, 7][rng.below(3)];
        let direction = if rng.below(2) == 0 { Direction::In } else { Direction::Out };
        let len = 14 + rng.below(47);
        fold.number(Packet::of(&frame[..len]).is_none_or(|packet| filter.allows(direction, &packet)));
    }
    let mut text = String::new();
    filter.print(&mut text).unwrap();
    fold.bytes(text.as_bytes());
}

#[test]
fn packets_are_the_same_as_from_the_c() {
    let mut recording = Recording::open("packets");
    let mut rng = Rng::new(45);
    let (mut udp_number, mut port, mut bytes, mut rules) = (0, 5353, std::vec![0; 1500], Filter::new());
    for part in ["build", "name", "lease", "filter"] {
        let mut fold = Fold::default();
        for round in 0..400 {
            match part {
                "build" => build(&mut rng, &mut fold, &mut udp_number, &mut bytes),
                "name" => read_name(&mut rng, &mut fold, &mut port),
                "lease" => read_lease(&mut rng, &mut fold),
                _ => filter(&mut rng, &mut fold, &mut rules),
            }
            if round % 40 == 39 {
                recording.check_fold(&format!("{part} {round}"), &mut fold);
            }
        }
    }
    recording.finish();
}

fn any_options(rng: &mut Rng, flags: Flags, is_empty: bool) -> Options {
    let mut range = || (Sequence(rng.next_u64() as u32), Sequence(rng.next_u64() as u32));
    let mut ranges = Ranges::default();
    let all = [range(), range(), range()];
    let count = rng.below(4);
    ranges.iter_mut().zip(all).take(count).for_each(|(to, range)| *to = Some(range));
    if !flags.has(Flags::SYN) || !is_empty {
        return Options { ranges, ..Options::default() };
    }
    Options {
        largest_segment: Some(LARGEST_SEGMENT),
        window_shift: (rng.below(2) == 0).then(|| rng.byte()),
        takes_ranges: rng.below(2) == 0,
        ..Options::default()
    }
}

#[test]
fn options_that_make_no_sense_are_passed_over() {
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: OWN, mac: [2; 6], to: Address([10, 0, 2, 2]) };
    let read = |options: &[u8; 8]| {
        let window_shift = Some(1);
        let options_there = Options { window_shift, largest_segment: Some(LARGEST_SEGMENT), ..Options::default() };
        let numbers = (Sequence(0), Sequence(0));
        let segment = Segment {
            from_port: 1,
            to_port: 2,
            sequence: numbers.0,
            acknowledged: numbers.1,
            flags: Flags(Flags::SYN),
            window: 0,
            options: options_there,
            data: &[],
        };
        let mut frame = Frame::tcp(&route, 7, &segment).bytes().to_vec();
        frame[54..62].copy_from_slice(options);
        frame[50..52].fill(0);
        let sum = crate::wire::checksum_with_ends(route.own, route.to, 6, &frame[34..]);
        frame[50..52].copy_from_slice(&sum.to_be_bytes());
        let Some(Received::Ip(packet)) = parse(&frame) else { panic!("{options:?} was not read") };
        let Content::Tcp(segment) = packet.content else { panic!("{options:?} is no segment") };
        segment.options
    };
    let shift = |shift| Options { window_shift: Some(shift), ..Options::default() };
    assert_eq!(read(&[1, 1, 1, 3, 3, 7, 0, 0]), shift(7));
    assert_eq!(read(&[8, 4, 9, 9, 1, 3, 3, 5]), shift(5));
    for wrong in
        [[3, 0, 3, 3, 7, 0, 0, 0], [3, 1, 3, 3, 7, 0, 0, 0], [8, 9, 3, 3, 7, 0, 0, 0], [0, 3, 3, 7, 0, 0, 0, 0]]
    {
        assert_eq!(read(&wrong), Options::default());
    }
    assert_eq!(read(&[3, 4, 7, 7, 5, 4, 1, 1]), Options::default());
    let largest = Options { largest_segment: Some(1360), ..Options::default() };
    assert_eq!(read(&[1, 1, 2, 4, 5, 80, 0, 0]), largest);
}

#[test]
fn a_frame_reads_as_it_was_built_and_damage_is_noticed() {
    let mut rng = Rng::new(46);
    for _ in 0..20_000 {
        let route = Route {
            marks: Marks::USUAL,
            own_mac: OWN_MAC,
            own: OWN,
            mac: any_mac(&mut rng),
            to: any_address(&mut rng),
        };
        let len = rng.below(200);
        let data = any(&mut rng, len);
        let flags = Flags(rng.byte() & 31);
        let segment = Segment {
            from_port: rng.next_u64() as u16,
            to_port: rng.next_u64() as u16,
            sequence: Sequence(rng.next_u64() as u32),
            acknowledged: Sequence(rng.next_u64() as u32),
            flags,
            window: rng.next_u64() as u16,
            options: any_options(&mut rng, flags, data.is_empty()),
            data: &data,
        };
        let mut frame = Frame::tcp(&route, 7, &segment).bytes().to_vec();
        let Some(Received::Ip(packet)) = parse(&frame) else { panic!("{segment:?} was not read") };
        assert_eq!((packet.from, packet.to, packet.content), (OWN, route.to, Content::Tcp(segment)));
        let at = 14 + rng.below(frame.len() as u32 - 14);
        frame[at] ^= 1 << rng.below(8);
        assert_eq!(parse(&frame), None);
        let len = rng.below(100);
        parse(&any(&mut rng, len));
    }
}

#[test]
fn an_echo_comes_back_with_its_data() {
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: OWN, mac: [2; 6], to: Address([10, 0, 2, 2]) };
    let sent = [&[0x12, 0x34, 0, 7][..], &[0xAB; 56]].concat();
    let mut request = Frame::echo_reply(&route, &sent).unwrap().bytes().to_vec();
    request[34] = 8;
    let sum = u16::from_be_bytes([request[36], request[37]]).checked_sub(0x0800).unwrap();
    request[36..38].copy_from_slice(&sum.to_be_bytes());
    let Some(Received::Ip(packet)) = parse(&request) else { panic!("the request was not read") };
    assert_eq!(packet.content, Content::EchoRequest { sent: &sent });
    let reply = Frame::echo_reply(&route, &sent).unwrap();
    let Some(Received::Ip(packet)) = parse(reply.bytes()) else { panic!("the reply was not read") };
    let Content::EchoReply { id, sequence, message } = packet.content else { panic!("no reply") };
    assert_eq!((packet.to, id, sequence, &message[4..]), (route.to, 0x1234, 7, &sent[..]));
    assert!(Frame::echo_reply(&route, &[0; 1477]).is_none());
}

#[test]
fn a_question_goes_out_with_the_number_of_this_side() {
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: OWN, mac: [2; 6], to: Address([10, 0, 2, 2]) };
    let question = [&[8, 0, 0xFF, 0xFF, 0x12, 0x34, 0, 7][..], &[0xAB; 57]].concat();
    let frame = Frame::echo_with(&route, 0x5678, &question).unwrap();
    let Some(Received::Ip(packet)) = parse(frame.bytes()) else { panic!("the question was not read") };
    let sent = [&[0x56, 0x78, 0, 7][..], &[0xAB; 57]].concat();
    assert_eq!((packet.to, packet.content), (route.to, Content::EchoRequest { sent: &sent }));
    for wrong in [&question[..7], &[0; 64], &[8, 1, 0, 0, 0, 0, 0, 0], &[8; 1481]] {
        assert!(Frame::echo_with(&route, 1, wrong).is_none());
    }
}

#[test]
fn addresses_are_read_from_text() {
    assert_eq!(Address::parse(b"192.0.2.255"), Some(Address([192, 0, 2, 255])));
    for wrong in [&b"192.0.2"[..], b"192.0.2.256", b"192.0.2.1.", b"192.0..1", b"a.0.2.1", b"", b"192.0.2.1.5"] {
        assert_eq!(Address::parse(wrong), None);
    }
}

#[test]
fn an_address_is_renewed_and_not_asked_for_again() {
    const OPTIONS: usize = 240;
    let mut message = [0; dhcp::LARGEST_MESSAGE];
    let mut write = |question| {
        let len = dhcp::write_message(&mut message, OWN_MAC, 7, question);
        (Address([message[12], message[13], message[14], message[15]]), message[OPTIONS..len].to_vec())
    };
    let (own, options) = write(dhcp::Question::MayKeep(OWN));
    assert_eq!((own, &options[..3]), (OWN, &[53, 1, 3][..]), "a request in its own name");
    assert!(![50, 54].contains(&options[3]), "...without the address or a server among the options");
    let (own, options) = write(dhcp::Question::Address { before: Some(OWN) });
    let wish = [&[53, 1, 1, 50, 4][..], &OWN.0].concat();
    assert_eq!((own, &options[..9]), (Address::NONE, &wish[..]), "after a restart it is a wish");
}

#[test]
fn a_message_to_a_port_without_a_program_comes_back() {
    let (here, there) = (Address([10, 0, 2, 2]), OWN);
    let route = Route { marks: Marks::USUAL, own_mac: OWN_MAC, own: here, mac: [2; 6], to: there };
    let sent = Frame::udp(&route, 7, 4000, 5000, b"is anybody there").unwrap();
    let Some(Received::Ip(packet)) = parse(sent.bytes()) else { panic!("not read") };
    assert_eq!(packet.start.len(), 28);
    let back = Route { own: there, to: here, ..route };
    let answer = Frame::nobody_at_port(&back, packet.start).unwrap();
    let Some(Received::Ip(answer)) = parse(answer.bytes()) else { panic!("not read") };
    let lost = Undelivered { why: Why::NobodyAtPort, protocol: 17, from: (here, 4000), to: (there, 5000) };
    assert_eq!(answer.content, Content::Undelivered(lost));
    let mut cut = Frame::nobody_at_port(&back, &packet.start[..21]).unwrap().bytes().to_vec();
    let Some(Received::Ip(answer)) = parse(&cut) else { panic!("not read") };
    assert_eq!(answer.content, Content::Other);
    cut[40] ^= 1;
    assert_eq!(parse(&cut), None, "its sum is wrong");
}
