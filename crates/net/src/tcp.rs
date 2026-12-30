mod receiver;
mod sender;
#[cfg(test)]
mod tests;

use alloc::collections::VecDeque;

use receiver::{Answer, Receiver};
use sender::{Acknowledged, Sender};

pub use sender::ROOM as ROOM_TO_SEND;

pub const LARGEST_PART: usize = 1400;
pub const LARGEST_SEGMENT: u16 = 1460;
/// RFC 9293, 3.7.1: for a peer that does not say what it takes.
const USUAL_SEGMENT: u16 = 536;
const HANDSHAKE_MS: u64 = 1200;
const HANDSHAKES: u32 = 4;
const LINGER_MS: u64 = 10_000;
/// One answer for a few segments is enough, but when a single one is lost, the peer must not wait for its timeout.
const MOST_OWED: usize = 4;
const OWN_SHIFT: u8 = 4;
pub const ROOM_TO_RECEIVE: usize = (u16::MAX as usize) << OWN_SHIFT;
const MOST_SHIFT: u8 = 14;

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

    fn later(self, other: Self) -> Self {
        if other.is_after(self) { other } else { self }
    }
}

fn copy_out(bytes: &VecDeque<u8>, start: usize, out: &mut [u8]) -> usize {
    let (front, back) = bytes.as_slices();
    let front = front.get(start..).unwrap_or_default();
    let back = back.get(start.saturating_sub(bytes.len() - back.len())..).unwrap_or_default();
    let in_front = front.len().min(out.len());
    let in_back = back.len().min(out.len() - in_front);
    out[..in_front].copy_from_slice(&front[..in_front]);
    out[in_front..in_front + in_back].copy_from_slice(&back[..in_back]);
    in_front + in_back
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

/// The newest comes first, so a peer hears of every one of them even when there are more than three.
pub type Ranges = [Option<(Sequence, Sequence)>; 3];

/// The window shift is from RFC 7323, and the ranges are from RFC 2018.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub largest_segment: Option<u16>,
    pub window_shift: Option<u8>,
    pub takes_ranges: bool,
    pub ranges: Ranges,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment<'a> {
    pub from_port: u16,
    pub to_port: u16,
    pub sequence: Sequence,
    pub acknowledged: Sequence,
    pub flags: Flags,
    pub window: u16,
    pub options: Options,
    pub data: &'a [u8],
}

/// The numbers are those of RFC 9293, 3.10.7.1. With others the sender takes it for a forgery and keeps waiting.
pub fn refusal_of(segment: &Segment) -> Option<Segment<'static>> {
    let Segment { from_port: to_port, to_port: from_port, flags, .. } = *segment;
    let len = segment.data.len() + usize::from(flags.has(Flags::SYN)) + usize::from(flags.has(Flags::FIN));
    let (sequence, acknowledged, answer) = match () {
        () if flags.has(Flags::RST) => return None,
        () if flags.has(Flags::ACK) => (segment.acknowledged, Sequence(0), Flags::RST),
        () => (Sequence(0), segment.sequence.plus(len), Flags::RST | Flags::ACK),
    };
    let (flags, options) = (Flags(answer), Options::default());
    Some(Segment { from_port, to_port, sequence, acknowledged, flags, window: 0, options, data: &[] })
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

/// Both sides have to offer an option in their first segment.
#[derive(Clone, Copy, Default)]
struct Agreed {
    own_shift: u8,
    shift: u8,
    has_shifts: bool,
    takes_ranges: bool,
    largest_segment: u16,
}

impl Agreed {
    fn with(offered: &Options) -> Self {
        let shift = offered.window_shift;
        Self {
            own_shift: if shift.is_some() { OWN_SHIFT } else { 0 },
            shift: shift.unwrap_or(0).min(MOST_SHIFT),
            has_shifts: shift.is_some(),
            takes_ranges: offered.takes_ranges,
            largest_segment: offered.largest_segment.unwrap_or(USUAL_SEGMENT),
        }
    }

    fn receiver(self, next: Sequence) -> Receiver {
        Receiver::new(next, usize::from(u16::MAX) << self.own_shift)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    AfterSending,
    AtOnce,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rooms {
    pub to_send: Option<usize>,
    pub to_receive: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Questions {
    pub after_ms: u64,
    pub every_ms: u64,
    pub most: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub rooms: Rooms,
    pub largest_segment: Option<u16>,
    pub waits_for_whole_segments: bool,
    pub questions: Option<Questions>,
    pub longest_without_answer_ms: Option<u64>,
}

pub struct Connection {
    own_port: u16,
    port: u16,
    agreed: Agreed,
    answers_owed: usize,
    stage: Stage,
    untold: Option<End>,
    rules: Rules,
    path_takes: u16,
    heard_at: u64,
    asked: u32,
    sender: Sender,
    receiver: Receiver,
}

impl Connection {
    pub fn ask(
        [own_port, port]: [u16; 2],
        first: Sequence,
        rules: Rules,
        now: u64,
        send: &mut impl FnMut(&Segment),
    ) -> Self {
        let stage = Stage::Asking { tries: 1, until: now + HANDSHAKE_MS };
        let sender = Sender::new(first.plus(1), 0);
        let offered = Options {
            window_shift: Some(0),
            takes_ranges: true,
            largest_segment: Some(LARGEST_SEGMENT),
            ..Options::default()
        };
        let agreed = Agreed::with(&offered);
        let receiver = agreed.receiver(Sequence(0));
        let mut connection = Self {
            own_port,
            port,
            agreed,
            answers_owed: 0,
            stage,
            untold: None,
            rules,
            path_takes: LARGEST_SEGMENT,
            heard_at: now,
            asked: 0,
            sender,
            receiver,
        };
        connection.shake_hands(send);
        connection
    }

    pub fn answer(request: &Segment, first: Sequence, rules: Rules, now: u64, send: &mut impl FnMut(&Segment)) -> Self {
        let stage = Stage::Answering { tries: 1, until: now + HANDSHAKE_MS };
        let sender = Sender::new(first.plus(1), request.window.into());
        let agreed = Agreed::with(&request.options);
        let receiver = agreed.receiver(request.sequence.plus(1));
        let (own_port, port) = (request.to_port, request.from_port);
        let mut connection = Self {
            own_port,
            port,
            agreed,
            answers_owed: 0,
            stage,
            untold: None,
            rules,
            path_takes: LARGEST_SEGMENT,
            heard_at: now,
            asked: 0,
            sender,
            receiver,
        };
        connection.apply_rules();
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

    pub fn is_lingering(&self) -> bool {
        matches!(self.stage, Stage::Lingering { .. })
    }

    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Over(_))
    }

    pub fn unread(&self) -> usize {
        self.receiver.unread()
    }

    pub fn received_to(&self) -> u32 {
        self.receiver.next().0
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

    pub fn limit(&mut self, rooms: Rooms) {
        self.rules.rooms = rooms;
        self.apply_rules();
    }

    pub fn obey(&mut self, rules: Rules, now: u64, send: &mut impl FnMut(&Segment)) {
        self.rules = rules;
        self.apply_rules();
        if self.is_open() {
            self.push(now, send);
        }
    }

    fn apply_rules(&mut self) {
        let Rules { rooms, waits_for_whole_segments, .. } = self.rules;
        self.sender.limit(rooms.to_send.unwrap_or(ROOM_TO_SEND));
        self.receiver.limit(rooms.to_receive.unwrap_or(ROOM_TO_RECEIVE));
        self.sender.send_parts_of(self.largest_part());
        self.sender.wait_for_whole_parts(waits_for_whole_segments);
    }

    pub fn largest_segment(&self) -> u16 {
        self.agreed.largest_segment.min(self.rules.largest_segment.unwrap_or(LARGEST_SEGMENT)).min(self.path_takes)
    }

    /// Anybody can send such a message, so one that would leave next to nothing is not believed.
    pub fn use_path(&mut self, mtu: u16, now: u64, send: &mut impl FnMut(&Segment)) {
        const HEADERS: u16 = 40;
        const LEAST_MTU: u16 = 552;
        let segment = mtu.max(LEAST_MTU) - HEADERS;
        if segment < self.largest_segment() && self.is_open() {
            self.path_takes = segment;
            self.apply_rules();
            self.send_with(|sender, send| sender.start_again(now, send), send);
        }
    }

    /// The options of a segment count as part of it (RFC 6691), and every one can carry ranges.
    fn largest_part(&self) -> usize {
        const LONGEST_RANGES: u16 = 28;
        let options = if self.agreed.takes_ranges { LONGEST_RANGES } else { 0 };
        self.largest_segment().saturating_sub(options).into()
    }

    pub fn stop_reading(&mut self) {
        self.receiver.stop();
    }

    /// The window of a first segment is never shifted.
    fn segment<'a>(&self, sequence: Sequence, flags: u8, data: &'a [u8]) -> Segment<'a> {
        let Agreed { own_shift, has_shifts, takes_ranges, .. } = self.agreed;
        let is_first = flags & Flags::SYN != 0;
        let shift = if is_first { 0 } else { own_shift };
        let options = Options {
            largest_segment: is_first.then_some(self.rules.largest_segment.unwrap_or(LARGEST_SEGMENT)),
            window_shift: (is_first && has_shifts).then_some(own_shift),
            takes_ranges: is_first && takes_ranges,
            ranges: if takes_ranges { self.receiver.ranges() } else { Ranges::default() },
        };
        Segment {
            from_port: self.own_port,
            to_port: self.port,
            sequence,
            acknowledged: self.receiver.next(),
            flags: Flags(flags),
            window: u16::try_from(self.receiver.window() >> shift).unwrap_or(u16::MAX),
            options,
            data,
        }
    }

    fn note_answered(&mut self, most_told: usize) {
        self.answers_owed = 0;
        self.receiver.note_told(most_told);
    }

    fn shake_hands(&mut self, send: &mut impl FnMut(&Segment)) {
        let first = Sequence(self.sender.first().0.wrapping_sub(1));
        match self.stage {
            Stage::Asking { .. } => {
                send(&Segment { acknowledged: Sequence(0), ..self.segment(first, Flags::SYN, &[]) });
            }
            _ => send(&self.segment(first, Flags::SYN | Flags::ACK, &[])),
        }
        self.note_answered(u16::MAX.into());
    }

    fn acknowledge(&mut self, send: &mut impl FnMut(&Segment)) {
        send(&self.segment(self.sender.next(), Flags::ACK, &[]));
        self.note_answered(ROOM_TO_RECEIVE);
    }

    pub fn answer_if_owed(&mut self, send: &mut impl FnMut(&Segment)) {
        if self.answers_owed > 0 && !self.is_over() {
            self.acknowledge(send);
        }
    }

    fn send_with(&mut self, run: impl FnOnce(&mut Sender, sender::Send), send: &mut impl FnMut(&Segment)) {
        let template = self.segment(Sequence(0), 0, &[]);
        let mut has_sent = false;
        run(&mut self.sender, &mut |sequence, flags, data| {
            has_sent = true;
            send(&Segment { sequence, flags: Flags(flags), data, ..template });
        });
        if has_sent {
            self.note_answered(ROOM_TO_RECEIVE);
        }
    }

    fn push(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        self.send_with(|sender, send| sender.push(now, send), send);
    }

    pub fn receive(&mut self, segment: &Segment, now: u64, send: &mut impl FnMut(&Segment)) {
        (self.heard_at, self.asked) = (now, 0);
        match self.stage {
            Stage::Asking { .. } => return self.receive_answer(segment, now, send),
            Stage::Answering { .. } if segment.flags.asks_for_a_connection() => return self.shake_hands(send),
            Stage::Over(_) => return,
            Stage::Lingering { .. } if segment.flags.has(Flags::FIN) || !segment.data.is_empty() => {
                self.stage = Stage::Lingering { until: now + LINGER_MS };
                return self.acknowledge(send);
            }
            Stage::Lingering { .. } => return,
            _ => {}
        }
        if segment.flags.has(Flags::RST) {
            if self.receiver.expects(segment.sequence) {
                self.fail(End::Reset);
            }
            return;
        }
        if self.is_abandoned() && self.receiver.brings_news(segment) {
            return self.reset(send);
        }
        if segment.flags.has(Flags::ACK) {
            let window = usize::from(segment.window) << self.agreed.shift;
            if self.sender.acknowledge(segment, window, now) == Acknowledged::Something {
                self.stage = Stage::Open;
            }
            if self.sender.is_recovering() {
                self.send_with(|sender, send| sender.repeat_lost(&segment.options.ranges, now, send), send);
            }
        }
        match self.receiver.take(segment) {
            Answer::None => {}
            Answer::Soon if self.answers_owed + 1 < MOST_OWED => self.answers_owed += 1,
            Answer::Soon | Answer::Now => self.acknowledge(send),
        }
        self.push(now, send);
        if self.sender.has_finished() && self.receiver.is_finished() {
            self.stage = Stage::Lingering { until: now + LINGER_MS };
        }
    }

    /// Linux tells of a broken pipe and not of a reset when the peer had ended its side before.
    fn fail(&mut self, end: End) {
        self.stage = Stage::Over(end);
        self.untold = (!self.receiver.is_finished()).then_some(end);
    }

    pub fn has_untold_failure(&self) -> bool {
        self.untold.is_some()
    }

    pub fn take_failure(&mut self) -> Option<End> {
        self.untold.take()
    }

    fn is_abandoned(&self) -> bool {
        self.receiver.is_stopped() && !self.sender.takes_more()
    }

    fn reset(&mut self, send: &mut impl FnMut(&Segment)) {
        send(&self.segment(self.sender.next(), Flags::RST | Flags::ACK, &[]));
        self.stage = Stage::Over(End::Finished);
    }

    pub fn has_peer_ended_and_own(&self) -> [bool; 2] {
        let is_over = matches!(self.stage, Stage::Over(_) | Stage::Lingering { .. });
        [self.receiver.has_no_more(), self.sender.has_finished()].map(|has_ended| has_ended || is_over)
    }

    fn receive_answer(&mut self, segment: &Segment, now: u64, send: &mut impl FnMut(&Segment)) {
        let is_ours = segment.flags.has(Flags::ACK) && segment.acknowledged == self.sender.first();
        if !is_ours {
            return;
        }
        if segment.flags.has(Flags::RST) {
            self.fail(End::Refused);
        } else if segment.flags.has(Flags::SYN) {
            self.agreed = Agreed::with(&segment.options);
            self.receiver = self.agreed.receiver(segment.sequence.plus(1));
            self.sender = Sender::new(self.sender.first(), segment.window.into());
            self.apply_rules();
            self.stage = Stage::Open;
            self.acknowledge(send);
            self.push(now, send);
        }
    }

    pub fn tick(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        self.answer_if_owed(send);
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
                    self.fail(End::TimedOut);
                } else {
                    self.send_with(|sender, send| sender.start_again(now, send), send);
                }
            }
            Stage::Open => self.look_after_peer(now, send),
            _ => {}
        }
    }

    fn look_after_peer(&mut self, now: u64, send: &mut impl FnMut(&Segment)) {
        let is_too_long = |ms| self.sender.waits_since().is_some_and(|since| now.saturating_sub(since) >= ms);
        if self.rules.longest_without_answer_ms.is_some_and(is_too_long) {
            return self.fail(End::TimedOut);
        }
        if self.sender.has_held_back_long_enough(now) {
            return self.push(now, send);
        }
        let Some(Questions { after_ms, every_ms, most }) = self.rules.questions else { return };
        let next_at = self.heard_at.saturating_add(after_ms).saturating_add(every_ms.saturating_mul(self.asked.into()));
        if now < next_at || !self.sender.is_idle() {
            return;
        }
        if self.asked >= most {
            send(&self.segment(self.sender.next(), Flags::RST | Flags::ACK, &[]));
            return self.fail(End::TimedOut);
        }
        self.asked += 1;
        // A peer answers what it has seen before, and one byte back is always that.
        let seen = Sequence(self.sender.next().0.wrapping_sub(1));
        send(&self.segment(seen, Flags::ACK, &[]));
    }

    pub fn write(&mut self, data: &[u8], now: u64, send: &mut impl FnMut(&Segment)) -> usize {
        if !self.takes_data() {
            return 0;
        }
        let len = self.sender.add(data);
        self.push(now, send);
        len
    }

    pub fn look(&self, out: &mut [u8]) -> Read {
        match self.receiver.look(out) {
            0 if self.is_readable() => Read::End,
            0 => Read::Nothing,
            len => Read::Data(len),
        }
    }

    pub fn read(&mut self, out: &mut [u8], send: &mut impl FnMut(&Segment)) -> Read {
        let len = self.receiver.read(out);
        if len == 0 {
            return if self.is_readable() { Read::End } else { Read::Nothing };
        }
        if self.receiver.has_much_more_room() && self.is_open() {
            self.acknowledge(send);
        }
        Read::Data(len)
    }

    /// RFC 2525, 2.17: a peer must hear that what it sent was never read.
    pub fn close(&mut self, how: Close, now: u64, send: &mut impl FnMut(&Segment)) {
        if (how == Close::AtOnce || self.unread() > 0) && self.is_open() {
            return self.reset(send);
        }
        self.stop_reading();
        self.close_after_sending(now, send);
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
