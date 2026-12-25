use core::ops::Range;

pub const STREAM: u32 = 1;
pub const TWO_CHANNELS_OF_16_BITS_AT_48_KHZ: u32 = 0x0011;

const GET: u32 = 0xF0000;
const SET_STREAM: u32 = 0x70600;
const SET_PIN: u32 = 0x70700;
const SET_AMPLIFIER_POWER: u32 = 0x70C00;
const SET_POWER: u32 = 0x70500;
const SET_FORMAT: u32 = 0x20000;
const SET_VOLUME: u32 = 0x30000;

const MAKER: u32 = 0x00;
const NODES: u32 = 0x04;
const GROUP_KIND: u32 = 0x05;
const NODE_KIND: u32 = 0x09;
const PIN_FEATURES: u32 = 0x0C;

const ROOT: u8 = 0;
const IS_AUDIO: u32 = 1;
const CONVERTER: u32 = 0;
const PIN: u32 = 4;
const CAN_PUT_OUT: u32 = 1 << 4;
const HAS_AMPLIFIER: u32 = 1 << 16;
const PUTS_OUT: u32 = 1 << 6;
const DRIVES_HEADPHONES: u32 = 1 << 7;
const LOUDEST_BOTH_SIDES: u32 = 0xB07F;
const FULL_POWER: u32 = 0;
const AMPLIFIER_ON: u32 = 1 << 1;

pub trait Codec {
    fn ask(&mut self, node: u8, command: u32) -> u32;

    fn get(&mut self, node: u8, what: u32) -> u32 {
        self.ask(node, GET | what)
    }

    fn maker(&mut self) -> u32 {
        self.get(ROOT, MAKER)
    }

    fn kind_of(&mut self, node: u8) -> u32 {
        self.get(node, NODE_KIND) >> 20 & 15
    }

    fn nodes_of(&mut self, node: u8) -> Range<u8> {
        let [count, _, first, _] = self.get(node, NODES).to_le_bytes();
        first..first.saturating_add(count)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub converter: u8,
    pub pin: u8,
}

pub fn find_output(codec: &mut impl Codec) -> Option<Output> {
    let group = codec.nodes_of(ROOT).find(|&group| codec.get(group, GROUP_KIND) & 0x7F == IS_AUDIO)?;
    codec.ask(group, SET_POWER | FULL_POWER);
    let mut nodes = codec.nodes_of(group);
    let converter = nodes.clone().find(|&node| codec.kind_of(node) == CONVERTER)?;
    let pin = nodes.find(|&node| codec.kind_of(node) == PIN && codec.get(node, PIN_FEATURES) & CAN_PUT_OUT != 0)?;
    Some(Output { converter, pin })
}

pub fn turn_on(codec: &mut impl Codec, output: &Output) {
    let &Output { converter, pin } = output;
    codec.ask(converter, SET_FORMAT | TWO_CHANNELS_OF_16_BITS_AT_48_KHZ);
    codec.ask(converter, SET_STREAM | STREAM << 4);
    codec.ask(converter, SET_VOLUME | LOUDEST_BOTH_SIDES);
    codec.ask(pin, SET_VOLUME | LOUDEST_BOTH_SIDES);
    codec.ask(pin, SET_POWER | FULL_POWER);
    codec.ask(pin, SET_PIN | PUTS_OUT | DRIVES_HEADPHONES);
    if codec.get(pin, PIN_FEATURES) & HAS_AMPLIFIER != 0 {
        codec.ask(pin, SET_AMPLIFIER_POWER | AMPLIFIER_ON);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<(u8, u32)>);

    const GROUP: u8 = 1;

    impl Codec for Fake {
        fn ask(&mut self, node: u8, command: u32) -> u32 {
            match (node, command & 0xFF) {
                _ if command & GET != GET => {
                    self.0.push((node, command));
                    0
                }
                (ROOT, NODES) => 0x0001_0001,
                (GROUP, NODES) => 0x0002_0006,
                (GROUP, GROUP_KIND) => 0x101,
                (2, NODE_KIND) => 1 << 20,
                (3 | 7, NODE_KIND) => CONVERTER << 20,
                (4..=6, NODE_KIND) => PIN << 20,
                (5, PIN_FEATURES) => CAN_PUT_OUT | HAS_AMPLIFIER,
                (6, PIN_FEATURES) => CAN_PUT_OUT,
                _ => 0,
            }
        }
    }

    #[test]
    fn the_first_converter_plays_through_the_first_pin_that_puts_out() {
        let mut codec = Fake(Vec::new());
        let output = find_output(&mut codec).unwrap();
        assert_eq!(output, Output { converter: 3, pin: 5 });
        turn_on(&mut codec, &output);
        let sent = [
            (1, 0x70500),
            (3, 0x20011),
            (3, 0x70610),
            (3, 0x3B07F),
            (5, 0x3B07F),
            (5, 0x70500),
            (5, 0x707C0),
            (5, 0x70C02),
        ];
        assert_eq!(codec.0, sent);
    }
}
