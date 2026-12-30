pub mod check;
pub mod clock;
pub mod console;
pub mod datagrams;
pub mod files;
pub mod filter;
pub mod http;
pub mod lease;
pub mod names;
mod neighbours;
mod ports;
pub mod programs;
pub mod secure;
pub mod server;
pub mod sockets;
pub mod stream;
#[cfg(test)]
mod tests;
pub mod transfer;
pub mod websocket;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use net::netlink::Link;
use net::parts::Parts;
use net::tcp::{Connection, Flags, Options, Rooms, Rules, Segment, Sequence, refusal_of};
use net::wire::{
    Arp, Content, Frame, IS_TCP, IS_UDP, Marks, Packet, Received, Route, Undelivered, Why, message_of, parse,
};
use net::{Address, Mac, dhcp};

use crate::descriptors::polling::Again;
use crate::lock::{Lock, TaskLock, with_interrupts};
use crate::processes::Process;
use crate::task::Task;
use crate::timer::Deadline;
use crate::wait::{Waiters, is_interrupted};
use crate::{cards, log, random, task, timer};
use datagrams::{Datagram, Line};
use neighbours::Neighbours;
use ports::Ports;
use stream::Wishes;
#[cfg(not(test))]
use task::sleep_until_woken;
#[cfg(test)]
use tests::sleep_until_woken;

const LARGEST_RECEIVED: usize = 1600;
const FRAMES_AT_ONCE: usize = 64;
const MOST_LOOPING: usize = 1024;
const MOST_ECHOES: usize = 16;
const MOST_REQUESTS: usize = 64;
pub const MOST_NOT_ACCEPTED: usize = 512;
const MOST_CONNECTIONS: usize = 4096;
const MOST_LINGERING: usize = 128;
const REQUEST_MS: u64 = 2000;
const ABANDONED_MS: u64 = 30_000;
/// Also the longest time that an answer is owed when nobody looks at the network.
const SERVICE_MS: u64 = 40;

pub type Place = (Address, u16);

#[derive(Clone, Copy)]
struct Settings {
    own: Address,
    gateway: Address,
    mask: Address,
    name_server: Address,
    is_leased: bool,
}

struct Wire {
    settings: Settings,
    neighbours: Neighbours,
    number: u16,
    looping: VecDeque<Vec<u8>>,
}

/// What a peer is promised once cannot be taken back, and only the program that accepts says how much it wants to keep.
const UNTIL_ACCEPTED: Rooms = Rooms { to_send: None, to_receive: Some(64 << 10) };

struct Entry {
    id: u32,
    route: Route,
    own_port: u16,
    port: u16,
    connection: Connection,
    ends_at: Option<u64>,
    is_closed: bool,
    is_accepted: bool,
}

impl Entry {
    fn waits_on(&self, server: Place) -> bool {
        self.is_for(server) && !self.connection.is_answering()
    }

    fn is_for(&self, server: Place) -> bool {
        !self.is_accepted && takes_in(server, (self.route.own, self.own_port))
    }
}

struct Request {
    route: Route,
    own_port: u16,
    port: u16,
    sequence: Sequence,
    window: u16,
    options: Options,
    at: u64,
}

impl Request {
    fn is_for(&self, server: Place, now: u64) -> bool {
        takes_in(server, (self.route.own, self.own_port)) && now - self.at < REQUEST_MS
    }
}

struct Listener {
    place: Place,
    wishes: Wishes,
}

struct Network {
    wire: Wire,
    datagrams: VecDeque<Datagram>,
    ports: Ports,
    echoes: VecDeque<(Address, u16)>,
    listeners: Vec<Listener>,
    requests: VecDeque<Request>,
    connections: Vec<Entry>,
    last_id: u32,
    raw: VecDeque<Vec<u8>>,
    raw_until: u64,
    parts: Parts,
}

static NETWORK: TaskLock<Network> = TaskLock::new(Network {
    wire: Wire {
        settings: Settings {
            own: Address::NONE,
            gateway: Address::NONE,
            mask: Address::NONE,
            name_server: Address::NONE,
            is_leased: false,
        },
        neighbours: Neighbours::new(),
        number: 0,
        looping: VecDeque::new(),
    },
    datagrams: VecDeque::new(),
    ports: Ports::new(),
    echoes: VecDeque::new(),
    listeners: Vec::new(),
    requests: VecDeque::new(),
    connections: Vec::new(),
    last_id: 0,
    raw: VecDeque::new(),
    raw_until: 0,
    parts: Parts::new(),
});

static WAITING: Lock<Waiters> = Lock::new(Waiters::new());

fn takes_in((at, port): Place, (to, to_port): Place) -> bool {
    port == to_port && at.takes_in(to)
}

pub fn overlap(a: Place, b: Place) -> bool {
    takes_in(a, b) || takes_in(b, a)
}

fn copy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len()).ok()?;
    copy.extend_from_slice(bytes);
    Some(copy)
}

fn zeroed(len: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    bytes.resize(len, 0);
    Some(bytes)
}

fn push_newest<T>(queue: &mut VecDeque<T>, most: usize, item: T) {
    if queue.len() >= most {
        queue.pop_front();
    }
    if queue.try_reserve(1).is_ok() {
        queue.push_back(item);
    }
}

fn random_number() -> u32 {
    let mut bytes = [0; 4];
    random::fill(&mut bytes);
    u32::from_le_bytes(bytes)
}

impl Wire {
    fn next_hop(&self, to: Address) -> Address {
        let Settings { own, gateway, mask, .. } = self.settings;
        if to.is_in_the_net_of(own, mask) { to } else { gateway }
    }

    fn route_with(&self, to: Address, mac: Mac) -> Route {
        Route { marks: Marks::USUAL, own_mac: cards::address(), own: self.settings.own, mac, to }
    }

    fn route_inside(&self, to: Address) -> Option<Route> {
        let is_inside = to.is_loopback() || to == self.settings.own;
        is_inside.then(|| Route { own: to, ..self.route_with(to, cards::address()) })
    }

    fn send(&mut self, to: Address, frame: &Frame) {
        if self.route_inside(to).is_none() {
            cards::send(frame.bytes());
        } else if let Some(frame) = copy(frame.bytes()) {
            push_newest(&mut self.looping, MOST_LOOPING, frame);
        }
    }

    fn next_number(&mut self) -> u16 {
        self.number = self.number.wrapping_add(1);
        self.number
    }

    fn send_segment(&mut self, route: &Route, segment: &Segment) {
        let frame = Frame::tcp(route, self.next_number(), segment);
        self.send(route.to, &frame);
    }

    fn receive_arp(&mut self, arp: &Arp, now: u64) {
        let own = self.settings.own;
        self.neighbours.learn(arp, self.settings.gateway, now);
        if arp.is_request && arp.to == own {
            cards::send(Frame::answer(cards::address(), own, arp).bytes());
        }
    }

    /// Another machine can write any address into its packets, also those that only this one has.
    fn is_ours(&self, &Packet { from, to, ref content, .. }: &Packet, is_from_inside: bool) -> bool {
        let own = self.settings.own;
        let is_false = from.is_loopback() || to.is_loopback() || from == own && own != Address::NONE;
        let is_lease = matches!(content, Content::Udp { to_port: dhcp::CLIENT_PORT, .. });
        is_from_inside || !is_false && (to == own || is_lease)
    }
}

impl Network {
    fn receive(&mut self, frame: &[u8], is_from_inside: bool, now: u64) {
        if now >= self.raw_until {
            self.raw.clear();
        } else if let Some(frame) = copy(frame) {
            push_newest(&mut self.raw, MOST_LOOPING, frame);
        }
        match parse(frame) {
            Some(Received::Arp(arp)) => self.wire.receive_arp(&arp, now),
            Some(Received::Ip(packet)) if self.wire.is_ours(&packet, is_from_inside) => {
                self.receive_packet(&packet, now)
            }
            _ => {}
        }
    }

    fn receive_packet(&mut self, packet: &Packet, now: u64) {
        match packet.content {
            Content::EchoRequest { sent } => {
                let route = Route { own: packet.to, ..self.wire.route_with(packet.from, packet.from_mac) };
                if let Some(reply) = Frame::echo_reply(&route, sent) {
                    self.wire.send(packet.from, &reply);
                }
            }
            Content::EchoReply { id, sequence, message } => {
                push_newest(&mut self.echoes, MOST_ECHOES, (packet.from, sequence));
                self.keep_datagram(packet, 0, Line::Echo(id), message, now);
            }
            Content::Udp { from_port, to_port, data } => {
                if self.ports.has((packet.to, to_port), now) {
                    self.keep_datagram(packet, from_port, Line::Port(to_port), data, now);
                } else {
                    self.refuse_datagram(packet, now);
                }
            }
            Content::Undelivered(ref lost) => self.note_undelivered(lost, now),
            Content::Tcp(segment) => self.receive_segment(packet, &segment, now),
            Content::Part(part) => {
                let Some(whole) = self.parts.add(packet, &part, now) else { return };
                if let Some(content) = message_of(packet.from, packet.to, packet.protocol, &whole) {
                    self.receive_packet(&Packet { content, start: &[], ..*packet }, now);
                }
            }
            Content::Other => {}
        }
    }

    fn refuse_datagram(&mut self, packet: &Packet, now: u64) {
        let is_for_one = !packet.to.is_group() && packet.to != Address::EVERYONE;
        if !is_for_one || packet.start.is_empty() || !self.ports.may_refuse(now) {
            return;
        }
        let route = Route { own: packet.to, ..self.wire.route_with(packet.from, packet.from_mac) };
        if let Some(answer) = Frame::nobody_at_port(&route, packet.start) {
            self.wire.send(packet.from, &answer);
        }
    }

    fn note_undelivered(&mut self, lost: &Undelivered, now: u64) {
        let Self { wire, connections, .. } = self;
        let ((from, from_port), (to, to_port)) = (lost.from, lost.to);
        match (lost.protocol, lost.why) {
            (IS_UDP, Why::NobodyAtPort) => self.ports.note_refusal(from_port, lost.to, now),
            (IS_TCP, Why::TooLargeFor { mtu }) => {
                let ends = |entry: &&mut Entry| {
                    (entry.route.own, entry.own_port, entry.route.to, entry.port) == (from, from_port, to, to_port)
                };
                if let Some(Entry { route, connection, .. }) = connections.iter_mut().find(ends) {
                    connection.use_path(mtu, now, &mut |segment| wire.send_segment(route, segment));
                }
            }
            _ => {}
        }
    }

    fn receive_segment(&mut self, packet: &Packet, segment: &Segment, now: u64) {
        let Self { wire, listeners, connections, requests, .. } = self;
        let ends = (packet.from, segment.from_port, segment.to_port);
        if let Some(entry) = connections.iter_mut().find(|entry| (entry.route.to, entry.port, entry.own_port) == ends) {
            let Entry { route, connection, .. } = entry;
            connection.receive(segment, now, &mut |segment| wire.send_segment(route, segment));
            return;
        }
        let route = Route { own: packet.to, ..wire.route_with(packet.from, packet.from_mac) };
        let asks = segment.flags.asks_for_a_connection();
        let listener = listeners.iter().find(|listener| takes_in(listener.place, (packet.to, segment.to_port)));
        if asks && let Some(&Listener { wishes, .. }) = listener {
            self.answer_for_listener(Route { marks: wishes.marks, ..route }, wishes.rules, segment, now);
        } else if asks && server::is_expected_back(segment.to_port) {
            let is_known = |request: &Request| (request.route.to, request.port, request.own_port) == ends;
            requests.retain(|request| !is_known(request) && now - request.at < REQUEST_MS);
            let Segment { to_port: own_port, from_port: port, sequence, window, options, .. } = *segment;
            let request = Request { route, own_port, port, sequence, window, options, at: now };
            push_newest(requests, MOST_REQUESTS, request);
        } else if let Some(refusal) = refusal_of(segment) {
            wire.send_segment(&route, &refusal);
        }
    }

    fn work(&mut self, now: u64) -> bool {
        let mut has_news = false;
        let mut frame = [0; LARGEST_RECEIVED];
        for _ in 0..FRAMES_AT_ONCE {
            if let Some(frame) = self.wire.looping.pop_front() {
                self.receive(&frame, true, now);
            } else if let Some(len) = cards::receive(&mut frame) {
                self.receive(&frame[..len], false, now);
            } else {
                break;
            }
            has_news = true;
        }
        let Self { wire, connections, .. } = self;
        for Entry { route, connection, .. } in &mut *connections {
            connection.tick(now, &mut |segment| wire.send_segment(route, segment));
        }
        connections.retain(|entry| {
            let is_done = (entry.is_closed || !entry.is_accepted) && entry.connection.is_over();
            !is_done && entry.ends_at.is_none_or(|at| now < at)
        });
        has_news
    }

    /// What this machine sends to itself is there at once. Waiting for the next look at the network took a tick per round.
    fn deliver_inside(&mut self, now: u64) -> bool {
        const MOST_FRAMES: usize = 1024;
        let mut count = 0;
        while !self.wire.looping.is_empty() && count < MOST_FRAMES {
            while let Some(frame) = self.wire.looping.pop_front() {
                cards::count_inside(frame.len());
                self.receive(&frame, true, now);
                count += 1;
            }
            let Self { wire, connections, .. } = self;
            for Entry { route, connection, .. } in connections {
                connection.answer_if_owed(&mut |segment| wire.send_segment(route, segment));
            }
        }
        count > 0
    }

    fn add_connection(
        &mut self,
        route: Route,
        own_port: u16,
        port: u16,
        ends_at: Option<u64>,
        start: impl FnOnce(&mut dyn FnMut(&Segment)) -> Connection,
    ) -> Option<&mut Entry> {
        self.forget_oldest_that_lingers();
        if self.connections.len() >= MOST_CONNECTIONS || self.connections.try_reserve(1).is_err() {
            return None;
        }
        let connection = start(&mut |segment| self.wire.send_segment(&route, segment));
        self.last_id = self.last_id.wrapping_add(1).max(1);
        let (id, is_closed, is_accepted) = (self.last_id, false, true);
        self.connections.push(Entry { id, route, own_port, port, connection, ends_at, is_closed, is_accepted });
        self.connections.last_mut()
    }

    /// Each segment is compared with every connection, and a server with short ones leaves thousands of these behind.
    fn forget_oldest_that_lingers(&mut self) {
        let lingers = |entry: &&Entry| entry.is_closed && entry.connection.is_lingering();
        if self.connections.iter().filter(lingers).count() >= MOST_LINGERING
            && let Some(oldest) = self.connections.iter().position(|entry| lingers(&entry))
        {
            self.connections.remove(oldest);
        }
    }

    fn ask_for_connection(
        &mut self,
        route: Route,
        own_port: Option<u16>,
        port: u16,
        rules: Rules,
        now: u64,
    ) -> Option<u32> {
        const FIRST_PORT: u16 = 40_000;
        const PORTS: u16 = 0x4000;
        let is_used = |own_port: &u16| {
            self.listeners.iter().any(|listener| listener.place.1 == *own_port)
                || self.connections.iter().any(|entry| entry.own_port == *own_port)
        };
        let start = random_number() as u16 % PORTS;
        let free =
            || (0..PORTS).map(|step| FIRST_PORT + (start + step) % PORTS).find(|own| own != &port && !is_used(own));
        let own_port = own_port.or_else(free)?;
        let first = Sequence(random_number());
        // `Stream::keep` takes its end back. A task that is stopped before that never closes it.
        let entry = self.add_connection(route, own_port, port, Some(now + ABANDONED_MS), |mut send| {
            Connection::ask([own_port, port], first, rules, now, &mut send)
        });
        entry.map(|entry| entry.id)
    }

    /// A program can connect to its own server before it accepts, so the connection must not wait for that.
    fn answer_for_listener(&mut self, route: Route, rules: Rules, asked: &Segment, now: u64) {
        let (own_port, first) = (asked.to_port, Sequence(random_number()));
        let waiting = self.connections.iter().filter(|entry| !entry.is_accepted && entry.own_port == own_port);
        if waiting.count() >= MOST_NOT_ACCEPTED {
            return;
        }
        let answer = |mut send: &mut dyn FnMut(&Segment)| Connection::answer(asked, first, rules, now, &mut send);
        if let Some(entry) = self.add_connection(route, own_port, asked.from_port, None, answer) {
            entry.is_accepted = false;
            entry.connection.limit(UNTIL_ACCEPTED);
        }
    }

    fn accept(&mut self, server: Place, now: u64) -> Option<u32> {
        let Some(entry) = self.connections.iter_mut().find(|entry| entry.waits_on(server)) else {
            return self.answer_request(server, now);
        };
        entry.is_accepted = true;
        entry.connection.limit(Rooms::default());
        Some(entry.id)
    }

    fn answer_request(&mut self, server: Place, now: u64) -> Option<u32> {
        let place = self.requests.iter().position(|request| request.is_for(server, now))?;
        let Request { route, own_port, port: from_port, sequence, window, options, .. } =
            self.requests.remove(place)?;
        let (to_port, acknowledged, flags) = (own_port, Sequence(0), Flags(Flags::SYN));
        let asked = Segment { from_port, to_port, sequence, acknowledged, flags, window, options, data: &[] };
        let first = Sequence(random_number());
        let answer =
            |mut send: &mut dyn FnMut(&Segment)| Connection::answer(&asked, first, Rules::default(), now, &mut send);
        self.add_connection(route, own_port, from_port, None, answer).map(|entry| entry.id)
    }
}

pub fn wake_waiting() {
    WAITING.lock().wake();
}

fn join_waiting() {
    WAITING.lock().join();
}

pub fn hear(joins: bool) -> Again {
    const LOOK_AGAIN_MS: u64 = 2;
    WAITING.lock().hear(joins);
    if cards::have_interrupts() { Again::WhenWoken } else { Again::At(Deadline::after_ms(LOOK_AGAIN_MS)) }
}

fn with<T>(run: impl FnOnce(&mut Network, u64) -> T) -> T {
    with_interrupts(|| {
        let mut network = NETWORK.lock();
        let now = timer::ms();
        let mut has_news = network.work(now);
        let result = run(&mut network, now);
        has_news |= network.deliver_inside(now);
        drop(network);
        if has_news {
            wake_waiting();
        }
        result
    })
}

/// A signal can end a sleep here too, and forgetting its wake-up is safe: signals are looked for on the way back to
/// the program.
fn wait<T>(most_ms: u64, look: impl FnMut(&mut Network, u64) -> Option<T>) -> Option<T> {
    wait_unless(|| false, most_ms, look)
}

fn is_called_away() -> bool {
    Process::current().is_some_and(|process| process.is_linux() && is_interrupted())
}

fn wait_unless<T>(
    gives_up: impl Fn() -> bool,
    most_ms: u64,
    mut look: impl FnMut(&mut Network, u64) -> Option<T>,
) -> Option<T> {
    let end = Deadline::after_ms(most_ms);
    loop {
        join_waiting();
        let found = with(&mut look);
        let left_ms = end.left_ms();
        if found.is_some() || left_ms == 0 || gives_up() {
            WAITING.lock().leave();
            task::forget_wake();
            return found;
        }
        with_interrupts(|| sleep_until_woken(cards::poll_ms().min(left_ms)));
    }
}

pub fn forget(task: *mut Task) {
    WAITING.lock().forget(task);
}

/// In the format of Linux, where an address is a word in the byte order of the machine.
pub fn print_connections(out: &mut impl Write, is_of_6: bool) -> fmt::Result {
    const ESTABLISHED: u8 = 1;
    const ASKING: u8 = 2;
    const ENDING: u8 = 6;
    const LISTENING: u8 = 10;
    let connections: Vec<_> = with(|network, _| {
        let listeners = network.listeners.iter().map(|&Listener { place: server, .. }| {
            let nobody = if server.0.is_of_6() { Address::ANY_OF_BOTH } else { Address::NONE };
            (server, (nobody, 0), LISTENING, 0)
        });
        let entries = network.connections.iter();
        let connections = entries.map(|Entry { route, own_port, port, connection, .. }| {
            let state = match () {
                () if connection.is_asking() => ASKING,
                () if connection.end().is_some() => ENDING,
                () => ESTABLISHED,
            };
            ((route.own, *own_port), (route.to, *port), state, connection.unread())
        });
        listeners.chain(connections).collect()
    });
    let (width, there) = if is_of_6 { (37, "remote_address") } else { (13, "rem_address") };
    write!(out, "  sl  {:width$} {there:width$} st", "local_address")?;
    writeln!(out, " tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode")?;
    let shown = connections.into_iter().filter(|((own, _), ..)| own.is_of_6() == is_of_6);
    for (index, ((own, own_port), (to, port), state, unread)) in shown.enumerate() {
        write!(out, "{index:4}: ")?;
        for (address, port) in [(own, own_port), (to, port)] {
            let whole = address.to_6();
            let words = if is_of_6 { &whole[..] } else { &address.0[..] }.as_chunks().0;
            words.iter().try_for_each(|&word| write!(out, "{:08X}", u32::from_le_bytes(word)))?;
            write!(out, ":{port:04X} ")?;
        }
        writeln!(out, "{state:02X} 00000000:{unread:08X} 00:00000000 00000000     0        0 0")?;
    }
    Ok(())
}

pub fn print_routes(out: &mut impl Write) -> fmt::Result {
    const IS_UP: u32 = 1;
    const HAS_GATEWAY: u32 = 2;
    let (own, gateway, mask, is_leased) = settings(|own| (own.own, own.gateway, own.mask, own.is_leased));
    writeln!(out, "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT")?;
    let [own, gateway, mask] = [own, gateway, mask].map(|Address(bytes)| u32::from_le_bytes(bytes));
    let routes = [(0, gateway, IS_UP | HAS_GATEWAY, 0), (own & mask, 0, IS_UP, mask)];
    routes.into_iter().filter(|_| is_leased).try_for_each(|(to, gateway, flags, mask)| {
        writeln!(out, "eth0\t{to:08X}\t{gateway:08X}\t{flags:04X}\t0\t0\t0\t{mask:08X}\t0\t0\t0")
    })
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let (own, gateway, name_server) = settings(|settings| (settings.own, settings.gateway, settings.name_server));
    writeln!(out, "iface    ip {own}  mac {}", ShownMac(mac()))?;
    writeln!(out, "gateway  {gateway}    dns {name_server}\nroute    default via {gateway}\n")?;
    writeln!(out, "ARP cache (IP -> MAC):")?;
    with_interrupts(|| NETWORK.lock().wire.neighbours.clone()).print(out, timer::ms())?;
    writeln!(out, "\nDNS cache (host -> IP):")?;
    names::print(out, timer::ms())
}

pub struct ShownMac(pub Mac);

impl fmt::Display for ShownMac {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c, d, e, f] = self.0;
        write!(out, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
    }
}

pub fn addresses() -> (Address, Address, Address) {
    settings(|settings| (settings.own, settings.gateway, settings.name_server))
}

pub fn gateway() -> Option<Address> {
    settings(|settings| settings.is_leased.then_some(settings.gateway))
}

pub fn links() -> [Link; 2] {
    let (own, mask) = settings(|settings| (settings.own, settings.mask));
    let ([bytes_in, frames_in], [bytes_out, frames_out]) = cards::traffic();
    let has_card = cards::is_there();
    [
        Link {
            index: 1,
            name: "lo",
            is_loop: true,
            is_up: true,
            mtu: 65536,
            address: [0; 6],
            own: Address::THIS_COMPUTER,
            prefix: 8,
            bytes_and_frames_in_and_out: [0; 4],
        },
        Link {
            index: 2,
            name: "eth0",
            is_loop: false,
            is_up: has_card,
            mtu: 1500,
            address: cards::address(),
            own,
            prefix: u32::from_be_bytes(mask.0).count_ones() as u8,
            bytes_and_frames_in_and_out: [bytes_in, frames_in, bytes_out, frames_out],
        },
    ]
}

pub fn mask() -> net::Address {
    settings(|settings| settings.mask)
}

pub fn own_address() -> net::Address {
    settings(|settings| settings.own)
}

pub fn is_inside(to: Address) -> bool {
    with_interrupts(|| NETWORK.lock().wire.route_inside(to).is_some())
}

pub fn own_address_towards(to: Address) -> Address {
    with_interrupts(|| {
        let wire = &NETWORK.lock().wire;
        wire.route_inside(to).map_or(wire.settings.own, |route| route.own)
    })
}

fn settings<T>(read: impl FnOnce(&Settings) -> T) -> T {
    with_interrupts(|| read(&NETWORK.lock().wire.settings))
}

pub fn mac() -> Mac {
    cards::address()
}

pub fn serve() {
    log!("[net] this machine answers other machines while no program uses the network");
    loop {
        join_waiting();
        with(|_, _| ());
        sleep_until_woken(SERVICE_MS);
    }
}

pub fn has_lease() -> bool {
    settings(|settings| settings.is_leased)
}
