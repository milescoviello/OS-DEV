use alloc::vec::Vec;

use crate::Address;

pub const FAMILY: u16 = 16;
pub const LARGEST_ANSWER: usize = 16 * 1024;

const HEADER: usize = 16;
const ERROR: u16 = 2;
const DONE: u16 = 3;
const NEW_LINK: u16 = 16;
const GET_LINK: u16 = 18;
const NEW_ADDRESS: u16 = 20;
const GET_ADDRESS: u16 = 22;
const NEW_ROUTE: u16 = 24;
const GET_ROUTE: u16 = 26;
const GET_NEIGHBOUR: u16 = 30;
const GET_RULE: u16 = 34;

const HAS_MORE: u16 = 0x2;
const WANTS_RESULT: u16 = 0x4;
const WANTS_ALL: u16 = 0x300;

const NOT_SUPPORTED: i32 = -95;
const NO_DEVICE: i32 = -19;
const UNREACHABLE: i32 = -101;
const BAD_MESSAGE: i32 = -22;

const INTERNET: u8 = 2;
const INTERNET_6: u8 = 10;
const MAIN_TABLE: u8 = 254;
const BY_KERNEL: u8 = 2;
const BY_LEASE: u8 = 16;
const ON_LINK: u8 = 253;
const UNICAST: u8 = 1;
const HOST_SCOPE: u8 = 254;

pub struct Link {
    pub index: u32,
    pub name: &'static str,
    pub is_loop: bool,
    pub is_up: bool,
    pub mtu: u32,
    pub address: [u8; 6],
    pub own: Address,
    pub prefix: u8,
    pub bytes_and_frames_in_and_out: [u64; 4],
}

pub struct Facts<'a> {
    pub links: &'a [Link],
    pub gateway: Option<Address>,
}

struct Question<'a> {
    kind: u16,
    flags: u16,
    number: u32,
    whole: &'a [u8],
}

impl Question<'_> {
    fn body(&self) -> &[u8] {
        &self.whole[HEADER..]
    }

    fn attribute(&self, fixed: usize, wanted: u16) -> Option<&[u8]> {
        let mut rest = self.body().get(fixed..)?;
        loop {
            let len = usize::from(u16::from_le_bytes(*rest.first_chunk()?));
            let kind = u16::from_le_bytes(*rest.get(2..)?.first_chunk()?);
            let value = rest.get(4..len)?;
            if kind == wanted {
                return Some(value);
            }
            rest = rest.get(len.next_multiple_of(4)..)?;
        }
    }
}

struct Answer {
    out: Vec<u8>,
    flags: u16,
    number: u32,
    to: u32,
}

impl Answer {
    fn message(&mut self, kind: u16) -> Message<'_> {
        Message::new(&mut self.out, kind, self.flags, self.number, self.to)
    }
}

struct Message<'a> {
    out: &'a mut Vec<u8>,
    start: usize,
}

impl<'a> Message<'a> {
    fn new(out: &'a mut Vec<u8>, kind: u16, flags: u16, number: u32, to: u32) -> Self {
        let start = out.len();
        out.extend([0; 4]);
        out.extend(kind.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend(number.to_le_bytes());
        out.extend(to.to_le_bytes());
        Self { out, start }
    }

    fn add(self, bytes: &[u8]) -> Self {
        self.out.extend_from_slice(bytes);
        self
    }

    fn attribute(self, kind: u16, value: &[u8]) -> Self {
        self.out.extend((value.len() as u16 + 4).to_le_bytes());
        self.out.extend(kind.to_le_bytes());
        self.out.extend_from_slice(value);
        self.out.resize(self.out.len().next_multiple_of(4), 0);
        self
    }

    fn number(self, kind: u16, value: u32) -> Self {
        self.attribute(kind, &value.to_le_bytes())
    }

    fn text(self, kind: u16, text: &str) -> Self {
        let mut bytes = Vec::from(text);
        bytes.push(0);
        self.attribute(kind, &bytes)
    }
}

impl Drop for Message<'_> {
    fn drop(&mut self) {
        let len = (self.out.len() - self.start) as u32;
        self.out[self.start..self.start + 4].copy_from_slice(&len.to_le_bytes());
    }
}

const ADDRESS: u16 = 1;
const FLAGS: u16 = 8;
const PERMANENT: u32 = 0x80;

impl Link {
    fn flags(&self) -> u32 {
        const IS_UP: u32 = 1 | 1 << 6 | 1 << 16;
        const BROADCASTS: u32 = 1 << 1 | 1 << 12;
        const IS_LOOP: u32 = 1 << 3;
        let kind = if self.is_loop { IS_LOOP } else { BROADCASTS };
        kind | if self.is_up { IS_UP } else { 1 }
    }

    fn describe(&self, message: Message) {
        const LOOP: u16 = 772;
        const ETHERNET: u16 = 1;
        const ADDRESS: u16 = 1;
        const BROADCAST: u16 = 2;
        const NAME: u16 = 3;
        const MTU: u16 = 4;
        const QUEUE: u16 = 6;
        const QUEUE_LEN: u16 = 13;
        const STATE: u16 = 16;
        const MODE: u16 = 17;
        const STATISTICS: u16 = 23;
        const GROUP: u16 = 27;
        const CARRIER: u16 = 33;
        const STATISTICS_LEN: usize = 24;
        let kind = if self.is_loop { LOOP } else { ETHERNET };
        let state = match (self.is_loop, self.is_up) {
            (true, _) => 0,
            (false, true) => 6,
            (false, false) => 2,
        };
        let [bytes_in, frames_in, bytes_out, frames_out] = self.bytes_and_frames_in_and_out;
        let mut statistics = [[0; 8]; STATISTICS_LEN];
        for (place, count) in statistics.iter_mut().zip([frames_in, frames_out, bytes_in, bytes_out]) {
            *place = count.to_le_bytes();
        }
        let broadcast = if self.is_loop { [0; 6] } else { [0xFF; 6] };
        message
            .add(&[0; 2])
            .add(&kind.to_le_bytes())
            .add(&self.index.to_le_bytes())
            .add(&self.flags().to_le_bytes())
            .add(&[0; 4])
            .text(NAME, self.name)
            .number(QUEUE_LEN, 1000)
            .attribute(STATE, &[state])
            .attribute(MODE, &[0])
            .number(MTU, self.mtu)
            .number(GROUP, 0)
            .attribute(CARRIER, &[self.is_up.into()])
            .text(QUEUE, "noqueue")
            .attribute(ADDRESS, &self.address)
            .attribute(BROADCAST, &broadcast)
            .attribute(STATISTICS, statistics.as_flattened());
    }

    fn describe_address_6(&self, message: Message) {
        const WHOLE: u8 = 128;
        message
            .add(&[INTERNET_6, WHOLE, PERMANENT as u8, HOST_SCOPE])
            .add(&self.index.to_le_bytes())
            .attribute(ADDRESS, &Address::THIS_COMPUTER_6.to_6())
            .number(FLAGS, PERMANENT);
    }

    fn describe_address(&self, message: Message) {
        const LOCAL: u16 = 2;
        const LABEL: u16 = 3;
        const BROADCAST: u16 = 4;
        let Address(own) = self.own;
        let scope = if self.is_loop { HOST_SCOPE } else { 0 };
        let rest = u32::MAX.checked_shr(self.prefix.into()).unwrap_or(0);
        let last = (u32::from_be_bytes(own) | rest).to_be_bytes();
        let message = message
            .add(&[INTERNET, self.prefix, PERMANENT as u8, scope])
            .add(&self.index.to_le_bytes())
            .attribute(ADDRESS, &own)
            .attribute(LOCAL, &own);
        let message = if self.is_loop { message } else { message.attribute(BROADCAST, &last) };
        message.text(LABEL, self.name).number(FLAGS, PERMANENT);
    }
}

struct Route {
    to: Option<(Address, u8)>,
    is_for_one: bool,
    gateway: Option<Address>,
    link: u32,
    from: Address,
}

impl Route {
    fn describe(&self, message: Message) {
        const TO: u16 = 1;
        const LINK: u16 = 4;
        const GATEWAY: u16 = 5;
        const FROM: u16 = 7;
        const CACHE: u16 = 12;
        const TABLE: u16 = 15;
        const USER: u16 = 25;
        const TO_THIS_COMPUTER: u8 = 2;
        const FOR_ONE: [u8; 4] = 0x200_u32.to_le_bytes();
        let (by, scope) = if self.gateway.is_some() { (BY_LEASE, 0) } else { (BY_KERNEL, ON_LINK) };
        let is_inside = self.to.is_some_and(|(to, _)| to.is_loopback() || to == self.from);
        let (by, scope) = if self.is_for_one { (0, 0) } else { (by, scope) };
        let kind = if is_inside { TO_THIS_COMPUTER } else { UNICAST };
        let len = self.to.map_or(0, |(_, len)| len);
        let mut message = message
            .add(&[INTERNET, len, 0, 0, MAIN_TABLE, by, scope, kind])
            .add(if self.is_for_one { &FOR_ONE } else { &[0; 4] })
            .number(TABLE, MAIN_TABLE.into());
        if let Some((Address(to), _)) = self.to {
            message = message.attribute(TO, &to);
        }
        if let Some(Address(gateway)) = self.gateway {
            message = message.attribute(GATEWAY, &gateway);
        }
        let Address(from) = self.from;
        let message = message.number(LINK, self.link).attribute(FROM, &from);
        if self.is_for_one {
            message.number(USER, 0).attribute(CACHE, &[0; 32]);
        }
    }
}

impl Facts<'_> {
    fn routes(&self) -> impl Iterator<Item = Route> {
        let card = self.links.iter().find(|link| !link.is_loop && link.own != Address([0; 4]));
        let others = card.and_then(|card| {
            let gateway = Some(self.gateway?);
            Some(Route { to: None, is_for_one: false, gateway, link: card.index, from: card.own })
        });
        let near = card.map(|card| Route {
            to: Some((card.own.masked(card.prefix), card.prefix)),
            is_for_one: false,
            gateway: None,
            link: card.index,
            from: card.own,
        });
        others.into_iter().chain(near)
    }

    fn route_to(&self, to: Address) -> Option<Route> {
        let has = |link: &&Link| to.masked(link.prefix) == link.own.masked(link.prefix);
        let to_one = Some((to, 32));
        if let Some(link) = self.links.iter().find(has) {
            return Some(Route { to: to_one, is_for_one: true, gateway: None, link: link.index, from: link.own });
        }
        let others = self.routes().find(|route| route.to.is_none())?;
        Some(Route { to: to_one, is_for_one: true, ..others })
    }
}

impl Address {
    fn masked(self, prefix: u8) -> Self {
        let mask = !u32::MAX.checked_shr(prefix.into()).unwrap_or(0);
        Self((u32::from_be_bytes(self.0) & mask).to_be_bytes())
    }
}

fn questions(mut data: &[u8]) -> impl Iterator<Item = Question<'_>> {
    core::iter::from_fn(move || {
        let word = |at: usize| Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?));
        let whole = data.get(..word(0)? as usize).filter(|whole| whole.len() >= HEADER)?;
        let (kinds, number) = (word(4)?, word(8)?);
        data = data.get(whole.len().next_multiple_of(4)..).unwrap_or_default();
        Some(Question { kind: kinds as u16, flags: (kinds >> 16) as u16, number, whole })
    })
}

fn answer_one(question: &Question, facts: &Facts, answer: &mut Answer) -> Result<bool, i32> {
    const TO: u16 = 1;
    const NAME: u16 = 3;
    let wants_all = question.flags & WANTS_ALL != 0;
    let family = question.body().first().copied().unwrap_or(0);
    answer.flags = if wants_all { HAS_MORE } else { 0 };
    match question.kind {
        GET_LINK => {
            let index =
                question.body().get(4..8).and_then(<[u8]>::first_chunk).map_or(0, |index| u32::from_le_bytes(*index));
            let name =
                question.attribute(16, NAME).map(|name| name.split(|&byte| byte == 0).next().unwrap_or_default());
            let is_meant =
                |link: &&Link| wants_all || link.index == index || index == 0 && Some(link.name.as_bytes()) == name;
            let mut found = facts.links.iter().filter(is_meant).peekable();
            found.peek().ok_or(NO_DEVICE)?;
            found.for_each(|link| link.describe(answer.message(NEW_LINK)));
        }
        GET_ADDRESS => {
            if family != INTERNET_6 {
                let with_address = facts.links.iter().filter(|link| link.own != Address::NONE);
                with_address.for_each(|link| link.describe_address(answer.message(NEW_ADDRESS)));
            }
            if family != INTERNET {
                let inside = facts.links.iter().filter(|link| link.is_loop);
                inside.for_each(|link| link.describe_address_6(answer.message(NEW_ADDRESS)));
            }
        }
        GET_ROUTE if family == INTERNET_6 => return if wants_all { Ok(true) } else { Err(UNREACHABLE) },
        GET_ROUTE if wants_all => facts.routes().for_each(|route| route.describe(answer.message(NEW_ROUTE))),
        GET_ROUTE => {
            let to = question.attribute(12, TO).and_then(|to| to.first_chunk()).ok_or(BAD_MESSAGE)?;
            facts.route_to(Address(*to)).ok_or(UNREACHABLE)?.describe(answer.message(NEW_ROUTE));
        }
        GET_NEIGHBOUR | GET_RULE if wants_all => {}
        _ => return Err(NOT_SUPPORTED),
    }
    Ok(wants_all)
}

pub fn answers(data: &[u8], facts: &Facts, to: u32) -> impl Iterator<Item = Vec<u8>> {
    questions(data).filter_map(move |question| {
        let mut answer = Answer { out: Vec::new(), flags: 0, number: question.number, to };
        match answer_one(&question, facts, &mut answer) {
            Ok(true) => drop(answer.message(DONE).add(&[0; 4])),
            Ok(false) if question.flags & WANTS_RESULT == 0 => {}
            Ok(false) => drop(answer.message(ERROR).add(&[0; 4]).add(&question.whole[..HEADER])),
            Err(code) => {
                answer.out.clear();
                answer.flags = 0;
                drop(answer.message(ERROR).add(&code.to_le_bytes()).add(question.whole));
            }
        }
        (!answer.out.is_empty()).then_some(answer.out)
    })
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const LINKS: [Link; 2] = [
        Link {
            index: 1,
            name: "lo",
            is_loop: true,
            is_up: true,
            mtu: 65536,
            address: [0; 6],
            own: Address([127, 0, 0, 1]),
            prefix: 8,
            bytes_and_frames_in_and_out: [0; 4],
        },
        Link {
            index: 2,
            name: "eth0",
            is_loop: false,
            is_up: true,
            mtu: 1500,
            address: [2, 0, 0, 0, 0, 7],
            own: Address([192, 0, 2, 9]),
            prefix: 26,
            bytes_and_frames_in_and_out: [1000, 10, 2000, 20],
        },
    ];
    const FACTS: Facts = Facts { links: &LINKS, gateway: Some(Address([192, 0, 2, 1])) };

    fn ask(kind: u16, flags: u16, body: &[u8]) -> Vec<u8> {
        let mut question = Vec::new();
        drop(Message::new(&mut question, kind, flags | 1, 77, 0).add(body));
        let mut all = answers(&question, &FACTS, 5);
        let answer = all.next().unwrap();
        assert!(all.next().is_none());
        answer
    }

    fn kinds(answer: &[u8]) -> Vec<u16> {
        questions(answer).map(|message| message.kind).collect()
    }

    #[test]
    fn a_program_gets_every_card_and_then_the_end() {
        let answer = ask(GET_LINK, WANTS_ALL, &[0; 16]);
        assert_eq!(kinds(&answer), [NEW_LINK, NEW_LINK, DONE]);
        let card = questions(&answer).nth(1).unwrap();
        assert_eq!((card.number, card.flags), (77, HAS_MORE));
        assert_eq!(card.body()[4..8], [2, 0, 0, 0]);
        assert_eq!(card.attribute(16, 3), Some(&b"eth0\0"[..]));
        assert_eq!(card.attribute(16, 1), Some(&LINKS[1].address[..]));
        assert_eq!(card.attribute(16, 23).map(|counts| counts[..8].to_vec()), Some(10u64.to_le_bytes().to_vec()));
        let one = ask(GET_LINK, 0, &[0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(kinds(&one), [NEW_LINK]);
        let by_name = [&[0; 16][..], &[9, 0, 3, 0], b"eth0\0", &[0; 3]].concat();
        assert_eq!(kinds(&ask(GET_LINK, WANTS_RESULT, &by_name)), [NEW_LINK, ERROR]);
    }

    #[test]
    fn addresses_and_routes_have_their_masks() {
        let answer = ask(GET_ADDRESS, WANTS_ALL, &[0; 8]);
        let card = questions(&answer).nth(1).unwrap();
        assert_eq!(card.body()[..8], [2, 26, 0x80, 0, 2, 0, 0, 0]);
        assert_eq!(card.attribute(8, 4), Some(&[192, 0, 2, 63][..]));
        let answer = ask(GET_ROUTE, WANTS_ALL, &[0; 12]);
        assert_eq!(kinds(&answer), [NEW_ROUTE, NEW_ROUTE, DONE]);
        let routes: Vec<_> = questions(&answer).take(2).collect();
        assert_eq!((routes[0].body()[1], routes[0].attribute(12, 5)), (0, Some(&[192, 0, 2, 1][..])));
        assert_eq!((routes[1].body()[1], routes[1].attribute(12, 1)), (26, Some(&[192, 0, 2, 0][..])));
    }

    #[test]
    fn a_route_is_found_for_one_address() {
        let route = |to: [u8; 4]| {
            let answer = ask(GET_ROUTE, 0, &[&[2, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 1, 0][..], &to].concat());
            let message = questions(&answer).next().unwrap();
            (message.attribute(12, 5).map(<[u8]>::to_vec), message.attribute(12, 4).map(<[u8]>::to_vec))
        };
        assert_eq!(route([192, 0, 2, 40]), (None, Some(vec![2, 0, 0, 0])));
        assert_eq!(route([198, 51, 100, 1]), (Some(vec![192, 0, 2, 1]), Some(vec![2, 0, 0, 0])));
        assert_eq!(route([127, 0, 0, 1]), (None, Some(vec![1, 0, 0, 0])));
    }

    #[test]
    fn what_is_not_there_is_an_error_and_not_an_empty_answer() {
        let code = |answer: Vec<u8>| i32::from_le_bytes(answer[16..20].try_into().unwrap());
        assert_eq!(code(ask(16, 0, &[0; 16])), NOT_SUPPORTED);
        assert_eq!(code(ask(GET_LINK, 0, &[0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])), NO_DEVICE);
        assert_eq!(code(ask(GET_ROUTE, 0, &[0; 12])), BAD_MESSAGE);
        assert_eq!(answers(&[1, 2, 3], &FACTS, 5).count(), 0);
        assert_eq!(answers(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &FACTS, 5).count(), 0);
    }
}
