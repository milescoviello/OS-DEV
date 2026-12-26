use alloc::vec::Vec;

use wifi::Address;
use wifi::channels::Channel;
use wifi::commands::{self, Action, Beat, DATA_QUEUE, DATA_TRAFFIC, Joined, Sending};
use wifi::data::{self, Data, KEY_MESSAGE};
use wifi::firmware::Firmware;
use wifi::frames::{Announcement, Elements, Security};
use wifi::handshake::{Answer, GroupKey, Handshake, Key, Refusal};
use wifi::joining::{self, Step};
use wifi::networks::Network;
use wifi::received::{FRAME, HEARD, Heard, Received};

use super::card::{Card, Event, Failure, Result};
use super::setup::start_queue;
use crate::{random, timer};

const PAIR: usize = 4;
const CODE_BYTES: usize = 8;
const FIRST_PIECE: usize = 16;

pub struct Link {
    own: Address,
    other: Address,
    channel: Channel,
    handshake: Option<Handshake>,
    pair: Option<Key>,
    sent: u64,
    /// The last counter from each group key and, behind them, from the key of the pair.
    seen: [u64; PAIR + 1],
    last_number: Option<u16>,
    heard: Heard,
}

fn done(answer: &[u8], command: u16) -> Result<()> {
    if answer.iter().take(4).all(|&byte| byte == 0) { Ok(()) } else { Err(Failure::Refused(command)) }
}

impl Link {
    fn new(own: Address, network: &Network, key: Option<[u8; 32]>) -> Result<Self> {
        const SECURITY: u8 = 48;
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
            channel: Channel { number: network.channel, is_quiet: false },
            handshake,
            pair: None,
            sent: 0,
            seen: [0; PAIR + 1],
            last_number: None,
            heard: Heard::default(),
        })
    }

    fn send_frame(&self, card: &mut Card, head: &[u8], body: &[u8], key: Option<&Key>) -> Result<()> {
        const STATION: u8 = 0;
        let command = commands::send(&Sending {
            index: card.frames.next(),
            address: card.frames.address_of_next(),
            head,
            body_len: body.len(),
            key,
            channel: self.channel,
        });
        card.frames.put(&[&command, body], FIRST_PIECE).ok_or(Failure::NoMemory)?;
        let len = head.len() + body.len() + if key.is_some() { CODE_BYTES } else { 0 };
        card.lengths.set(&card.frames, STATION, len);
        card.frames.send(&card.registers);
        Ok(())
    }

    pub fn send(&mut self, card: &mut Card, ethernet: &[u8]) -> Result<()> {
        self.sent += 1;
        let counter = self.pair.map(|_| self.sent);
        let [head, body] = data::from_ethernet(ethernet, self.own, self.other, counter).ok_or(Failure::NoMemory)?;
        self.send_frame(card, &head, &body, self.pair.as_ref())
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
        const HEAD: usize = 24;
        const ANSWER_MS: u64 = 300;
        for _ in 0..TRIES {
            self.send_frame(card, &frame[..HEAD], &frame[HEAD..], None)?;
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
        const DATA_CHANNEL: u8 = 1;
        const JOINING_UNITS: u32 = 900;
        let context = commands::radio_context(firmware, 0, self.channel, Action::Change);
        card.command(commands::RADIO_CONTEXT, &[&context])?;
        card.command(commands::NETWORK, &[&commands::network(Action::Add, self.own, self.other, None)])?;
        done(&card.command(commands::BINDING, &[&commands::binding(Action::Add)])?, commands::BINDING)?;
        start_queue(card, DATA_QUEUE, 0, DATA_TRAFFIC, DATA_CHANNEL)?;
        self.set_station(card, true)?;
        card.command(commands::RATES, &[&commands::rates(self.channel, 0)])?;
        let answer = card.command(commands::STAYS_ON_CHANNEL, &[&commands::stay_on_channel(JOINING_UNITS)])?;
        done(&answer, commands::STAYS_ON_CHANNEL)
    }

    fn set_station(&self, card: &mut Card, is_new: bool) -> Result<()> {
        let answer = card.command(commands::STATION, &[&commands::station(self.other, is_new)])?;
        commands::station_was_added(&answer).then_some(()).ok_or(Failure::Refused(commands::STATION))
    }

    fn settle(&self, card: &mut Card, joined: Joined) -> Result<()> {
        self.set_station(card, false)?;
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
            (self.pair, self.sent, self.seen[PAIR]) = (Some(pair), 0, 0);
        }
        if let Some(group) = group {
            card.command(commands::KEY, &[&commands::group_key(&group)])?;
            self.seen[usize::from(group.index)] = 0;
        }
        Ok(())
    }

    /// The answer still leaves with the keys from before.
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
        self.send(card, &ethernet)?;
        if pair.is_some() || group.is_some() {
            let is_it = |event: &Event| event.code == commands::SEND && event.index == index;
            card.wait_for(LONGEST_MS, is_it)?.ok_or(Failure::NotAnswered)?;
            card.frames.note_done(index);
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
            match self.receive(card, &event.data) {
                Ok(_) => {}
                Err(Failure::ThrownOut(_)) => return Err(Failure::WrongPassword),
                Err(failure) => return Err(failure),
            }
        }
        Ok(())
    }

    pub fn join(
        card: &mut Card,
        firmware: &Firmware,
        own: Address,
        network: &Network,
        key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let mut link = Self::new(own, network, key)?;
        link.prepare(card, firmware)?;
        let beat = link.wait_for_beat(card)?;
        link.ask(card, &joining::prove(own, link.other))?;
        let request = joining::join(own, link.other, &network.name, link.channel, link.handshake.is_none());
        let Step::HasJoined { number } = link.ask(card, &request)? else { return Err(Failure::NotAnswered) };
        link.settle(card, Joined { number, beat })?;
        link.agree_on_keys(card)?;
        Ok(link)
    }

    fn is_new(&mut self, data: &Data) -> bool {
        let is_same = self.last_number.replace(data.number) == Some(data.number);
        if is_same && data.is_repeated {
            return false;
        }
        let Some(encrypted) = data.encrypted else { return true };
        let seen = &mut self.seen[if data.is_to_all { encrypted.key.into() } else { PAIR }];
        let is_later = encrypted.counter > *seen;
        *seen = encrypted.counter.max(*seen);
        is_later
    }

    /// Nothing that came without encryption goes on, except for the messages about the first keys.
    fn receive(&mut self, card: &mut Card, message: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(received) = Received::read(message) else { return Ok(None) };
        if let Some(Step::ThrownOut { why }) = joining::read(received.frame, self.own, self.other) {
            return Err(Failure::ThrownOut(why));
        }
        let Some(data) = Data::read(received.frame, self.other).filter(|data| self.is_new(data)) else {
            return Ok(None);
        };
        let is_opened = data.encrypted.is_some() && received.is_opened();
        let is_key_message = data::kind(&data.ethernet) == Some(KEY_MESSAGE);
        let is_trusted = is_opened || self.handshake.is_none() || is_key_message && self.pair.is_none();
        if !is_trusted {
            return Ok(None);
        }
        if is_key_message {
            self.answer_key_message(card, &data.ethernet[14..])?;
            return Ok(None);
        }
        Ok(Some(data.ethernet))
    }

    pub fn handle(&mut self, card: &mut Card, event: &Event) -> Result<Option<Vec<u8>>> {
        const MISSED_BEACONS: u8 = 0xA2;
        const MOST_MISSED: u8 = 50;
        match event.code {
            HEARD => self.heard = Heard::read(&event.data).unwrap_or_default(),
            FRAME => return self.receive(card, &event.data),
            commands::SEND => card.frames.note_done(event.index),
            MISSED_BEACONS if event.data.get(4).is_some_and(|&missed| missed > MOST_MISSED) => {
                return Err(Failure::NotHeard);
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn signal(&self) -> i8 {
        self.heard.signal
    }

    pub fn leave(&mut self, card: &mut Card) {
        let frame = joining::leave(self.own, self.other);
        _ = self.send_frame(card, &frame[..24], &frame[24..], None);
        _ = card.wait_for(100, |event| event.code == commands::SEND);
    }
}
