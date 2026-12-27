use alloc::boxed::Box;
use alloc::vec::Vec;

use wifi::Address;
use wifi::channels::Channel;
use wifi::commands::{self, Action, Beat, DATA_QUEUE, DATA_TRAFFIC, GROUP_QUEUE, Joined, Sending};
use wifi::data::{self, Data, KEY_MESSAGE, Numbers};
use wifi::firmware::Firmware;
use wifi::frames::{Announcement, Elements, HEAD, Security};
use wifi::groups::{self, HEAD_OF_REMINDER};
use wifi::handshake::{Answer, GroupKey, Handshake, Key, Refusal};
use wifi::joining::{self, Step, Wish};
use wifi::modes::{Mode, Width};
use wifi::networks::Network;
use wifi::pace::{Pace, confirmed, rates, sent};
use wifi::received::{FRAME, HEARD, Heard, Received};
use wifi::reordering::Reordering;

use super::card::{Card, Event, Failure, Result};
use super::setup::{Storage, start_queue};
use crate::{random, timer};

const PAIR: usize = 4;
const CODE_BYTES: usize = 8;
const FIRST_PIECE: usize = 16;
const KINDS_OF_TRAFFIC: usize = 16;
const WITHOUT_PRIORITY: usize = KINDS_OF_TRAFFIC;
const WITH_GROUPS: usize = 8;
const DATA_CHANNEL: u8 = 1;
const TOKEN: u8 = 1;
const FIRST_PATIENCE_MS: u64 = 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnGroups {
    Off { ask_at: u64 },
    Asked { until: u64 },
    On,
}

struct Arrived {
    data: Data,
    is_opened: bool,
}

pub struct Link {
    own: Address,
    other: Address,
    channel: Channel,
    mode: Mode,
    streams: u8,
    pace: Pace,
    handshake: Option<Handshake>,
    pair: Option<Key>,
    sent: u64,
    last_counters: [u64; PAIR + KINDS_OF_TRAFFIC + 1],
    last_numbers: [Option<u16>; KINDS_OF_TRAFFIC + 1],
    groups: [Option<Box<Reordering<Arrived>>>; WITH_GROUPS],
    own_groups: OwnGroups,
    patience_ms: u64,
    next_number: u16,
    last_sent_at: u64,
    heard: Heard,
}

fn done(answer: &[u8], command: u16) -> Result<()> {
    if answer.iter().take(4).all(|&byte| byte == 0) { Ok(()) } else { Err(Failure::Refused(command)) }
}

impl Link {
    fn new(storage: &Storage, network: &Network, key: Option<[u8; 32]>) -> Result<Self> {
        const SECURITY: u8 = 48;
        let own = storage.address;
        let known = storage.channels.iter().find(|channel| channel.number == network.channel);
        let channel = *known.ok_or(Failure::NotHeard)?;
        let mode = Mode::best(channel, &network.elements, storage.streams);
        let announced = Elements(&network.elements).find(|(kind, _)| *kind == SECURITY).map(|(_, data)| data.to_vec());
        let handshake = match (network.security, key, announced) {
            (Security::Open, ..) => None,
            (Security::Wpa2, Some(key), Some(announced)) => {
                let mut nonce = [0; 32];
                random::fill(&mut nonce);
                Some(Handshake::new(key, own, network.address, nonce, announced))
            }
            (Security::Wpa2, ..) => return Err(Failure::WrongPassword),
            (Security::Other, ..) => return Err(Failure::Unsafe),
        };
        Ok(Self {
            own,
            other: network.address,
            channel,
            mode,
            streams: storage.streams,
            pace: Pace::new(&mode),
            handshake,
            pair: None,
            sent: 0,
            last_counters: [0; PAIR + KINDS_OF_TRAFFIC + 1],
            last_numbers: [None; KINDS_OF_TRAFFIC + 1],
            groups: [const { None }; WITH_GROUPS],
            own_groups: OwnGroups::Off { ask_at: timer::ms() + FIRST_PATIENCE_MS },
            patience_ms: FIRST_PATIENCE_MS,
            next_number: 0,
            last_sent_at: 0,
            heard: Heard::default(),
        })
    }

    fn send_frame(&self, card: &mut Card, head: &[u8], body: &[u8]) -> Result<()> {
        self.send_with(card, head, body, None, false)
    }

    fn send_with(&self, card: &mut Card, head: &[u8], body: &[u8], key: Option<&Key>, with_groups: bool) -> Result<()> {
        const STATION: u8 = 0;
        let queue = if with_groups { GROUP_QUEUE } else { DATA_QUEUE };
        let ring = if with_groups { &mut card.groups } else { &mut card.frames };
        let command = commands::send(&Sending {
            queue,
            index: ring.next(),
            address: ring.address_of_next(),
            head,
            body_len: body.len(),
            key,
            channel: self.channel,
        });
        ring.put(&[&command, body], FIRST_PIECE).ok_or(Failure::NoMemory)?;
        let len = head.len() + body.len() + if key.is_some() { CODE_BYTES } else { 0 };
        card.lengths.set(ring, STATION, len);
        ring.send(card.registers);
        Ok(())
    }

    pub fn send(&mut self, card: &mut Card, ethernet: &[u8]) -> Result<()> {
        let with_priority = self.mode.has_priorities().then_some(self.next_number);
        self.next_number = (self.next_number + 1) & 0xFFF;
        self.send_packet(card, ethernet, with_priority)
    }

    fn send_packet(&mut self, card: &mut Card, ethernet: &[u8], with_priority: Option<u16>) -> Result<()> {
        self.sent += 1;
        let numbers = Numbers { counter: self.pair.map(|_| self.sent), with_priority };
        let [head, body] = data::from_ethernet(ethernet, self.own, self.other, numbers).ok_or(Failure::NoMemory)?;
        let with_groups = with_priority.is_some() && self.own_groups == OwnGroups::On;
        self.send_with(card, &head, &body, self.pair.as_ref(), with_groups)
    }

    fn next_frame(&mut self, card: &mut Card, end: u64) -> Result<Event> {
        loop {
            let left = end.saturating_sub(timer::ms());
            let event = card.wait_for(left, |event| matches!(event.code, HEARD | FRAME))?;
            let event = event.ok_or(Failure::NotAnswered)?;
            if event.code == FRAME {
                return Ok(event);
            }
            self.heard = Heard::read(&event.data).unwrap_or_default();
        }
    }

    fn wait_for_beat(&mut self, card: &mut Card) -> Result<Beat> {
        const MOST_MS: u64 = 1500;
        const DELIVERY: u8 = 5;
        let end = timer::ms() + MOST_MS;
        loop {
            let event = self.next_frame(card, end).map_err(|failure| match failure {
                Failure::NotAnswered => Failure::NotHeard,
                other => other,
            })?;
            let Some(received) = Received::read(&event.data) else { continue };
            let Some(seen) = Announcement::read(received.frame).filter(|seen| seen.address == self.other) else {
                continue;
            };
            let clock = received.frame.get(24..).and_then(|body| body.first_chunk());
            let delivery = Elements(seen.elements).find(|(kind, _)| *kind == DELIVERY);
            return Ok(Beat {
                arrived_us: self.heard.at_us,
                clock_us: clock.map_or(0, |bytes| u64::from_le_bytes(*bytes)),
                interval: seen.beacon_interval.into(),
                until_delivery: delivery.and_then(|(_, data)| data.first().copied()).unwrap_or(0).into(),
                beacons_per_delivery: joining::beacons_per_delivery(seen.elements).into(),
            });
        }
    }

    fn ask(&mut self, card: &mut Card, frame: &[u8]) -> Result<Step> {
        const TRIES: usize = 3;
        const ANSWER_MS: u64 = 300;
        for _ in 0..TRIES {
            self.send_frame(card, &frame[..HEAD], &frame[HEAD..])?;
            let end = timer::ms() + ANSWER_MS;
            loop {
                let event = match self.next_frame(card, end) {
                    Ok(event) => event,
                    Err(Failure::NotAnswered) => break,
                    Err(failure) => return Err(failure),
                };
                let frame = Received::read(&event.data).map(|received| received.frame);
                match frame.and_then(|frame| joining::read(frame, self.own, self.other)) {
                    None => {}
                    Some(Step::Refused { why }) => return Err(Failure::RefusedByNetwork(why)),
                    Some(Step::ThrownOut { why }) => return Err(Failure::ThrownOut(why)),
                    Some(step) => return Ok(step),
                }
            }
        }
        Err(Failure::NotAnswered)
    }

    fn prepare(&self, card: &mut Card, firmware: &Firmware) -> Result<()> {
        const JOINING_UNITS: u32 = 900;
        let context = commands::radio_context(firmware, 0, self.channel, &Mode::default(), Action::Change);
        card.command(commands::RADIO_CONTEXT, &[&context])?;
        card.command(commands::NETWORK, &[&commands::network(Action::Add, self.own, self.other, None)])?;
        done(&card.command(commands::BINDING, &[&commands::binding(Action::Add)])?, commands::BINDING)?;
        start_queue(card, DATA_QUEUE, 0, DATA_TRAFFIC, DATA_CHANNEL)?;
        self.set_station(card, true, &Mode::default())?;
        let answer = card.command(commands::STAYS_ON_CHANNEL, &[&commands::stay_on_channel(JOINING_UNITS)])?;
        done(&answer, commands::STAYS_ON_CHANNEL)
    }

    fn change_station(&self, card: &mut Card, change: &[u8]) -> Result<()> {
        let answer = card.command(commands::STATION, &[change])?;
        commands::station_was_added(&answer).then_some(()).ok_or(Failure::Refused(commands::STATION))
    }

    fn set_station(&self, card: &mut Card, is_new: bool, mode: &Mode) -> Result<()> {
        self.change_station(card, &commands::station(self.other, is_new, mode))
    }

    fn set_rates(&self, card: &mut Card) -> Result<()> {
        card.command(commands::RATES, &[&rates(self.channel, &self.mode, self.pace.speed())]).map(|_| ())
    }

    fn settle(&self, card: &mut Card, firmware: &Firmware, joined: Joined) -> Result<()> {
        let context = commands::radio_context(firmware, 0, self.channel, &self.mode, Action::Change);
        card.command(commands::RADIO_CONTEXT, &[&context])?;
        self.set_station(card, false, &self.mode)?;
        self.set_rates(card)?;
        card.command(commands::NETWORK, &[&commands::network(Action::Change, self.own, self.other, Some(joined))])?;
        card.command(commands::GATHERING, &[&commands::gathering(true)])?;
        card.command(commands::GROUPS, &[&commands::all_groups(self.other)])?;
        card.command(commands::NETWORK_POWER, &[&commands::network_power()])?;
        card.command(commands::TIME_SHARES, &[&commands::time_shares()])?;
        Ok(())
    }

    fn set_keys(&mut self, card: &mut Card, pair: Option<Key>, group: Option<GroupKey>) -> Result<()> {
        if let Some(pair) = pair {
            card.command(commands::KEY, &[&commands::pair_key(&pair)])?;
            (self.pair, self.sent) = (Some(pair), 0);
            self.last_counters[PAIR..].fill(0);
        }
        if let Some(group) = group {
            card.command(commands::KEY, &[&commands::group_key(&group)])?;
            self.last_counters[usize::from(group.index)] = 0;
        }
        Ok(())
    }

    /// The answer still leaves with the keys from before. It never goes into a group, so that it can be waited for.
    fn answer_key_message(&mut self, card: &mut Card, packet: &[u8]) -> Result<()> {
        const LONGEST_MS: u64 = 500;
        let Some(handshake) = &mut self.handshake else { return Ok(()) };
        let Answer { message, pair, group } = match handshake.answer(packet) {
            Ok(answer) => answer,
            Err(Refusal::OtherSecurity | Refusal::NoGroupKey) => return Err(Failure::Unsafe),
            Err(Refusal::NoKeyMessage | Refusal::OldMessage | Refusal::WrongCode) => return Ok(()),
        };
        let ethernet = [&self.other[..], &self.own, &KEY_MESSAGE.to_be_bytes(), &message].concat();
        let index = card.frames.next();
        self.send_packet(card, &ethernet, None)?;
        if pair.is_some() || group.is_some() {
            let is_it = |event: &Event| (event.code, event.queue, event.index) == (commands::SEND, DATA_QUEUE, index);
            card.wait_for(LONGEST_MS, is_it)?.ok_or(Failure::NotAnswered)?;
            card.frames.note_done_before(u16::from(index) + 1);
            self.set_keys(card, pair, group)?;
        }
        Ok(())
    }

    /// Without the right password the access point never says more than its first message, or ends the connection.
    fn agree_on_keys(&mut self, card: &mut Card) -> Result<()> {
        const MOST_MS: u64 = 5000;
        let end = timer::ms() + MOST_MS;
        while self.handshake.is_some() && self.pair.is_none() {
            let event = self.next_frame(card, end).map_err(|failure| match failure {
                Failure::NotAnswered => Failure::WrongPassword,
                other => other,
            })?;
            match self.receive(card, &event.data, &mut |_| {}) {
                Ok(()) => {}
                Err(Failure::ThrownOut(_)) => return Err(Failure::WrongPassword),
                Err(failure) => return Err(failure),
            }
        }
        Ok(())
    }

    pub fn join(
        card: &mut Card,
        firmware: &Firmware,
        storage: &Storage,
        network: &Network,
        key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let own = storage.address;
        let mut link = Self::new(storage, network, key)?;
        link.prepare(card, firmware)?;
        let beat = link.wait_for_beat(card)?;
        link.ask(card, &joining::prove(own, link.other))?;
        let (channel, mode, own_streams) = (link.channel, link.mode, link.streams);
        let wish = Wish { name: &network.name, channel, is_open: link.handshake.is_none(), mode, own_streams };
        let request = joining::join(own, link.other, &wish);
        let Step::HasJoined { number } = link.ask(card, &request)? else { return Err(Failure::NotAnswered) };
        link.settle(card, firmware, Joined { number, beat, mode })?;
        link.agree_on_keys(card)?;
        Ok(link)
    }

    fn is_repeat(&mut self, data: &Data) -> bool {
        let last = &mut self.last_numbers[data.traffic.map_or(WITHOUT_PRIORITY, usize::from)];
        last.replace(data.number) == Some(data.number) && data.is_repeated
    }

    fn is_later(&mut self, data: &Data) -> bool {
        let Some(encrypted) = data.encrypted else { return true };
        let traffic = PAIR + data.traffic.map_or(WITHOUT_PRIORITY, usize::from);
        let last = &mut self.last_counters[if data.is_to_all { encrypted.key.into() } else { traffic }];
        let is_later = encrypted.counter > *last;
        *last = encrypted.counter.max(*last);
        is_later
    }

    /// Nothing that came without encryption goes on, except for the messages about the first keys.
    fn accept(&mut self, card: &mut Card, arrived: Arrived, out: &mut impl FnMut(Vec<u8>)) -> Result<()> {
        let Arrived { data, is_opened } = arrived;
        if !self.is_later(&data) {
            return Ok(());
        }
        for packet in data.packets {
            let is_key_message = data::kind(&packet) == Some(KEY_MESSAGE);
            let is_trusted = is_opened || self.handshake.is_none() || is_key_message && self.pair.is_none();
            match () {
                () if !is_trusted => {}
                () if is_key_message => self.answer_key_message(card, &packet[14..])?,
                () => out(packet),
            }
        }
        Ok(())
    }

    fn accept_all(&mut self, card: &mut Card, ready: Vec<Arrived>, out: &mut impl FnMut(Vec<u8>)) -> Result<()> {
        ready.into_iter().try_for_each(|arrived| self.accept(card, arrived, out))
    }

    fn ask_later(&mut self) {
        const MOST_MS: u64 = 60_000;
        self.patience_ms = (self.patience_ms * 2).min(MOST_MS);
        self.own_groups = OwnGroups::Off { ask_at: timer::ms() + self.patience_ms };
    }

    fn ask_for_groups(&mut self, card: &mut Card) -> Result<()> {
        const LONGEST_MS: u64 = 300;
        self.next_number = groups::possible_first(self.next_number);
        let question = groups::ask(self.own, self.other, TOKEN, DATA_TRAFFIC, self.next_number);
        self.send_frame(card, &question[..HEAD], &question[HEAD..])?;
        self.own_groups = OwnGroups::Asked { until: timer::ms() + LONGEST_MS };
        Ok(())
    }

    fn start_groups(&mut self, card: &mut Card) -> Result<()> {
        const STATION: u8 = 0;
        let first = self.next_number;
        card.groups.start_at(first, card.registers);
        let queue = commands::queue(GROUP_QUEUE, STATION, DATA_TRAFFIC, DATA_CHANNEL, Some(first));
        card.command(commands::QUEUE, &[&queue])?;
        self.change_station(card, &commands::send_groups(DATA_TRAFFIC, true))?;
        self.own_groups = OwnGroups::On;
        Ok(())
    }

    /// The other side counts from the first frame of a group on, so nothing leaves between the question and the answer.
    pub fn may_send(&mut self, card: &mut Card) -> Result<bool> {
        const LONGEST_MS: u64 = 5000;
        let now = timer::ms();
        if card.frames.is_empty() && card.groups.is_empty() {
            self.last_sent_at = now;
        } else if now > self.last_sent_at + LONGEST_MS {
            return Err(Failure::Stuck("send any more"));
        }
        match self.own_groups {
            OwnGroups::Off { ask_at } if now >= ask_at && self.mode.has_priorities() => {
                if !card.frames.is_empty() || !card.groups.is_empty() {
                    return Ok(false);
                }
                self.ask_for_groups(card)?;
            }
            OwnGroups::Asked { until } if now >= until => self.ask_later(),
            _ => {}
        }
        Ok(match self.own_groups {
            OwnGroups::Asked { .. } => false,
            OwnGroups::On => card.groups.has_room(),
            OwnGroups::Off { .. } => card.groups.is_empty() && card.frames.has_room(),
        })
    }

    fn note_sent(&mut self, card: &mut Card, event: &Event) -> Result<()> {
        self.last_sent_at = timer::ms();
        let is_other_pace = if event.code == commands::GROUP_WAS_CONFIRMED {
            let Some(confirmed) = confirmed(&event.data) else { return Ok(()) };
            card.groups.note_done_before(confirmed.next);
            self.pace.note(confirmed.sent.into(), confirmed.sent.saturating_sub(confirmed.arrived).into())
        } else {
            let Some(sent) = sent(&event.data) else { return Ok(()) };
            let is_alone = sent.count == 1;
            match event.queue {
                GROUP_QUEUE if is_alone => {
                    card.groups.note_done_before(sent.next);
                    if sent.is_lost {
                        let reminder = groups::move_on(self.own, self.other, DATA_TRAFFIC, sent.next);
                        let (head, body) = reminder.split_at(HEAD_OF_REMINDER);
                        self.send_frame(card, head, body)?;
                    }
                }
                GROUP_QUEUE => {}
                _ => card.frames.note_done_before(u16::from(event.index) + 1),
            }
            is_alone && self.pace.note(1, sent.is_late.into())
        };
        if is_other_pace { self.set_rates(card) } else { Ok(()) }
    }

    fn end_groups(&mut self, card: &mut Card, traffic: u8, release: &mut impl FnMut(Arrived)) -> Result<()> {
        let Some(group) = self.groups.get_mut(usize::from(traffic)).and_then(Option::take) else { return Ok(()) };
        group.finish(release);
        self.change_station(card, &commands::end_groups(traffic))
    }

    fn change_groups(&mut self, card: &mut Card, step: groups::Step, out: &mut impl FnMut(Vec<u8>)) -> Result<()> {
        let mut ready = Vec::new();
        let mut release = |arrived| ready.push(arrived);
        match step {
            groups::Step::Asked { token, traffic, first } if usize::from(traffic) < WITH_GROUPS => {
                self.end_groups(card, traffic, &mut release)?;
                self.change_station(card, &commands::take_groups(traffic, first))?;
                self.groups[usize::from(traffic)] = Some(Box::new(Reordering::new(first)));
                let answer = groups::accept(self.own, self.other, token, traffic);
                self.send_frame(card, &answer[..HEAD], &answer[HEAD..])?;
            }
            groups::Step::Asked { .. } => {}
            groups::Step::MovedOn { traffic, first } => {
                if let Some(Some(group)) = self.groups.get_mut(usize::from(traffic)) {
                    group.move_to(first, timer::ms(), &mut release);
                }
            }
            groups::Step::Accepted { token: TOKEN } if matches!(self.own_groups, OwnGroups::Asked { .. }) => {
                self.start_groups(card)?;
            }
            groups::Step::Accepted { .. } => {}
            groups::Step::Refused { .. } => self.ask_later(),
            groups::Step::Ended { traffic: DATA_TRAFFIC, was_ours: true } => {
                self.change_station(card, &commands::send_groups(DATA_TRAFFIC, false))?;
                self.ask_later();
            }
            groups::Step::Ended { was_ours: true, .. } => {}
            groups::Step::Ended { traffic, was_ours: false } => {
                self.end_groups(card, traffic, &mut release)?;
            }
        }
        self.accept_all(card, ready, out)
    }

    /// With keys, a frame that cannot be opened is thrown away before it changes a counter or the order of the others.
    /// Anybody can send one.
    fn receive(&mut self, card: &mut Card, message: &[u8], out: &mut impl FnMut(Vec<u8>)) -> Result<()> {
        let Some(received) = Received::read(message) else { return Ok(()) };
        if let Some(Step::ThrownOut { why }) = joining::read(received.frame, self.own, self.other) {
            return Err(Failure::ThrownOut(why));
        }
        if let Some(step) = groups::read(received.frame, self.own, self.other) {
            return self.change_groups(card, step, out);
        }
        let Some(data) = Data::read(received.frame, self.other) else { return Ok(()) };
        let is_opened = data.encrypted.is_some() && received.is_opened_and_right();
        if !is_opened && (data.encrypted.is_some() || self.pair.is_some()) {
            return Ok(());
        }
        let arrived = Arrived { data, is_opened };
        let traffic = arrived.data.traffic.filter(|_| !arrived.data.is_to_all).map_or(WITHOUT_PRIORITY, usize::from);
        let mut ready = Vec::new();
        if let Some(Some(group)) = self.groups.get_mut(traffic) {
            group.take(arrived.data.number, arrived, timer::ms(), &mut |arrived| ready.push(arrived));
        } else if !self.is_repeat(&arrived.data) {
            ready.push(arrived);
        }
        self.accept_all(card, ready, out)
    }

    /// A frame that never comes must not hold up the ones behind it.
    pub fn look_at_gaps(&mut self, card: &mut Card, out: &mut impl FnMut(Vec<u8>)) -> Result<bool> {
        let (now, mut ready) = (timer::ms(), Vec::new());
        for group in self.groups.iter_mut().flatten() {
            group.give_up_waiting(now, &mut |arrived| ready.push(arrived));
        }
        self.accept_all(card, ready, out)?;
        let is_asking = matches!(self.own_groups, OwnGroups::Asked { .. });
        Ok(is_asking || self.groups.iter().flatten().any(|group| group.is_waiting()))
    }

    pub fn handle(&mut self, card: &mut Card, event: &Event, out: &mut impl FnMut(Vec<u8>)) -> Result<()> {
        const MISSED_BEACONS: u8 = 0xA2;
        const MOST_MISSED: u8 = 50;
        match event.code {
            HEARD => self.heard = Heard::read(&event.data).unwrap_or_default(),
            FRAME => return self.receive(card, &event.data, out),
            commands::SEND | commands::GROUP_WAS_CONFIRMED => return self.note_sent(card, event),
            MISSED_BEACONS if event.data.get(4).is_some_and(|&missed| missed > MOST_MISSED) => {
                return Err(Failure::NotHeard);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn mode(&self) -> (&'static str, u32) {
        let width = match self.mode.width {
            Width::Mhz20 => 20,
            Width::Mhz40 => 40,
            Width::Mhz80 => 80,
        };
        (self.mode.name(), width)
    }

    pub fn signal(&self) -> i8 {
        self.heard.signal
    }

    pub fn leave(&mut self, card: &mut Card) {
        let frame = joining::leave(self.own, self.other);
        _ = self.send_frame(card, &frame[..HEAD], &frame[HEAD..]);
        _ = card.wait_for(100, |event| event.code == commands::SEND);
    }
}
