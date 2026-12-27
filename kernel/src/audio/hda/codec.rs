use core::ops::Range;

use super::super::Direction;

pub const TWO_CHANNELS_OF_16_BITS_AT_48_KHZ: u32 = 0x0011;

const GET: u32 = 0xF0000;
const GET_SOURCES: u32 = 0xF0200;
const GET_PRESENCE: u32 = 0xF0900;
const GET_FIRMWARE_SETTING: u32 = 0xF1C00;
const SET_FORMAT: u32 = 0x20000;
const SET_AMPLIFIER: u32 = 0x30000;
const SET_SOURCE: u32 = 0x70100;
const SET_POWER: u32 = 0x70500;
const SET_STREAM: u32 = 0x70600;
const SET_PIN: u32 = 0x70700;
const SET_AMPLIFIER_POWER: u32 = 0x70C00;

const MAKER: u32 = 0x00;
const NODES: u32 = 0x04;
const GROUP_KIND: u32 = 0x05;
const NODE_FEATURES: u32 = 0x09;
const PIN_FEATURES: u32 = 0x0C;
const INPUT_AMPLIFIER: u32 = 0x0D;
const SOURCE_COUNT: u32 = 0x0E;
const OUTPUT_AMPLIFIER: u32 = 0x12;

const ROOT: u8 = 0;
const IS_AUDIO: u32 = 1;
const FULL_POWER: u32 = 0;

const HAS_INPUT_AMPLIFIER: u32 = 1 << 1;
const HAS_OUTPUT_AMPLIFIER: u32 = 1 << 2;
const HAS_OWN_AMPLIFIER_FEATURES: u32 = 1 << 3;
const HAS_SOURCES: u32 = 1 << 8;
const HAS_POWER: u32 = 1 << 10;

const TELLS_PRESENCE: u32 = 1 << 2;
const CAN_DRIVE_HEADPHONES: u32 = 1 << 3;
const CAN_PUT_OUT: u32 = 1 << 4;
const CAN_TAKE_IN: u32 = 1 << 5;
const CAN_GIVE_80_PERCENT: u32 = 1 << 12;
const CAN_GIVE_50_PERCENT: u32 = 1 << 9;
const HAS_AMPLIFIER_POWER: u32 = 1 << 16;

const GIVES_50_PERCENT: u32 = 1;
const GIVES_80_PERCENT: u32 = 4;
const TAKES_IN: u32 = 1 << 5;
const PUTS_OUT: u32 = 1 << 6;
const DRIVES_HEADPHONES: u32 = 1 << 7;
const AMPLIFIER_ON: u32 = 1 << 1;
const IS_PRESENT: u32 = 1 << 31;

const OF_OUTPUT: u32 = 1 << 15;
const OF_INPUT: u32 = 1 << 14;
const BOTH_SIDES: u32 = 3 << 12;
const MUTED: u32 = 1 << 7;
const MOST_SOURCES: usize = 32;
const MOST_HOPS: usize = 5;

/// A microphone gives a few millivolts, and with 0 dB speech is hard to hear.
const MICROPHONE_BOOST_DB: u32 = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Player,
    Recorder,
    Between,
    Mixer,
    Pin,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Plug {
    Digital,
    Line,
    Headphones,
    Speaker,
    LineIn,
    JackMicrophone,
    Microphone,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Way {
    hops: [Hop; MOST_HOPS],
    len: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Hop {
    node: u8,
    index: u8,
    source: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub plug: Plug,
    pub pin: u8,
    pub converter: u8,
    pub tells_presence: bool,
    way: Way,
}

struct Sources {
    nodes: [u8; MOST_SOURCES],
    len: usize,
}

pub trait Codec {
    fn ask(&mut self, node: u8, command: u32) -> u32;

    fn get(&mut self, node: u8, what: u32) -> u32 {
        self.ask(node, GET | what)
    }

    fn maker(&mut self) -> u32 {
        self.get(ROOT, MAKER)
    }

    fn nodes_of(&mut self, node: u8) -> Range<u8> {
        let [count, _, first, _] = self.get(node, NODES).to_le_bytes();
        first..first.saturating_add(count)
    }

    fn group(&mut self) -> Option<u8> {
        self.nodes_of(ROOT).find(|&group| self.get(group, GROUP_KIND) & 0x7F == IS_AUDIO)
    }
}

fn features(codec: &mut impl Codec, node: u8) -> u32 {
    codec.get(node, NODE_FEATURES)
}

fn kind_of(codec: &mut impl Codec, node: u8) -> NodeKind {
    match features(codec, node) >> 20 & 15 {
        0 => NodeKind::Player,
        1 => NodeKind::Recorder,
        2 => NodeKind::Mixer,
        3 => NodeKind::Between,
        4 => NodeKind::Pin,
        _ => NodeKind::Other,
    }
}

impl Sources {
    /// With its highest bit set, an entry stands for all the nodes from the one before it.
    fn of(codec: &mut impl Codec, node: u8) -> Self {
        let mut all = Self { nodes: [0; MOST_SOURCES], len: 0 };
        if features(codec, node) & HAS_SOURCES == 0 {
            return all;
        }
        let count = codec.get(node, SOURCE_COUNT);
        let (is_long, count) = (count & 0x80 != 0, count & 0x7F);
        let (per_answer, bits) = if is_long { (2, 16) } else { (4, 8) };
        let mut before = 0u8;
        for index in 0..count {
            let answer = codec.ask(node, GET_SOURCES | (index / per_answer * per_answer));
            let entry = answer >> (index % per_answer * bits) & ((1 << bits) - 1);
            let is_range = entry >> (bits - 1) != 0;
            let source = if is_long { entry as u8 } else { entry as u8 & 0x7F };
            let first = if is_range { before.saturating_add(1) } else { source };
            (first..=source).for_each(|source| all.add(source));
            before = source;
        }
        all
    }

    fn add(&mut self, node: u8) {
        if let Some(place) = self.nodes.get_mut(self.len) {
            *place = node;
            self.len += 1;
        }
    }

    fn all(&self) -> &[u8] {
        &self.nodes[..self.len]
    }
}

impl Way {
    fn hops(&self) -> &[Hop] {
        &self.hops[..self.len]
    }

    fn follow<C: Codec>(&mut self, codec: &mut C, node: u8, most: usize, is_end: &impl Fn(&mut C, u8) -> bool) -> bool {
        let sources = Sources::of(codec, node);
        for (index, &source) in sources.all().iter().enumerate() {
            let at = self.len;
            self.hops[at] = Hop { node, index: index as u8, source };
            self.len += 1;
            if is_end(codec, source) {
                return true;
            }
            let goes_on = matches!(kind_of(codec, source), NodeKind::Mixer | NodeKind::Between);
            if goes_on && self.len < most && self.follow(codec, source, most, is_end) {
                return true;
            }
            self.len = at;
        }
        false
    }

    fn shortest<C: Codec>(codec: &mut C, from: u8, is_end: impl Fn(&mut C, u8) -> bool) -> Option<Self> {
        (1..=MOST_HOPS).find_map(|most| {
            let mut way = Self::default();
            way.follow(codec, from, most, &is_end).then_some(way)
        })
    }

    fn end(&self) -> u8 {
        self.hops().last().map_or(0, |hop| hop.source)
    }
}

fn plug_of(codec: &mut impl Codec, pin: u8) -> Option<(Plug, bool)> {
    const NOTHING: u32 = 1;
    const BUILT_IN: u32 = 2;
    const TELLS_NOTHING: u32 = 1 << 8;
    let setting = codec.ask(pin, GET_FIRMWARE_SETTING);
    let (connection, device) = (setting >> 30, setting >> 20 & 15);
    if connection == NOTHING {
        return None;
    }
    let plug = match device {
        0 => Plug::Line,
        1 => Plug::Speaker,
        2 => Plug::Headphones,
        4 | 5 => Plug::Digital,
        8 => Plug::LineIn,
        10 if connection == BUILT_IN => Plug::Microphone,
        10 => Plug::JackMicrophone,
        _ => return None,
    };
    let can_tell = codec.get(pin, PIN_FEATURES) & TELLS_PRESENCE != 0;
    Some((plug, connection != BUILT_IN && can_tell && setting & TELLS_NOTHING == 0))
}

impl Plug {
    const fn direction(self) -> Direction {
        match self {
            Self::Digital | Self::Line | Self::Headphones | Self::Speaker => Direction::Out,
            Self::LineIn | Self::JackMicrophone | Self::Microphone => Direction::In,
        }
    }
}

impl Route {
    fn out_of(codec: &mut impl Codec, pin: u8, used: &[Option<Self>]) -> Option<Self> {
        let (plug, tells_presence) = plug_of(codec, pin)?;
        if plug.direction() != Direction::Out || codec.get(pin, PIN_FEATURES) & CAN_PUT_OUT == 0 {
            return None;
        }
        let is_player = |codec: &mut _, node| kind_of(codec, node) == NodeKind::Player;
        let is_free = |node| !used.iter().flatten().any(|route| route.converter == node);
        let way = Way::shortest(codec, pin, |codec, node| is_player(codec, node) && is_free(node))
            .or_else(|| Way::shortest(codec, pin, is_player))?;
        Some(Self { plug, pin, converter: way.end(), tells_presence, way })
    }

    fn into(codec: &mut impl Codec, pin: u8, nodes: Range<u8>) -> Option<Self> {
        let (plug, tells_presence) = plug_of(codec, pin)?;
        if plug.direction() != Direction::In || codec.get(pin, PIN_FEATURES) & CAN_TAKE_IN == 0 {
            return None;
        }
        nodes.into_iter().find_map(|converter| {
            let is_recorder = kind_of(codec, converter) == NodeKind::Recorder;
            let way = is_recorder.then(|| Way::shortest(codec, converter, |_, node| node == pin))??;
            Some(Self { plug, pin, converter, tells_presence, way })
        })
    }

    pub const fn direction(&self) -> Direction {
        self.plug.direction()
    }

    pub fn is_present(&self, codec: &mut impl Codec) -> bool {
        !self.tells_presence || codec.ask(self.pin, GET_PRESENCE) & IS_PRESENT != 0
    }

    pub fn connect(&self, codec: &mut impl Codec, group: u8, stream: u32) {
        for &Hop { node, index, source } in self.way.hops() {
            turn_on(codec, node);
            turn_on(codec, source);
            let count = Sources::of(codec, node).len as u32;
            let is_mixer = kind_of(codec, node) == NodeKind::Mixer;
            if count > 1 && !is_mixer {
                codec.ask(node, SET_SOURCE | u32::from(index));
            }
            if is_mixer {
                (0..count).filter(|&other| other != u32::from(index)).for_each(|other| {
                    codec.ask(node, SET_AMPLIFIER | OF_INPUT | BOTH_SIDES | other << 8 | MUTED);
                });
            }
            if kind_of(codec, node) != NodeKind::Pin {
                Amplifier::input(codec, group, node).set(codec, node, u32::from(index), 0);
            }
            Amplifier::output(codec, group, node).set(codec, node, 0, 0);
            Amplifier::output(codec, group, source).set(codec, source, 0, 0);
        }
        if self.direction() == Direction::In {
            Amplifier::input(codec, group, self.pin).set(codec, self.pin, 0, self.boost());
        }
        codec.ask(self.converter, SET_FORMAT | TWO_CHANNELS_OF_16_BITS_AT_48_KHZ);
        codec.ask(self.converter, SET_STREAM | stream << 4);
        self.open(codec);
    }

    const fn boost(&self) -> u32 {
        if matches!(self.plug, Plug::LineIn) { 0 } else { MICROPHONE_BOOST_DB }
    }

    pub fn open(&self, codec: &mut impl Codec) {
        let features = codec.get(self.pin, PIN_FEATURES);
        let has = |feature: u32, setting: u32| if features & feature != 0 { setting } else { 0 };
        let setting = match self.direction() {
            Direction::Out => PUTS_OUT | has(CAN_DRIVE_HEADPHONES, DRIVES_HEADPHONES),
            Direction::In if features & CAN_GIVE_80_PERCENT != 0 => TAKES_IN | GIVES_80_PERCENT,
            Direction::In => TAKES_IN | has(CAN_GIVE_50_PERCENT, GIVES_50_PERCENT),
        };
        codec.ask(self.pin, SET_PIN | setting);
        if features & HAS_AMPLIFIER_POWER != 0 {
            codec.ask(self.pin, SET_AMPLIFIER_POWER | AMPLIFIER_ON);
        }
    }

    pub fn close(&self, codec: &mut impl Codec) {
        codec.ask(self.pin, SET_PIN);
    }
}

fn turn_on(codec: &mut impl Codec, node: u8) {
    if features(codec, node) & HAS_POWER != 0 {
        codec.ask(node, SET_POWER | FULL_POWER);
    }
}

struct Amplifier {
    side: u32,
    features: u32,
}

impl Amplifier {
    fn find(codec: &mut impl Codec, group: u8, node: u8, [has, features, side]: [u32; 3]) -> Self {
        let of_node = self::features(codec, node);
        let place = if of_node & HAS_OWN_AMPLIFIER_FEATURES != 0 { node } else { group };
        Self { side, features: if of_node & has != 0 { codec.get(place, features) } else { 0 } }
    }

    fn input(codec: &mut impl Codec, group: u8, node: u8) -> Self {
        Self::find(codec, group, node, [HAS_INPUT_AMPLIFIER, INPUT_AMPLIFIER, OF_INPUT])
    }

    fn output(codec: &mut impl Codec, group: u8, node: u8) -> Self {
        Self::find(codec, group, node, [HAS_OUTPUT_AMPLIFIER, OUTPUT_AMPLIFIER, OF_OUTPUT])
    }

    /// The size of a step is in quarters of a dB, less one.
    fn set(&self, codec: &mut impl Codec, node: u8, index: u32, db: u32) {
        let [at_0_db, last, size, _] = self.features.to_le_bytes().map(|byte| u32::from(byte & 0x7F));
        if self.features != 0 {
            let step = (at_0_db + db * 4 / (size + 1)).min(last);
            codec.ask(node, SET_AMPLIFIER | self.side | BOTH_SIDES | index << 8 | step);
        }
    }
}

pub const MOST_ROUTES: usize = 8;
pub type Routes = [Option<Route>; MOST_ROUTES];

pub fn find_routes(codec: &mut impl Codec, group: u8) -> Routes {
    let mut routes = [None; MOST_ROUTES];
    let nodes = codec.nodes_of(group);
    let mut count = 0;
    for pin in nodes.clone() {
        if count == MOST_ROUTES || kind_of(codec, pin) != NodeKind::Pin {
            continue;
        }
        let route = Route::out_of(codec, pin, &routes).or_else(|| Route::into(codec, pin, nodes.clone()));
        if route.is_some() {
            routes[count] = route;
            count += 1;
        }
    }
    routes
}

pub fn wake(codec: &mut impl Codec, group: u8) {
    codec.ask(group, SET_POWER | FULL_POWER);
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: u8 = 1;
    const TWO_SOURCES: &[u8] = &[12, 13];

    struct Node {
        number: u8,
        features: u32,
        pin: u32,
        setting: u32,
        sources: &'static [u8],
    }

    const fn node(number: u8, kind: u32, features: u32, sources: &'static [u8]) -> Node {
        let has_sources = if sources.is_empty() { 0 } else { HAS_SOURCES };
        Node { number, features: kind << 20 | features | has_sources, pin: 0, setting: 0, sources }
    }

    const fn pin(number: u8, features: u32, setting: u32, sources: &'static [u8]) -> Node {
        Node { pin: features, setting, ..node(number, 4, HAS_OUTPUT_AMPLIFIER | HAS_INPUT_AMPLIFIER, sources) }
    }

    const NODES_OF_A_LAPTOP: [Node; 12] = [
        node(2, 0, HAS_OUTPUT_AMPLIFIER | HAS_POWER, &[]),
        node(3, 0, HAS_OUTPUT_AMPLIFIER | HAS_POWER, &[]),
        node(8, 1, HAS_INPUT_AMPLIFIER, &[35]),
        node(11, 2, HAS_INPUT_AMPLIFIER, &[24, 25]),
        node(12, 2, HAS_INPUT_AMPLIFIER, &[2, 11]),
        node(13, 2, HAS_INPUT_AMPLIFIER, &[3, 11]),
        node(35, 2, HAS_INPUT_AMPLIFIER, &[24, 0x80 | 25, 18]),
        pin(18, CAN_TAKE_IN, 0x90A6_0130, &[]),
        pin(20, CAN_PUT_OUT | HAS_AMPLIFIER_POWER, 0x9017_0110, TWO_SOURCES),
        pin(24, CAN_TAKE_IN | TELLS_PRESENCE | CAN_GIVE_80_PERCENT, 0x04A1_1020, &[]),
        pin(25, CAN_TAKE_IN, 0x4000_0000, &[]),
        pin(33, CAN_PUT_OUT | CAN_DRIVE_HEADPHONES | TELLS_PRESENCE, 0x0421_101F, TWO_SOURCES),
    ];

    #[derive(Default)]
    struct Fake {
        sent: Vec<(u8, u32)>,
        is_plugged: bool,
    }

    impl Codec for Fake {
        fn ask(&mut self, number: u8, command: u32) -> u32 {
            let own = NODES_OF_A_LAPTOP.iter().find(|node| node.number == number);
            match (command, own) {
                (0xF0004, None) if number == ROOT => 0x0001_0001,
                (0xF0004, None) if number == GROUP => 0x0002_0022,
                (0xF0005, None) => IS_AUDIO,
                (0xF0009, Some(node)) => node.features,
                (0xF000C, Some(node)) => node.pin,
                (0xF000D, _) => 0x8003_1F00 | 7,
                (0xF0012, _) => 0x8002_7F00 | 0x57,
                (0xF000E, Some(node)) => node.sources.len() as u32,
                (0xF1C00, Some(node)) => node.setting,
                (0xF0900, _) => u32::from(self.is_plugged) << 31,
                (GET_SOURCES..0xF0220, Some(node)) => {
                    let first = (command - GET_SOURCES) as usize;
                    let part = node.sources[first..].iter().take(4).enumerate();
                    part.fold(0, |answer, (at, &source)| answer | u32::from(source) << (at * 8))
                }
                (0xF0000.., _) => 0,
                _ => {
                    self.sent.push((number, command));
                    0
                }
            }
        }
    }

    fn routes(codec: &mut Fake) -> Vec<Route> {
        let group = codec.group().unwrap();
        find_routes(codec, group).into_iter().flatten().collect()
    }

    #[test]
    fn a_laptop_plays_through_its_speaker_and_records_with_its_microphone() {
        let mut codec = Fake::default();
        let found = routes(&mut codec);
        let ends: Vec<_> = found.iter().map(|route| (route.plug, route.pin, route.converter)).collect();
        let wanted = [
            (Plug::Microphone, 18, 8),
            (Plug::Speaker, 20, 2),
            (Plug::JackMicrophone, 24, 8),
            (Plug::Headphones, 33, 3),
        ];
        assert_eq!(ends, wanted);
        assert_eq!(found.iter().map(|route| route.tells_presence).collect::<Vec<_>>(), [false, false, true, true]);
        assert!(!found[3].is_present(&mut codec) && found[1].is_present(&mut codec));
        codec.is_plugged = true;
        assert!(found[3].is_present(&mut codec));
    }

    #[test]
    fn a_route_is_opened_from_its_pin_to_its_converter() {
        let mut codec = Fake::default();
        let found = routes(&mut codec);
        found[1].connect(&mut codec, GROUP, 1);
        let to_speaker = [
            (20, 0x70100),
            (20, 0x3B057),
            (2, 0x70500),
            (12, 0x37180),
            (12, 0x37007),
            (2, 0x3B057),
            (2, 0x20011),
            (2, 0x70610),
            (20, 0x70740),
            (20, 0x70C02),
        ];
        assert_eq!(codec.sent, to_speaker);
        codec.sent.clear();
        found[0].connect(&mut codec, GROUP, 2);
        let from_microphone = [
            (8, 0x37007),
            (35, 0x37080),
            (35, 0x37180),
            (35, 0x37207),
            (18, 0x3B057),
            (18, 0x3701B),
            (8, 0x20011),
            (8, 0x70620),
            (18, 0x70720),
        ];
        assert_eq!(codec.sent, from_microphone);
    }
}
