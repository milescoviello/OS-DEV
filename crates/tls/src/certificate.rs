use crypto::der::{INTEGER, Reader, SEQUENCE};
use crypto::sha2::{sha256, sha384};
use crypto::{Invalid, ecdsa, rsa};

const BIT_STRING: u8 = 0x03;
const BOOLEAN: u8 = 0x01;
const DNS_NAME: u8 = 0x82;
const IP_ADDRESS: u8 = 0x87;
const EXTENSIONS: u8 = 0xA3;
const OBJECT_ID: u8 = 0x06;
const OCTET_STRING: u8 = 0x04;
const SET: u8 = 0x31;
const VERSION: u8 = 0xA0;

const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ALTERNATIVE_NAMES: &[u8] = &[0x55, 0x1D, 0x11];
const KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const NAME_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x1E];
const POLICIES: &[u8] = &[0x55, 0x1D, 0x20];
const PURPOSES: &[u8] = &[0x55, 0x1D, 0x25];
const ANY_PURPOSE: &[u8] = &[0x55, 0x1D, 0x25, 0x00];
const FOR_SERVERS: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const RSA_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const RSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];

const MAX_COMMON_NAME: usize = 63;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) is_authority: bool,
    pub(crate) most_authorities_below: Option<usize>,
    pub(crate) may_sign_certificates: bool,
    pub(crate) may_sign_handshakes: bool,
    pub(crate) is_for_servers: bool,
    pub(crate) are_all_known: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Certificate<'a> {
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub common_name: &'a [u8],
    pub not_before: &'a [u8],
    pub not_after: &'a [u8],
    pub key: PublicKey<'a>,
    signed: &'a [u8],
    algorithm: &'a [u8],
    signature: Option<&'a [u8]>,
    alternative_names: &'a [u8],
    pub(crate) limits: Limits,
}

fn elements(der: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut reader = Reader(der);
    core::iter::from_fn(move || reader.any())
}

fn object_id<'a>(reader: &mut Reader<'a>) -> Option<&'a [u8]> {
    reader.any().filter(|(tag, _)| *tag == OBJECT_ID).map(|(_, id)| id)
}

fn text(name: &[u8]) -> &[u8] {
    let name = &name[..name.len().min(MAX_COMMON_NAME)];
    name.split(|&byte| byte == 0).next().unwrap_or_default()
}

pub(crate) fn common_name(subject: &[u8]) -> Option<&[u8]> {
    let sets = elements(subject).filter(|(tag, _)| *tag == SET);
    sets.flat_map(|(_, set)| elements(set)).filter(|(tag, _)| *tag == SEQUENCE).find_map(|(_, attribute)| {
        let mut attribute = Reader(attribute);
        let id = object_id(&mut attribute)?;
        attribute.any().filter(|_| id == COMMON_NAME).map(|(_, value)| text(value))
    })
}

impl<'a> PublicKey<'a> {
    pub(crate) fn parse(der: &'a [u8]) -> Option<Self> {
        let mut key = Reader(der);
        let kind = match object_id(&mut Reader(key.value(SEQUENCE, 4)?))? {
            RSA_KEY => KeyKind::Rsa,
            EC_KEY => KeyKind::Ec,
            _ => KeyKind::Other,
        };
        let (_unused_bits, bytes) = key.value(BIT_STRING, 4)?.split_first()?;
        Some(Self { kind, bytes })
    }
}

impl Limits {
    const NONE: Self = Self {
        is_authority: false,
        most_authorities_below: None,
        may_sign_certificates: true,
        may_sign_handshakes: true,
        is_for_servers: true,
        are_all_known: true,
    };

    fn read_basic_constraints(&mut self, value: &[u8]) -> Option<()> {
        for (tag, content) in elements(Reader(value).value(SEQUENCE, 4)?) {
            match (tag, content) {
                (BOOLEAN, [value]) => self.is_authority = *value != 0,
                (INTEGER, &[count]) => self.most_authorities_below = Some(count.into()),
                _ => return None,
            }
        }
        Some(())
    }

    fn read_key_usage(&mut self, value: &[u8]) -> Option<()> {
        const HANDSHAKES: u8 = 0x80;
        const CERTIFICATES: u8 = 0x04;
        let uses = *Reader(value).value(BIT_STRING, 4)?.get(1)?;
        self.may_sign_handshakes = uses & HANDSHAKES != 0;
        self.may_sign_certificates = uses & CERTIFICATES != 0;
        Some(())
    }

    fn read_purposes(&mut self, value: &[u8]) -> Option<()> {
        let mut purposes = elements(Reader(value).value(SEQUENCE, 4)?);
        self.is_for_servers = purposes.any(|(_, purpose)| [FOR_SERVERS, ANY_PURPOSE].contains(&purpose));
        Some(())
    }
}

/// An unknown extension may be ignored only when it is not marked as critical. Constraints on names are never ignored.
fn read_extensions(extensions: &[u8]) -> Option<(Limits, &[u8])> {
    let (mut limits, mut names) = (Limits::NONE, &[][..]);
    for (_, extension) in elements(Reader(extensions).value(SEQUENCE, 4)?) {
        let mut extension = Reader(extension);
        let id = object_id(&mut extension)?;
        let (mut tag, mut value) = extension.any()?;
        let is_critical = tag == BOOLEAN && value != [0];
        if tag == BOOLEAN {
            (tag, value) = extension.any()?;
        }
        if tag != OCTET_STRING {
            return None;
        }
        match id {
            ALTERNATIVE_NAMES => names = Reader(value).value(SEQUENCE, 4)?,
            BASIC_CONSTRAINTS => limits.read_basic_constraints(value)?,
            KEY_USAGE => limits.read_key_usage(value)?,
            PURPOSES => limits.read_purposes(value)?,
            POLICIES => {}
            _ => limits.are_all_known &= !is_critical && id != NAME_CONSTRAINTS,
        }
    }
    Some((limits, names))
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

fn ip_address(host: &[u8]) -> Option<[u8; 4]> {
    let mut parts = host.split(|&byte| byte == b'.').map(|part| str::from_utf8(part).ok()?.parse().ok());
    let address = [parts.next()??, parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(address)
}

fn read_time(text: &[u8]) -> Option<DateTime> {
    let digits = text.strip_suffix(b"Z").filter(|digits| digits.iter().all(u8::is_ascii_digit))?;
    let two = |at: usize| (digits[at] - b'0') * 10 + digits[at + 1] - b'0';
    let (year, rest) = match digits.len() {
        14 => (u16::from(two(0)) * 100 + u16::from(two(2)), 4),
        12 => (u16::from(two(0)) + if two(0) < 50 { 2000 } else { 1900 }, 2),
        _ => return None,
    };
    let [month, day, hour, minute, second] = [0, 2, 4, 6, 8].map(|at| two(rest + at));
    Some(DateTime { year, month, day, hour, minute, second })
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
        let _signature_algorithm = fields.any()?;
        let issuer = fields.value(SEQUENCE, 4)?;
        let mut validity = elements(fields.value(SEQUENCE, 4)?).map(|(_, time)| time);
        let not_before = validity.next().unwrap_or_default();
        let not_after = validity.next().unwrap_or_default();
        let subject = fields.value(SEQUENCE, 4)?;
        let common_name = common_name(subject).unwrap_or_default();
        let key = PublicKey::parse(fields.value(SEQUENCE, 4)?)?;
        let (limits, alternative_names) = match elements(fields.0).find(|(tag, _)| *tag == EXTENSIONS) {
            Some((_, list)) => read_extensions(list)?,
            None => (Limits::NONE, &[][..]),
        };

        let algorithm = outer.any().filter(|(tag, _)| *tag == SEQUENCE);
        let algorithm = algorithm.and_then(|(_, algorithm)| object_id(&mut Reader(algorithm))).unwrap_or_default();
        let signature = outer.any().filter(|(tag, _)| *tag == BIT_STRING);
        let signature = signature.and_then(|(_, bits)| bits.split_first()).map(|(_unused_bits, bytes)| bytes);
        Some(Self {
            issuer,
            subject,
            common_name,
            not_before,
            not_after,
            key,
            signed,
            algorithm,
            signature,
            alternative_names,
            limits,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &'a [u8]> {
        elements(self.alternative_names).filter(|(tag, _)| *tag == DNS_NAME).map(|(_, name)| name)
    }

    pub fn is_for_host(&self, host: &[u8]) -> bool {
        match ip_address(host) {
            Some(address) => elements(self.alternative_names).any(|name| name == (IP_ADDRESS, &address)),
            None => self.names().any(|name| name_matches(name, host)),
        }
    }

    pub fn has_started(&self, now: &DateTime) -> bool {
        read_time(self.not_before).is_some_and(|start| start <= *now)
    }

    pub fn has_ended(&self, now: &DateTime) -> bool {
        read_time(self.not_after).is_none_or(|end| end < *now)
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
