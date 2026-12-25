use alloc::vec::Vec;
use core::fmt;

use crypto::der::Reader;
use crypto::rsa;
use crypto::sha2::{Sha256, sha256, sha384};
use crypto::{Invalid, ecdsa, hkdf, x25519};

use crate::certificate::{Certificate, DateTime, KeyKind, PublicKey, common_name};
use crate::message::Message;
use crate::path::{self, Problem};
use crate::record::{CHANGE_CIPHER_SPEC, HANDSHAKE, Keys, Records, Session, Suite, zeroed};
use crate::roots;
use crate::{Error, Transport};

const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
const ENCRYPTED_EXTENSIONS: u8 = 8;
const CERTIFICATE: u8 = 11;
const CERTIFICATE_REQUEST: u8 = 13;
const CERTIFICATE_VERIFY: u8 = 15;
const FINISHED: u8 = 20;

const KEY_SHARE: u16 = 0x0033;
const X25519: u16 = 0x001D;
const ECDSA_P256_SHA256: u16 = 0x0403;
const ECDSA_P384_SHA384: u16 = 0x0503;
const RSA_PKCS1_SHA256: u16 = 0x0401;
const RSA_PSS: core::ops::RangeInclusive<u16> = 0x0804..=0x0806;

const MAX_SERVER_HELLO: usize = 4096;
const MAX_FLIGHT: usize = 40_000;
const MAX_CHAIN: usize = 8;
const MAX_LEAF_KEY: usize = 1100;

pub struct Text<const SIZE: usize>([u8; SIZE], usize);

impl<const SIZE: usize> Text<SIZE> {
    fn new(text: &[u8]) -> Self {
        let len = text.len().min(SIZE);
        let mut bytes = [0; SIZE];
        bytes[..len].copy_from_slice(&text[..len]);
        Self(bytes, len)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0[..self.1]
    }
}

pub struct Peer {
    pub problem: Option<Problem>,
    pub common_name: Text<63>,
    pub not_after: Text<23>,
}

impl Default for Peer {
    fn default() -> Self {
        Self { problem: Some(Problem::NoCertificate), common_name: Text::new(b""), not_after: Text::new(b"") }
    }
}

#[derive(Clone, Copy)]
pub struct Trust<'a> {
    /// Without a clock, no certificate counts as out of date.
    pub now: Option<DateTime>,
    pub roots: &'a [u8],
    pub accepts_unknown_root: bool,
}

impl Trust<'_> {
    pub fn usual(now: Option<DateTime>) -> Self {
        Self { now, roots: roots::MOZILLA, accepts_unknown_root: false }
    }

    fn accepts(&self, problem: Option<Problem>) -> bool {
        problem.is_none() || self.accepts_unknown_root && problem == Some(Problem::UnknownRoot)
    }
}

struct Printable<'a>(&'a [u8]);

impl fmt::Display for Printable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let text = if self.0.is_empty() { b"?" } else { self.0 };
        text.iter().try_for_each(|&byte| fmt::Write::write_char(f, byte.into()))
    }
}

struct LeafKey {
    kind: KeyKind,
    bytes: Text<MAX_LEAF_KEY>,
}

/// Every message has its place, so that a proof with one certificate never counts for another.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Extensions,
    Certificate,
    Proof,
    Finished,
    Done,
}

struct Handshake<'a, T> {
    records: Records<T>,
    host: &'a [u8],
    trust: &'a Trust<'a>,
    peer: &'a mut Peer,
    transcript: Sha256,
    leaf: Option<LeafKey>,
    stage: Stage,
}

fn number<const N: usize>(reader: &mut Reader) -> Option<usize> {
    reader.take(N).map(|bytes| bytes.iter().fold(0, |value, &byte| value << 8 | usize::from(byte)))
}

fn client_hello(host: &[u8], random: &[u8], session_id: &[u8], share: &[u8; 32]) -> Message<1100> {
    let mut hello = Message::new();
    hello.put(&[CLIENT_HELLO]).sized::<3>(|hello| {
        hello.put(&[3, 3]).put(random).sized::<1>(|id| id.put(session_id));
        hello.sized::<2>(|suites| suites.put(&[0x13, 0x01, 0x13, 0x03]));
        hello.put(&[1, 0]).sized::<2>(|extensions| {
            extensions.put(&[0x00, 0x2B, 0, 3, 2, 0x03, 0x04]);
            extensions.put(&[0x00, 0x0A, 0, 4, 0, 2, 0x00, 0x1D]);
            extensions.put(&[0x00, 0x0D, 0, 10, 0, 8, 0x04, 0x03, 0x05, 0x03, 0x08, 0x04, 0x04, 0x01]);
            extensions.put(&[0x00, 0x33, 0, 38, 0, 36, 0x00, 0x1D, 0, 32]).put(share);
            extensions
                .put(&[0x00, 0x00])
                .sized::<2>(|list| list.sized::<2>(|names| names.put(&[0]).sized::<2>(|name| name.put(host))))
        })
    });
    hello
}

fn parse_server_hello(hello: &[u8]) -> Option<(Suite, [u8; 32])> {
    let mut hello = Reader(hello);
    hello.take(4 + 2 + 32)?;
    let session_id = number::<1>(&mut hello)?;
    hello.take(session_id)?;
    let suite = number::<2>(&mut hello)?;
    hello.take(1)?;
    let extensions = number::<2>(&mut hello)?;
    let mut extensions = Reader(hello.take(extensions)?);
    let mut share = None;
    while extensions.0.len() >= 4 {
        let kind = number::<2>(&mut extensions)?;
        let len = number::<2>(&mut extensions)?;
        let mut body = Reader(extensions.take(len)?);
        if kind == usize::from(KEY_SHARE) && len >= 36 && number::<2>(&mut body)? == usize::from(X25519) {
            body.take(2)?;
            share = body.0.first_chunk().copied();
        }
    }
    let suite = match suite {
        0x1301 => Suite::Aes128Gcm,
        0x1303 => Suite::ChaCha20Poly1305,
        _ => return None,
    };
    Some((suite, share?))
}

fn secret(from: &[u8; 32], label: &[u8], transcript: &[u8; 32]) -> Result<[u8; 32], Error> {
    hkdf::derive_secret(from, label, transcript).map_err(|_| Error::Failed)
}

fn finished(traffic: &[u8; 32], transcript: &[u8; 32]) -> Result<[u8; 32], Error> {
    let mut key = [0; 32];
    hkdf::expand_label(traffic, b"finished", &[], &mut key).map_err(|_| Error::Failed)?;
    Ok(hkdf::hmac(&key, transcript))
}

fn split_message(flight: &[u8]) -> Option<&[u8]> {
    let len = number::<3>(&mut Reader(flight.get(1..)?))?;
    flight.get(..4 + len)
}

/// Only the first certificate has to be one that this parser knows.
fn parse_chain(message: &[u8]) -> Option<Vec<Certificate<'_>>> {
    let mut list = Reader(message);
    let context = number::<1>(&mut list)?;
    list.take(context)?;
    if number::<3>(&mut list)? > list.0.len() {
        return None;
    }
    let mut chain = Vec::new();
    chain.try_reserve_exact(MAX_CHAIN).ok()?;
    while chain.len() < MAX_CHAIN {
        let Some(der) = number::<3>(&mut list).filter(|&len| len > 0).and_then(|len| list.take(len)) else { break };
        match Certificate::parse(der) {
            Some(certificate) => chain.push(certificate),
            None if chain.is_empty() => return None,
            None => {}
        }
        let Some(_extensions) = number::<2>(&mut list).and_then(|len| list.take(len)) else { break };
    }
    Some(chain)
}

fn verify_signature(leaf: &LeafKey, message: &[u8], transcript: &[u8; 32]) -> Result<(), Invalid> {
    let mut message = Reader(message);
    let scheme = number::<2>(&mut message).ok_or(Invalid)? as u16;
    let signature = number::<2>(&mut message).and_then(|len| message.take(len)).ok_or(Invalid)?;
    let mut signed = Message::<130>::new();
    signed.put(&[b' '; 64]).put(b"TLS 1.3, server CertificateVerify\0").put(transcript);
    let signed = signed.finish().map_err(|_| Invalid)?;
    let (hash, key) = (sha256(signed), leaf.bytes.bytes());
    match (leaf.kind, scheme) {
        (KeyKind::Ec, ECDSA_P256_SHA256) => ecdsa::verify_p256_der(key, &hash, signature),
        (KeyKind::Ec, ECDSA_P384_SHA384) => ecdsa::verify_p384_der(key, &sha384(signed), signature),
        (KeyKind::Rsa, RSA_PKCS1_SHA256) => rsa::PublicKey::from_der(key)?.verify_pkcs1_sha256(signature, &hash),
        (KeyKind::Rsa, scheme) if RSA_PSS.contains(&scheme) => {
            rsa::PublicKey::from_der(key)?.verify_pss_sha256(signature, &hash)
        }
        _ => Err(Invalid),
    }
}

impl<T: Transport> Handshake<'_, T> {
    fn log(&mut self, line: fmt::Arguments) {
        self.records.transport.log(line);
    }

    fn check_chain(&mut self, message: &[u8]) -> Option<Problem> {
        let chain = parse_chain(message).unwrap_or_default();
        let Some(leaf) = chain.first() else { return Some(Problem::NoCertificate) };
        let PublicKey { kind, bytes } = leaf.key;
        if kind != KeyKind::Other && (1..=MAX_LEAF_KEY).contains(&bytes.len()) {
            self.leaf = Some(LeafKey { kind, bytes: Text::new(bytes) });
        }
        self.peer.common_name = Text::new(leaf.common_name);
        self.peer.not_after = Text::new(leaf.not_after);
        match path::check(&chain, self.host, self.trust.now.as_ref(), self.trust.roots) {
            Ok(root) => {
                let (name, root) =
                    (Printable(leaf.common_name), Printable(common_name(root.subject).unwrap_or_default()));
                self.log(format_args!("{name} is signed by the root {root}"));
                None
            }
            Err(problem) => Some(problem),
        }
    }

    fn take_message(&mut self, message: &[u8], server_secret: &[u8; 32]) -> Result<(), Error> {
        let (kind, body) = (message[0], &message[4..]);
        let before = self.transcript.clone().finish();
        self.transcript.update(message);
        self.stage = match (self.stage, kind) {
            (Stage::Extensions, ENCRYPTED_EXTENSIONS) => Stage::Certificate,
            (Stage::Certificate, CERTIFICATE_REQUEST) => Stage::Certificate,
            (Stage::Certificate, CERTIFICATE) => {
                self.peer.problem = self.check_chain(body);
                Stage::Proof
            }
            (Stage::Proof, CERTIFICATE_VERIFY) => {
                let leaf = self.leaf.as_ref().ok_or(Invalid);
                if leaf.and_then(|leaf| verify_signature(leaf, body, &before)).is_err() {
                    self.peer.problem = Some(Problem::NoProof);
                }
                Stage::Finished
            }
            (Stage::Finished, FINISHED) if body == finished(server_secret, &before)? => Stage::Done,
            _ => return Err(Error::Failed),
        };
        if self.stage == Stage::Finished && !self.trust.accepts(self.peer.problem) {
            let reason = self.peer.problem.map_or("", Problem::text);
            self.log(format_args!("{} is refused: {reason}", Printable(self.host)));
            return Err(Error::Refused);
        }
        Ok(())
    }

    fn read_server_flight(&mut self, receiving: &mut Keys, server_secret: &[u8; 32]) -> Result<(), Error> {
        let mut flight = zeroed(MAX_FLIGHT)?;
        let mut filled = 0;
        while self.stage != Stage::Done {
            let (kind, range) = self.records.read(receiving, usize::MAX)?;
            if kind != HANDSHAKE {
                continue;
            }
            let end = filled + range.len();
            flight.get_mut(filled..end).ok_or(Error::Failed)?.copy_from_slice(self.records.bytes(range));
            let mut used = 0;
            while let Some(message) = split_message(&flight[used..end]) {
                self.take_message(message, server_secret)?;
                used += message.len();
            }
            flight.copy_within(used..end, 0);
            filled = end - used;
        }
        Ok(())
    }

    fn run(mut self, entropy: &[u8; 96]) -> Result<Session<T>, Error> {
        let ([private, rest @ ..], []) = entropy.as_chunks::<32>() else { return Err(Error::Failed) };
        let [random, session_id] = rest else { return Err(Error::Failed) };
        let hello = client_hello(self.host, random, session_id, &x25519::public_key(private));
        let hello = hello.finish()?;
        self.transcript.update(hello);
        self.records.write_plain(HANDSHAKE, hello).map_err(|_| Error::HelloNotSent)?;

        let (kind, hello) = self.records.read_plain().map_err(|_| Error::NoServerHello)?;
        if kind != HANDSHAKE || hello.len() > MAX_SERVER_HELLO {
            return Err(Error::NoServerHello);
        }
        if hello.len() < 4 || hello[0] != SERVER_HELLO {
            return Err(Error::BadServerHello);
        }
        self.transcript.update(hello);
        let (suite, share) = parse_server_hello(hello).ok_or(Error::Failed)?;
        let shared = x25519::x25519(private, &share);
        if shared == [0; 32] {
            return Err(Error::Failed);
        }

        let nothing = sha256(b"");
        let early = hkdf::extract(&[0; 32], &[0; 32]);
        let handshake = hkdf::extract(&secret(&early, b"derived", &nothing)?, &shared);
        let hellos = self.transcript.clone().finish();
        let client_secret = secret(&handshake, b"c hs traffic", &hellos)?;
        let server_secret = secret(&handshake, b"s hs traffic", &hellos)?;
        let mut sending = Keys::new(suite, &client_secret)?;
        self.read_server_flight(&mut Keys::new(suite, &server_secret)?, &server_secret)?;
        let master = hkdf::extract(&secret(&handshake, b"derived", &nothing)?, &[0; 32]);
        let transcript = self.transcript.clone().finish();
        let mut reply = Message::<36>::new();
        let proof = finished(&client_secret, &transcript)?;
        reply.put(&[FINISHED]).sized::<3>(|reply| reply.put(&proof));
        self.records.write_plain(CHANGE_CIPHER_SPEC, &[1])?;
        self.records.write(&mut sending, HANDSHAKE, reply.finish()?)?;

        Ok(Session {
            records: self.records,
            sending: Keys::new(suite, &secret(&master, b"c ap traffic", &transcript)?)?,
            receiving: Keys::new(suite, &secret(&master, b"s ap traffic", &transcript)?)?,
        })
    }
}

pub fn connect<T: Transport>(
    transport: T,
    host: &[u8],
    entropy: &[u8; 96],
    trust: &Trust,
    peer: &mut Peer,
) -> Result<Session<T>, Error> {
    let records = Records::new(transport)?;
    let transcript = Sha256::default();
    Handshake { records, host, trust, peer, transcript, leaf: None, stage: Stage::Extensions }.run(entropy)
}
