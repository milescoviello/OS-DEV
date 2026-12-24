use alloc::vec::Vec;
use core::ops::Range;

use crypto::gcm::Gcm;
use crypto::{chacha20poly1305, hkdf};

use crate::{Error, Transport};

pub const CHANGE_CIPHER_SPEC: u8 = 20;
pub const ALERT: u8 = 21;
pub const HANDSHAKE: u8 = 22;
pub const APPLICATION_DATA: u8 = 23;

const HEADER: usize = 5;
const TAG: usize = 16;
const MAX_RECORD: usize = 18_432;
const MAX_SENT: usize = 2047;
const RECEIVE_BUFFER: usize = 20_000;
const CLOSE_NOTIFY: [u8; 2] = [1, 0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suite {
    Aes128Gcm,
    ChaCha20Poly1305,
}

enum Cipher {
    Aes128Gcm(Gcm),
    ChaCha20Poly1305([u8; 32]),
}

pub struct Keys {
    cipher: Cipher,
    nonce: [u8; 12],
    sequence: u64,
}

impl Keys {
    pub fn new(suite: Suite, secret: &[u8; 32]) -> Result<Self, Error> {
        fn expand<const N: usize>(secret: &[u8; 32], label: &[u8]) -> Result<[u8; N], Error> {
            let mut out = [0; N];
            hkdf::expand_label(secret, label, &[], &mut out).map_err(|_| Error::Failed)?;
            Ok(out)
        }
        let cipher = match suite {
            Suite::Aes128Gcm => Cipher::Aes128Gcm(Gcm::new(&expand(secret, b"key")?)),
            Suite::ChaCha20Poly1305 => Cipher::ChaCha20Poly1305(expand(secret, b"key")?),
        };
        Ok(Self { cipher, nonce: expand(secret, b"iv")?, sequence: 0 })
    }

    fn next_nonce(&self) -> [u8; 12] {
        let mut nonce = self.nonce;
        nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()).for_each(|(byte, part)| *byte ^= part);
        nonce
    }

    fn seal(&mut self, data: &mut [u8], header: &[u8]) -> [u8; TAG] {
        let nonce = self.next_nonce();
        self.sequence += 1;
        match &self.cipher {
            Cipher::Aes128Gcm(gcm) => gcm.seal(data, header, &nonce),
            Cipher::ChaCha20Poly1305(key) => chacha20poly1305::seal(data, header, key, &nonce),
        }
    }

    fn open(&mut self, data: &mut [u8], header: &[u8], tag: &[u8; TAG]) -> Result<(), Error> {
        let nonce = self.next_nonce();
        let opened = match &self.cipher {
            Cipher::Aes128Gcm(gcm) => gcm.open(data, header, &nonce, tag),
            Cipher::ChaCha20Poly1305(key) => chacha20poly1305::open(data, header, key, &nonce, tag),
        };
        self.sequence += 1;
        opened.map_err(|_| Error::Failed)
    }
}

fn header(kind: u8, len: usize) -> [u8; HEADER] {
    let [high, low] = (len as u16).to_be_bytes();
    [kind, 3, 3, high, low]
}

pub fn zeroed(len: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| Error::OutOfMemory)?;
    bytes.resize(len, 0);
    Ok(bytes)
}

pub struct Records<T> {
    pub transport: T,
    received: Vec<u8>,
    waiting: Range<usize>,
}

impl<T: Transport> Records<T> {
    pub fn new(transport: T) -> Result<Self, Error> {
        Ok(Self { transport, received: zeroed(RECEIVE_BUFFER)?, waiting: 0..0 })
    }

    fn fill(&mut self, len: usize) -> Result<(), Error> {
        while self.waiting.len() < len {
            if self.waiting.start > 0 {
                self.received.copy_within(self.waiting.clone(), 0);
                self.waiting = 0..self.waiting.len();
            }
            let room = &mut self.received[self.waiting.end..];
            let read = self.transport.read(room).filter(|&read| read > 0 && read <= room.len()).ok_or(Error::Failed)?;
            self.waiting.end += read;
        }
        Ok(())
    }

    fn next(&mut self) -> Result<(u8, Range<usize>), Error> {
        self.fill(HEADER)?;
        let [kind, _, _, high, low] = self.received[self.waiting.clone()][..HEADER] else { return Err(Error::Failed) };
        let len = usize::from(u16::from_be_bytes([high, low]));
        if len > MAX_RECORD {
            return Err(Error::Failed);
        }
        self.fill(HEADER + len)?;
        let start = self.waiting.start + HEADER;
        self.waiting.start = start + len;
        Ok((kind, start..start + len))
    }

    pub fn read_plain(&mut self) -> Result<(u8, &[u8]), Error> {
        let (kind, range) = self.next()?;
        Ok((kind, &self.received[range]))
    }

    pub fn write_plain(&mut self, kind: u8, data: &[u8]) -> Result<(), Error> {
        self.transport.write(&header(kind, data.len()))?;
        self.transport.write(data)
    }

    pub fn write(&mut self, keys: &mut Keys, kind: u8, data: &[u8]) -> Result<(), Error> {
        if data.len() > MAX_SENT {
            return Err(Error::Failed);
        }
        let mut record = [0; HEADER + MAX_SENT + 1 + TAG];
        let end = HEADER + data.len() + 1;
        record[..HEADER].copy_from_slice(&header(APPLICATION_DATA, data.len() + 1 + TAG));
        record[HEADER..end - 1].copy_from_slice(data);
        record[end - 1] = kind;
        let (head, body) = record.split_at_mut(HEADER);
        let tag = keys.seal(&mut body[..=data.len()], head);
        record[end..end + TAG].copy_from_slice(&tag);
        self.transport.write(&record[..end + TAG])
    }

    pub fn bytes(&self, range: Range<usize>) -> &[u8] {
        &self.received[range]
    }

    /// The range is valid until the next record is read.
    pub fn read(&mut self, keys: &mut Keys, max: usize) -> Result<(u8, Range<usize>), Error> {
        loop {
            let (kind, range) = self.next()?;
            match kind {
                CHANGE_CIPHER_SPEC => continue,
                APPLICATION_DATA => {}
                _ => return Err(Error::Failed),
            }
            let record = &mut self.received[range.clone()];
            let len = record.len();
            let (data, tag) = record.split_last_chunk_mut::<TAG>().ok_or(Error::Failed)?;
            if data.is_empty() || data.len() > max {
                return Err(Error::Failed);
            }
            keys.open(data, &header(APPLICATION_DATA, len), tag)?;
            if let Some(last) = data.iter().rposition(|&byte| byte != 0) {
                return Ok((data[last], range.start..range.start + last));
            }
        }
    }
}

pub struct Session<T> {
    pub(crate) records: Records<T>,
    pub(crate) sending: Keys,
    pub(crate) receiving: Keys,
}

impl<T: Transport> Session<T> {
    pub fn transport(&mut self) -> &mut T {
        &mut self.records.transport
    }

    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.records.write(&mut self.sending, APPLICATION_DATA, data)
    }

    pub fn read(&mut self, max: usize) -> Option<&[u8]> {
        loop {
            match self.records.read(&mut self.receiving, max).ok()? {
                (HANDSHAKE, _) => continue,
                (APPLICATION_DATA, range) => return Some(self.records.bytes(range)),
                _ => return None,
            }
        }
    }

    pub fn close(&mut self) {
        let _ = self.records.write(&mut self.sending, ALERT, &CLOSE_NOTIFY);
    }
}
