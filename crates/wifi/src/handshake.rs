use alloc::vec::Vec;

use crypto::aes::Aes128;
use crypto::sha1::{Hmac, stretch};

use crate::Address;
use crate::bytes::Bytes;
use crate::frames::Elements;

pub type Key = [u8; 16];

const PAIR: u16 = 1 << 3;
const WANTS_ANSWER: u16 = 1 << 7;
const HAS_CODE: u16 = 1 << 8;
const IS_SECURE: u16 = 1 << 9;
const IS_ENCRYPTED: u16 = 1 << 12;
const AES_AND_SHA1: u16 = 2;
const VERSION: u16 = 7;

const COUNTER: usize = 9;
const NONCE: usize = 17;
const CODE: usize = 81;
const DATA_LEN: usize = 97;
const DATA: usize = 99;

pub fn key_of_password(password: &[u8], name: &[u8]) -> [u8; 32] {
    const ROUNDS: u32 = 4096;
    let mut key = [0; 32];
    stretch(password, name, ROUNDS, &mut key);
    key
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupKey {
    pub index: u8,
    pub key: Key,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub message: Vec<u8>,
    /// To be used from the moment on that the message has left.
    pub pair: Option<Key>,
    pub group: Option<GroupKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoKeyMessage,
    WrongCode,
    OldMessage,
    OtherSecurity,
    NoGroupKey,
}

#[derive(Clone, Copy)]
struct Session {
    nonce: [u8; 32],
    code: Key,
    wrapping: Key,
    pair: Key,
}

pub struct Handshake {
    key: [u8; 32],
    own: Address,
    other: Address,
    nonce: [u8; 32],
    announced: Vec<u8>,
    session: Option<Session>,
    counter: Option<u64>,
    used_pair: Option<Key>,
    used_group: Option<GroupKey>,
}

struct Message<'a> {
    all: &'a [u8],
    information: u16,
    counter: u64,
    nonce: [u8; 32],
    data: &'a [u8],
}

fn read(all: &[u8]) -> Option<Message<'_>> {
    const KEY: u8 = 3;
    const RSN: u8 = 2;
    let number = |at: usize| all.get(at..)?.first_chunk().map(|bytes| u16::from_be_bytes(*bytes));
    if *all.get(1)? != KEY || *all.get(4)? != RSN {
        return None;
    }
    let all = all.get(..4 + usize::from(number(2)?))?;
    let data = all.get(DATA..DATA + usize::from(number(DATA_LEN)?))?;
    Some(Message {
        all,
        information: number(5)?,
        counter: u64::from_be_bytes(*all.get(COUNTER..)?.first_chunk()?),
        nonce: *all.get(NONCE..)?.first_chunk()?,
        data,
    })
}

fn code_of(key: &Key, all: &[u8]) -> Key {
    let whole = Hmac::new(key).of(&[&all[..CODE], &[0; 16], &all[CODE + 16..]]);
    core::array::from_fn(|index| whole[index])
}

fn has_right_code(key: &Key, message: &Message) -> bool {
    let code = code_of(key, message.all);
    let difference = code.iter().zip(&message.all[CODE..]).fold(0, |all, (a, b)| all | a ^ b);
    core::hint::black_box(difference) == 0
}

fn message(information: u16, counter: u64, nonce: &[u8; 32], data: &[u8], key: &Key) -> Vec<u8> {
    let len = (DATA - 4 + data.len()) as u16;
    let start = Bytes::default().u8(1).u8(3).all(&len.to_be_bytes()).u8(2);
    let start = start.all(&(information | AES_AND_SHA1 | HAS_CODE).to_be_bytes()).zeros(2);
    let start = start.all(&counter.to_be_bytes()).all(nonce).zeros(CODE - NONCE - 32 + 16);
    let mut all = start.all(&(data.len() as u16).to_be_bytes()).all(data).0;
    let code = code_of(key, &all);
    all[CODE..CODE + 16].copy_from_slice(&code);
    all
}

fn group_key(data: &[u8]) -> Option<GroupKey> {
    const OF_VENDOR: u8 = 221;
    const GROUP_KEY: [u8; 4] = [0x00, 0x0F, 0xAC, 1];
    let found =
        Elements(data).filter(|(kind, _)| *kind == OF_VENDOR).find_map(|(_, data)| data.strip_prefix(&GROUP_KEY));
    let &[index, _, ref key @ ..] = found? else { return None };
    Some(GroupKey { index: index & 3, key: key.try_into().ok()? })
}

impl Handshake {
    pub fn new(key: [u8; 32], own: Address, other: Address, nonce: [u8; 32], announced: Vec<u8>) -> Self {
        Self { key, own, other, nonce, announced, session: None, counter: None, used_pair: None, used_group: None }
    }

    fn session(&self, theirs: [u8; 32]) -> Session {
        const LABEL: &[u8] = b"Pairwise key expansion\0";
        let (first, last) = (self.own.min(self.other), self.own.max(self.other));
        let (low, high) = (self.nonce.min(theirs), self.nonce.max(theirs));
        let hmac = Hmac::new(&self.key);
        let mut keys = [0; 60];
        for (chunk, number) in keys.chunks_mut(20).zip(0_u8..) {
            chunk.copy_from_slice(&hmac.of(&[LABEL, &first, &last, &low, &high, &[number]]));
        }
        let part = |index: usize| core::array::from_fn(|at| keys[index * 16 + at]);
        Session { nonce: theirs, code: part(0), wrapping: part(1), pair: part(2) }
    }

    pub fn answer(&mut self, packet: &[u8]) -> Result<Answer, Refusal> {
        let message = read(packet).ok_or(Refusal::NoKeyMessage)?;
        let information = message.information;
        if information & VERSION != AES_AND_SHA1 || information & WANTS_ANSWER == 0 {
            return Err(Refusal::NoKeyMessage);
        }
        if self.counter.is_some_and(|last| message.counter <= last) {
            return Err(Refusal::OldMessage);
        }
        match information & (PAIR | HAS_CODE) {
            PAIR => Ok(self.start(&message)),
            HAS_CODE => self.change_group_key(&message),
            0 => Err(Refusal::NoKeyMessage),
            _ => self.finish(&message),
        }
    }

    fn start(&mut self, asked: &Message) -> Answer {
        let session = self.session(asked.nonce);
        self.session = Some(session);
        let security = crate::joining::OWN_SECURITY;
        Answer { message: message(PAIR, asked.counter, &self.nonce, &security, &session.code), ..Answer::default() }
    }

    fn open(&self, asked: &Message) -> Result<(Session, Vec<u8>), Refusal> {
        let session = self.session.filter(|session| has_right_code(&session.code, asked)).ok_or(Refusal::WrongCode)?;
        let mut data = asked.data.to_vec();
        if asked.information & IS_ENCRYPTED != 0 {
            data = Aes128::new(&session.wrapping).unwrap(&mut data).map_err(|_| Refusal::WrongCode)?.to_vec();
        }
        Ok((session, data))
    }

    /// A key that is in use already is not given out again: its counter would start over, and whoever recorded the
    /// traffic could read it.
    fn new_group_key(&mut self, data: &[u8]) -> Result<Option<GroupKey>, Refusal> {
        let key = group_key(data).ok_or(Refusal::NoGroupKey)?;
        Ok((self.used_group.replace(key) != Some(key)).then_some(key))
    }

    /// The access point repeats here what it announced, because anybody could have sent the announcement.
    fn finish(&mut self, asked: &Message) -> Result<Answer, Refusal> {
        let (session, data) = self.open(asked)?;
        if asked.nonce != session.nonce {
            return Err(Refusal::WrongCode);
        }
        const SECURITY: u8 = 48;
        let repeated = Elements(&data).find(|(kind, _)| *kind == SECURITY).map(|(_, data)| data);
        if repeated != Some(&self.announced) {
            return Err(Refusal::OtherSecurity);
        }
        let group = self.new_group_key(&data)?;
        self.counter = Some(asked.counter);
        let pair = (self.used_pair.replace(session.pair) != Some(session.pair)).then_some(session.pair);
        let message = message(PAIR | IS_SECURE, asked.counter, &[0; 32], &[], &session.code);
        Ok(Answer { message, pair, group })
    }

    fn change_group_key(&mut self, asked: &Message) -> Result<Answer, Refusal> {
        let (session, data) = self.open(asked)?;
        let group = self.new_group_key(&data)?;
        self.counter = Some(asked.counter);
        let message = message(IS_SECURE, asked.counter, &[0; 32], &[], &session.code);
        Ok(Answer { message, pair: None, group })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::joining::OWN_SECURITY;

    const OWN: Address = [0x11, 0x12, 0x13, 0x14, 0x15, 0x16];
    const OTHER: Address = [1, 2, 3, 4, 5, 6];
    const GROUP: GroupKey = GroupKey { index: 1, key: [0x77; 16] };

    fn handshake() -> Handshake {
        let key = key_of_password(b"password", b"IEEE");
        Handshake::new(key, OWN, OTHER, [0x33; 32], OWN_SECURITY[2..].to_vec())
    }

    fn wrap(key: &Key, data: &[u8]) -> Vec<u8> {
        let aes = Aes128::new(key);
        let mut halves = std::vec![[0xA6; 8]];
        halves.extend(data.as_chunks::<8>().0);
        let count = halves.len() - 1;
        for round in 0..6 {
            for index in 1..=count {
                let mut block = [halves[0], halves[index]].concat().try_into().unwrap();
                aes.encrypt(&mut block);
                let step = (count * round + index) as u64;
                halves[0] = (u64::from_be_bytes(block[..8].try_into().unwrap()) ^ step).to_be_bytes();
                halves[index].copy_from_slice(&block[8..]);
            }
        }
        halves.concat()
    }

    fn data(security: &[u8], group: GroupKey) -> Vec<u8> {
        let mut data = [security, &[221, 22, 0, 0x0F, 0xAC, 1, group.index, 0], &group.key].concat();
        data.push(221);
        data.resize(data.len().next_multiple_of(8), 0);
        data
    }

    fn first() -> Vec<u8> {
        let mut first = message(PAIR | WANTS_ANSWER, 1, &[0x22; 32], &[], &[0; 16]);
        first[5..7].copy_from_slice(&(PAIR | WANTS_ANSWER | AES_AND_SHA1).to_be_bytes());
        first
    }

    fn third(session: &Session, counter: u64, data: &[u8]) -> Vec<u8> {
        let information = PAIR | WANTS_ANSWER | IS_SECURE | IS_ENCRYPTED;
        message(information, counter, &session.nonce, &wrap(&session.wrapping, data), &session.code)
    }

    #[test]
    fn both_sides_get_the_same_keys() {
        let mut handshake = handshake();
        let second = handshake.answer(&first()).unwrap();
        assert_eq!((second.pair, second.group), (None, None));
        let session = handshake.session.unwrap();
        assert_eq!(session.code[..4], [0x5A, 0x6F, 0x90, 0xA2], "from another implementation");
        assert_eq!(session.pair[12..], [0x86, 0xDD, 0x3A, 0xE2], "from another implementation");
        let read_second = read(&second.message).unwrap();
        assert!(has_right_code(&session.code, &read_second));
        assert_eq!((read_second.nonce, read_second.data), ([0x33; 32], &OWN_SECURITY[..]));

        let last = handshake.answer(&third(&session, 2, &data(&OWN_SECURITY, GROUP))).unwrap();
        assert_eq!((last.pair, last.group), (Some(session.pair), Some(GROUP)));
        let last = read(&last.message).unwrap();
        assert!(has_right_code(&session.code, &last) && last.data.is_empty() && last.counter == 2);
    }

    #[test]
    fn a_repeated_message_is_answered_but_its_keys_are_not_used_again() {
        let mut handshake = handshake();
        handshake.answer(&first()).unwrap();
        let session = handshake.session.unwrap();
        let data = data(&OWN_SECURITY, GROUP);
        handshake.answer(&third(&session, 2, &data)).unwrap();
        let again = handshake.answer(&third(&session, 3, &data)).unwrap();
        assert_eq!((again.pair, again.group, again.message.is_empty()), (None, None, false));
        assert_eq!(handshake.answer(&third(&session, 3, &data)), Err(Refusal::OldMessage));
    }

    #[test]
    fn a_new_group_key_can_come_later() {
        let mut handshake = handshake();
        handshake.answer(&first()).unwrap();
        let session = handshake.session.unwrap();
        handshake.answer(&third(&session, 2, &data(&OWN_SECURITY, GROUP))).unwrap();
        let new = GroupKey { index: 2, key: [0x88; 16] };
        let wrapped = wrap(&session.wrapping, &data(&[], new));
        let asked = message(WANTS_ANSWER | IS_SECURE | IS_ENCRYPTED, 3, &[0; 32], &wrapped, &session.code);
        let answer = handshake.answer(&asked).unwrap();
        assert_eq!((answer.pair, answer.group), (None, Some(new)));
        assert!(has_right_code(&session.code, &read(&answer.message).unwrap()));
    }

    #[test]
    fn whoever_does_not_know_the_password_is_refused() {
        let mut handshake = handshake();
        let session = handshake.session([0x22; 32]);
        let good = third(&session, 2, &data(&OWN_SECURITY, GROUP));
        assert_eq!(handshake.answer(&good), Err(Refusal::WrongCode), "before the first message");
        handshake.answer(&first()).unwrap();
        for place in (5..good.len()).filter(|place| *place != 6) {
            let mut wrong = good.clone();
            wrong[place] ^= 0x10;
            assert!(handshake.answer(&wrong).is_err(), "byte {place}");
        }
        (0..good.len()).for_each(|len| assert!(handshake.answer(&good[..len]).is_err()));
        let mut other = OWN_SECURITY;
        other[13] = 2;
        assert_eq!(handshake.answer(&third(&session, 2, &data(&other, GROUP))), Err(Refusal::OtherSecurity));
        assert_eq!(handshake.answer(&third(&session, 2, &OWN_SECURITY[..].repeat(4))), Err(Refusal::NoGroupKey));
        assert!(handshake.answer(&good).is_ok());
    }
}
