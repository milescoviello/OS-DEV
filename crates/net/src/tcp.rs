mod receiver;
mod sender;
#[cfg(test)]
mod tests;

use receiver::{Answer, Receiver};
use sender::{Acknowledged, Sender};

pub const LARGEST_PART: usize = 1400;
/// As much as fits into a frame. A peer with that much to send waits for this much room, not for what is sent from here.
const LARGEST_PART_OF_PEER: usize = 1460;
const HANDSHAKE_MS: u64 = 1200;
const HANDSHAKES: u32 = 4;
const LINGER_MS: u64 = 2000;

/// Wraps on purpose, so only the distance between two of them says which comes first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sequence(pub u32);

impl Sequence {
    pub fn plus(self, count: usize) -> Self {
        Self(self.0.wrapping_add(count as u32))
    }

    pub fn since(self, earlier: Self) -> i32 {
        self.0.wrapping_sub(earlier.0).cast_signed()
    }

    fn is_after(self, other: Self) -> bool {
        self.since(other) > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flags(pub u8);

impl Flags {
    pub const FIN: u8 = 0x01;
    pub const SYN: u8 = 0x02;
    pub const RST: u8 = 0x04;
    pub const PSH: u8 = 0x08;
    pub const ACK: u8 = 0x10;

    pub fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    pub fn asks_for_a_connection(self) -> bool {
        self.has(Self::SYN) && !self.has(Self::ACK)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment<'a> {
    pub from_port: u16,
    pub to_port: u16,
    pub sequence: Sequence,
    pub acknowledged: Sequence,
    pub flags: Flags,
    pub window: u16,
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Finished,
    Refused,
    Reset,
    TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Asking {
        tries: u32,
        until: u64,
    },
    Answering {
        tries: u32,
        until: u64,
    },
    Open,
    /// Both sides are done. The peer repeats its last segment when it did not see the answer.
    Lingering {
        until: u64,
    },
    Over(End),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Data(usize),
    Nothing,
    End,
}

pub struct Connection {
    own_port: u16,
    port: u16,
    stage: Stage,
    sender: Sender,
    receiver: Receiver,
}

impl Connection {
    pub fn ask(own_port: u16, port: u16, first: Sequence, now: u64, send: &mut impl FnMut(&Segment)) -> Self {
        let stage = Stage::Asking { tries: 1, until: now + HANDSHAKE_MS };
        let sender = Sender::new(first.plus(1), 0);
        let connection = Self { own_port, port, stage, sender, receiver: Receiver::new(Sequence(0)) };
        connection.shake_hands(send);
        connection
    }

    pub fn answer(request: &Segment, first: Sequence, now: u64, send: &mut impl FnMut(&Segment)) -> Self {
        let stage = Stage::Answering { tries: 1, until: now + HANDSHAKE_MS };
        let sender = Sender::new(first.plus(1), request.window.into());
        let receiver = Receiver::new(request.sequence.plus(1));
        let connection = Self { own_port: request.to_port, port: request.from_port, stage, sender, receiver };
        connection.shake_hands(send);
        connection
    }

    pub fn is_open(&self) -> bool {
        matches!(self.stage, Stage::Open | Stage::Answering { .. })
    }

    pub fn is_answering(&self) -> bool {
        matches!(self.stage, Stage::Answering { .. })
    }

    pub fn is_asking(&self) -> bool {
        matches!(self.stage, Stage::Asking { .. })
    }

    pub fn end(&self) -> Option<End> {
        match self.stage {
            Stage::Over(end) => Some(end),
            Stage::Lingering { .. } => Some(End::Finished),
            _ => None,
        }
    }

    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Over(_))
    }

    pub fn unread(&self) -> usize {
        self.receiver.unread()
    }

    pub fn is_readable(&self) -> bool {
        self.unread() > 0 || self.receiver.has_no_more() || self.end().is_some()
    }

    pub fn takes_data(&self) -> bool {
        self.is_open() && self.sender.takes_more()
    }

    pub fn room_to_write(&self) -> usize {
        if self.takes_data() { self.sender.room() } else { 0 }
    }

    pub fn stop_reading(&mut self) {
        self.receiver.stop();
    }

    fn segment<'a>(&self, sequence: Sequence, flags: u8, data: &'a [u8]) -> Segment<'a> {
        Segment {
            from_port: self.own_port,
            to_port: self.port,
            sequence,
            acknowledged: self.receiver.next(),
            flags: Flags(flags),
            window: self.receiver.window(),
            data,
        }
    }

    fn shake_hands(&self, send: &mut impl FnMut(&Segment)) {
        let first = Sequence(self.sender.first().0.wrapping_sub(1));
        match self.stage {
            Stage::Asking { .. } => {
                send(&Segment { acknowledged: Sequence(0), ..self.segment(first, Flags::SYN, &[]) });
            }
            _ => send(&self.segment(first, Flags::SYN | Flags::ACK, &[])),
        }
    }

    fn acknowledge(&self, send: &mut impl FnMut(&Segment)) {
        send(&self.segment(self.sender.next(), Flags::ACK, &[]));
    }

    fn push(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        let template = self.segment(Sequence(0), 0, &[]);
        self.sender.push(now, &mut |sequence, flags, data| {
            send(&Segment { sequence, flags: Flags(flags), data, ..template });
        });
    }

    pub fn receive(&mut self, segment: &Segment, now: u64, send: &mut impl FnMut(&Segment)) {
        match self.stage {
            Stage::Asking { .. } => return self.receive_answer(segment, now, send),
            Stage::Answering { .. } if segment.flags.asks_for_a_connection() => return self.shake_hands(send),
            Stage::Over(_) => return,
            Stage::Lingering { .. } if segment.flags.has(Flags::FIN) => return self.acknowledge(send),
            Stage::Lingering { .. } => return,
            _ => {}
        }
        if segment.flags.has(Flags::RST) {
            if self.receiver.expects(segment.sequence) {
                self.stage = Stage::Over(End::Reset);
            }
            return;
        }
        if segment.flags.has(Flags::ACK) {
            if self.sender.acknowledge(segment, now) == Acknowledged::Something {
                self.stage = Stage::Open;
            }
            if self.sender.has_to_repeat() {
                self.repeat(now, send);
            }
        }
        if self.receiver.take(segment) == Answer::Acknowledge {
            self.acknowledge(send);
        }
        self.push(now, send);
        if self.sender.has_finished() && self.receiver.is_finished() {
            self.stage = Stage::Lingering { until: now + LINGER_MS };
        }
    }

    fn receive_answer(&mut self, segment: &Segment, now: u64, send: &mut impl FnMut(&Segment)) {
        let is_ours = segment.flags.has(Flags::ACK) && segment.acknowledged == self.sender.first();
        if !is_ours {
            return;
        }
        if segment.flags.has(Flags::RST) {
            self.stage = Stage::Over(End::Refused);
        } else if segment.flags.has(Flags::SYN) {
            self.receiver = Receiver::new(segment.sequence.plus(1));
            self.sender = Sender::new(self.sender.first(), segment.window.into());
            self.stage = Stage::Open;
            self.acknowledge(send);
            self.push(now, send);
        }
    }

    fn repeat(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        let template = self.segment(Sequence(0), 0, &[]);
        self.sender.repeat(now, &mut |sequence, flags, data| {
            send(&Segment { sequence, flags: Flags(flags), data, ..template });
        });
    }

    pub fn tick(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        match &mut self.stage {
            Stage::Asking { tries, until } | Stage::Answering { tries, until } if now >= *until => {
                if *tries == HANDSHAKES {
                    self.stage = Stage::Over(End::TimedOut);
                    return;
                }
                *tries += 1;
                *until = now + HANDSHAKE_MS;
                self.shake_hands(send);
            }
            Stage::Lingering { until } if now >= *until => self.stage = Stage::Over(End::Finished),
            Stage::Open if self.sender.has_timed_out(now) => {
                if self.sender.gives_up() {
                    self.stage = Stage::Over(End::TimedOut);
                } else {
                    self.repeat(now, send);
                }
            }
            _ => {}
        }
    }

    pub fn write(&mut self, data: &[u8], now: u64, send: &mut impl FnMut(&Segment)) -> usize {
        if !self.takes_data() {
            return 0;
        }
        let len = self.sender.add(data);
        self.push(now, send);
        len
    }

    pub fn read(&mut self, out: &mut [u8], send: &mut impl FnMut(&Segment)) -> Read {
        let has_room = |receiver: &Receiver| usize::from(receiver.window()) >= LARGEST_PART_OF_PEER;
        let had_room = has_room(&self.receiver);
        let len = self.receiver.read(out);
        if len == 0 {
            return if self.is_readable() { Read::End } else { Read::Nothing };
        }
        if !had_room && has_room(&self.receiver) && self.is_open() {
            self.acknowledge(send);
        }
        Read::Data(len)
    }

    pub fn close_after_sending(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        match self.stage {
            Stage::Asking { .. } => self.stage = Stage::Over(End::Finished),
            Stage::Open | Stage::Answering { .. } => {
                self.sender.finish();
                self.push(now, send);
            }
            _ => {}
        }
    }
}
