use core::cmp::Ordering;

use crypto::der::{Reader, SEQUENCE};
use crypto::sha2::{sha256, sha384};
use crypto::{Invalid, ecdsa, rsa};

const BIT_STRING: u8 = 0x03;
const BOOLEAN: u8 = 0x01;
const DNS_NAME: u8 = 0x82;
const EXTENSIONS: u8 = 0xA3;
const OBJECT_ID: u8 = 0x06;
const OCTET_STRING: u8 = 0x04;
const SET: u8 = 0x31;
const VERSION: u8 = 0xA0;

const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ALTERNATIVE_NAMES: &[u8] = &[0x55, 0x1D, 0x11];
const RSA_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const RSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];

const MAX_NAMES: usize = 16;
const MAX_NAME: usize = 63;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Rsa,
    Ec,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey<'a> {
    pub kind: KeyKind,
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostMatch {
    Yes,
    No,
    /// The certificate has more names than are compared.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct Certificate<'a> {
    pub common_name: &'a [u8],
    pub not_before: &'a [u8],
    pub not_after: &'a [u8],
    pub key: PublicKey<'a>,
    signed: &'a [u8],
    algorithm: &'a [u8],
    signature: Option<&'a [u8]>,
    alternative_names: &'a [u8],
}

fn elements(der: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut reader = Reader(der);
    core::iter::from_fn(move || reader.any())
}

fn object_id<'a>(reader: &mut Reader<'a>) -> Option<&'a [u8]> {
    reader.any().filter(|(tag, _)| *tag == OBJECT_ID).map(|(_, id)| id)
}

fn text(name: &[u8]) -> &[u8] {
    let name = &name[..name.len().min(MAX_NAME)];
    name.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn common_name(subject: &[u8]) -> Option<&[u8]> {
    let sets = elements(subject).filter(|(tag, _)| *tag == SET);
    sets.flat_map(|(_, set)| elements(set)).filter(|(tag, _)| *tag == SEQUENCE).find_map(|(_, attribute)| {
        let mut attribute = Reader(attribute);
        let id = object_id(&mut attribute)?;
        attribute.any().filter(|_| id == COMMON_NAME).map(|(_, value)| value)
    })
}

fn alternative_names(extensions: &[u8]) -> Option<&[u8]> {
    let list = Reader(extensions).value(SEQUENCE, 4)?;
    let value = elements(list).filter(|(tag, _)| *tag == SEQUENCE).find_map(|(_, extension)| {
        let mut extension = Reader(extension);
        let id = object_id(&mut extension)?;
        let (mut tag, mut value) = extension.any()?;
        if tag == BOOLEAN {
            (tag, value) = extension.any()?;
        }
        (tag == OCTET_STRING && id == ALTERNATIVE_NAMES).then_some(value)
    })?;
    Reader(value).value(SEQUENCE, 4)
}

fn name_matches(pattern: &[u8], host: &[u8]) -> bool {
    if pattern.is_empty() || host.is_empty() {
        return false;
    }
    let Some(domain) = pattern.strip_prefix(b"*.") else {
        return pattern.eq_ignore_ascii_case(host);
    };
    let Some(dot) = host.iter().position(|&byte| byte == b'.') else { return false };
    dot > 0 && domain.contains(&b'.') && host[dot + 1..].eq_ignore_ascii_case(domain)
}

/// A date that cannot be read counts as equal, so it does not end the connection.
fn compare_time(text: &[u8], now: &DateTime) -> Ordering {
    let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let two = |at: usize| (text[at] - b'0') * 10 + text[at + 1] - b'0';
    let (year, rest) = match digits {
        14.. => (u16::from(two(0)) * 100 + u16::from(two(2)), 4),
        12.. => (u16::from(two(0)) + if two(0) < 50 { 2000 } else { 1900 }, 2),
        _ => return Ordering::Equal,
    };
    let [month, day, hour, minute, second] = [0, 2, 4, 6, 8].map(|at| two(rest + at));
    DateTime { year, month, day, hour, minute, second }.cmp(now)
}

impl<'a> Certificate<'a> {
    pub fn parse(der: &'a [u8]) -> Option<Self> {
        let mut outer = Reader(Reader(der).value(SEQUENCE, 4)?);
        let start = outer.0;
        let mut fields = Reader(outer.value(SEQUENCE, 4)?);
        let signed = &start[..start.len() - outer.0.len()];

        if fields.any()?.0 == VERSION {
            fields.any()?;
        }
        let (_signature_algorithm, _issuer) = (fields.any()?, fields.any()?);
        let mut validity = elements(fields.value(SEQUENCE, 4)?).map(|(_, time)| time);
        let not_before = validity.next().unwrap_or_default();
        let not_after = validity.next().unwrap_or_default();
        let common_name = common_name(fields.value(SEQUENCE, 4)?).map_or(&[][..], text);

        let mut key = Reader(fields.value(SEQUENCE, 4)?);
        let kind = match object_id(&mut Reader(key.value(SEQUENCE, 4)?))? {
            RSA_KEY => KeyKind::Rsa,
            EC_KEY => KeyKind::Ec,
            _ => KeyKind::Other,
        };
        let (_unused_bits, bytes) = key.value(BIT_STRING, 4)?.split_first()?;
        let extensions = elements(fields.0).find(|(tag, _)| *tag == EXTENSIONS);
        let alternative_names = extensions.and_then(|(_, list)| alternative_names(list)).unwrap_or_default();

        let algorithm = outer.any().filter(|(tag, _)| *tag == SEQUENCE);
        let algorithm = algorithm.and_then(|(_, algorithm)| object_id(&mut Reader(algorithm))).unwrap_or_default();
        let signature = outer.any().filter(|(tag, _)| *tag == BIT_STRING);
        let signature = signature.and_then(|(_, bits)| bits.split_first()).map(|(_unused_bits, bytes)| bytes);
        let key = PublicKey { kind, bytes };
        Some(Self { common_name, not_before, not_after, key, signed, algorithm, signature, alternative_names })
    }

    /// The first names, and whether there are more.
    pub fn names(&self) -> (impl Iterator<Item = &'a [u8]> + Clone, bool) {
        let mut reader = Reader(self.alternative_names);
        let names = core::iter::from_fn(move || reader.any())
            .filter(|(tag, _)| *tag == DNS_NAME)
            .map(|(_, name)| &name[..name.len().min(MAX_NAME)])
            .filter(|name| !name.contains(&0));
        (names.clone().take(MAX_NAMES), self.has_more_names())
    }

    fn has_more_names(&self) -> bool {
        let mut kept = 0;
        for (_, name) in elements(self.alternative_names).filter(|(tag, _)| *tag == DNS_NAME) {
            if kept == MAX_NAMES {
                return true;
            }
            kept += usize::from(!name[..name.len().min(MAX_NAME)].contains(&0));
        }
        false
    }

    pub fn matches_host(&self, host: &[u8]) -> HostMatch {
        let (names, more) = self.names();
        let matches = match names.clone().next() {
            Some(_) => names.into_iter().any(|name| name_matches(name, host)),
            None => name_matches(self.common_name, host),
        };
        match (matches, more) {
            (true, _) => HostMatch::Yes,
            (false, true) => HostMatch::Unknown,
            (false, false) => HostMatch::No,
        }
    }

    pub fn has_started(&self, now: &DateTime) -> bool {
        compare_time(self.not_before, now).is_le()
    }

    pub fn has_ended(&self, now: &DateTime) -> bool {
        compare_time(self.not_after, now).is_lt()
    }

    pub fn verify(&self, issuer: &PublicKey) -> Result<(), Invalid> {
        let signature = self.signature.ok_or(Invalid)?;
        match (self.algorithm, issuer.kind) {
            (ECDSA_SHA256, KeyKind::Ec) => {
                let hash = sha256(self.signed);
                let mut padded = [0; 48];
                padded[16..].copy_from_slice(&hash);
                verify_ecdsa(issuer.bytes, &hash, &padded, signature)
            }
            (ECDSA_SHA384, KeyKind::Ec) => {
                let hash = sha384(self.signed);
                let (first, _) = hash.split_first_chunk().ok_or(Invalid)?;
                verify_ecdsa(issuer.bytes, first, &hash, signature)
            }
            (RSA_SHA256, KeyKind::Rsa) => {
                rsa::PublicKey::from_der(issuer.bytes)?.verify_pkcs1_sha256(signature, &sha256(self.signed))
            }
            (RSA_SHA384, KeyKind::Rsa) => {
                rsa::PublicKey::from_der(issuer.bytes)?.verify_pkcs1_sha384(signature, &sha384(self.signed))
            }
            _ => Err(Invalid),
        }
    }
}

fn verify_ecdsa(key: &[u8], for_p256: &[u8; 32], for_p384: &[u8; 48], signature: &[u8]) -> Result<(), Invalid> {
    match key.len() {
        65 => ecdsa::verify_p256_der(key, for_p256, signature),
        97 => ecdsa::verify_p384_der(key, for_p384, signature),
        _ => Err(Invalid),
    }
}
