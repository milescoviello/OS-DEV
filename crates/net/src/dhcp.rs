use crate::{Address, Mac, address_at, put, u32_at};

pub const CLIENT_PORT: u16 = 68;
pub const SERVER_PORT: u16 = 67;
pub const LARGEST_MESSAGE: usize = 300;
const OPTIONS: usize = 240;
const MAGIC: u32 = 0x6382_5363;
const TO_EVERYONE: u16 = 0x8000;

const MASK: u8 = 1;
const ROUTER: u8 = 3;
const NAME_SERVER: u8 = 6;
const WANTED_ADDRESS: u8 = 50;
const SECONDS: u8 = 51;
const KIND: u8 = 53;
const SERVER: u8 = 54;
const WANTED_OPTIONS: u8 = 55;
const NOTHING: u8 = 0;
const END: u8 = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Discover = 1,
    Offer = 2,
    Request = 3,
    Confirmed = 5,
    Refused = 6,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub kind: Kind,
    pub address: Address,
    pub server: Option<Address>,
    pub mask: Option<Address>,
    pub router: Option<Address>,
    pub name_server: Option<Address>,
    pub seconds: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub enum Question<'a> {
    Address {
        before: Option<Address>,
    },
    Offered(&'a Lease),
    /// A server that is asked for a new address instead can find the old one in use, by the one who asks.
    MayKeep(Address),
}

pub fn write_message(out: &mut [u8; LARGEST_MESSAGE], mac: Mac, transaction: u32, question: Question) -> usize {
    out.fill(0);
    put(out, 0, &[1, 1, 6]);
    put(out, 4, &transaction.to_be_bytes());
    put(out, 10, &TO_EVERYONE.to_be_bytes());
    if let Question::MayKeep(address) = question {
        put(out, 12, &address.0);
    }
    put(out, 28, &mac);
    put(out, 236, &MAGIC.to_be_bytes());
    let mut len = OPTIONS;
    let mut add = |kind: u8, value: &[u8]| {
        put(out, len, &[kind, value.len() as u8]);
        put(out, len + 2, value);
        len += 2 + value.len();
    };
    let kind = if matches!(question, Question::Address { .. }) { Kind::Discover } else { Kind::Request };
    add(KIND, &[kind as u8]);
    match question {
        Question::Address { before } => before.iter().for_each(|address| add(WANTED_ADDRESS, &address.0)),
        Question::Offered(offer) => {
            add(WANTED_ADDRESS, &offer.address.0);
            add(SERVER, &offer.server.unwrap_or_default().0);
        }
        Question::MayKeep(_) => {}
    }
    add(WANTED_OPTIONS, &[MASK, ROUTER, NAME_SERVER]);
    out[len] = END;
    len + 1
}

fn options(message: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut rest = message.get(OPTIONS..).unwrap_or_default();
    core::iter::from_fn(move || {
        while let [NOTHING, after @ ..] = rest {
            rest = after;
        }
        let (&[kind, len], after) = rest.split_first_chunk().filter(|_| rest[0] != END)?;
        let (value, after) = after.split_at_checked(len.into())?;
        rest = after;
        Some((kind, value))
    })
}

pub fn read_message(message: &[u8], transaction: u32) -> Option<Lease> {
    const FROM_A_SERVER: u8 = 2;
    let is_ours = message.len() >= OPTIONS
        && message[0] == FROM_A_SERVER
        && u32_at(message, 4) == transaction
        && u32_at(message, 236) == MAGIC;
    if !is_ours {
        return None;
    }
    let last = |wanted, is_right: fn(usize) -> bool| {
        options(message).filter(|(kind, value)| *kind == wanted && is_right(value.len())).last().map(|(_, value)| value)
    };
    let address = |wanted| last(wanted, |len| len >= 4).map(|value| address_at(value, 0));
    let kind = match last(KIND, |len| len == 1)? {
        [2] => Kind::Offer,
        [5] => Kind::Confirmed,
        [6] => Kind::Refused,
        _ => return None,
    };
    Some(Lease {
        kind,
        address: address_at(message, 16),
        server: last(SERVER, |len| len == 4).map(|value| address_at(value, 0)),
        mask: address(MASK),
        router: address(ROUTER).filter(|&router| router != Address::NONE),
        name_server: address(NAME_SERVER).filter(|&server| server != Address::NONE),
        seconds: last(SECONDS, |len| len == 4).map(|value| u32_at(value, 0)),
    })
}
