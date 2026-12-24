use crate::Invalid;
use crate::der::{INTEGER, Reader, SEQUENCE, without_leading_zeros};
use crate::sha2::Sha256;
use crate::uint::{Modulus, Uint};

/// Room for the square of a 4,128-bit modulus.
const LIMBS: usize = 260;
const MAX_MODULUS_BYTES: usize = (LIMBS / 2 - 1) * 4;
const SHA256_INFO: [u8; 19] =
    [0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20];
const SHA384_INFO: [u8; 19] =
    [0x30, 0x41, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30];

#[derive(Clone, Copy)]
pub struct PublicKey<'a> {
    pub modulus: &'a [u8],
    pub exponent: &'a [u8],
}

impl<'a> PublicKey<'a> {
    pub fn from_der(der: &'a [u8]) -> Result<Self, Invalid> {
        let mut key = Reader(Reader(der).value(SEQUENCE, 4).ok_or(Invalid)?);
        let mut integer = || key.value(INTEGER, 4).map(without_leading_zeros).ok_or(Invalid);
        Ok(Self { modulus: integer()?, exponent: integer()? })
    }

    fn open<'b>(&self, signature: &[u8], room: &'b mut [u8; MAX_MODULUS_BYTES]) -> Result<&'b [u8], Invalid> {
        let message = room.get_mut(..self.modulus.len()).ok_or(Invalid)?;
        let modulus = Modulus::<LIMBS>::new(Uint::from_bytes(self.modulus)?)?;
        let signature = Uint::from_bytes(signature)?;
        if signature >= *modulus.value() {
            return Err(Invalid);
        }
        modulus.pow(&signature, &Uint::from_bytes(self.exponent)?).write_bytes(message);
        Ok(message)
    }

    fn verify_pkcs1(&self, signature: &[u8], info: &[u8], hash: &[u8]) -> Result<(), Invalid> {
        const MIN_PADDING: usize = 8;
        let padding = self.modulus.len().checked_sub(3 + info.len() + hash.len()).ok_or(Invalid)?;
        if signature.len() != self.modulus.len() || padding < MIN_PADDING {
            return Err(Invalid);
        }
        let mut room = [0; MAX_MODULUS_BYTES];
        let message = self.open(signature, &mut room)?;
        let (start, rest) = message.split_at(2 + padding);
        let expected = start.starts_with(&[0, 1])
            && start[2..].iter().all(|&byte| byte == 0xFF)
            && rest[0] == 0
            && rest[1..].starts_with(info)
            && rest.ends_with(hash);
        if expected { Ok(()) } else { Err(Invalid) }
    }

    pub fn verify_pkcs1_sha256(&self, signature: &[u8], hash: &[u8; 32]) -> Result<(), Invalid> {
        self.verify_pkcs1(signature, &SHA256_INFO, hash)
    }

    pub fn verify_pkcs1_sha384(&self, signature: &[u8], hash: &[u8; 48]) -> Result<(), Invalid> {
        self.verify_pkcs1(signature, &SHA384_INFO, hash)
    }

    pub fn verify_pss_sha256(&self, signature: &[u8], hash: &[u8; 32]) -> Result<(), Invalid> {
        const HASH: usize = 32;
        const SALT: usize = 32;
        if signature.len() != self.modulus.len() || signature.len() < HASH + SALT + 2 {
            return Err(Invalid);
        }
        let mut room = [0; MAX_MODULUS_BYTES];
        let message = self.open(signature, &mut room)?;
        let (masked, rest) = message.split_at(message.len() - HASH - 1);
        let (digest, trailer) = rest.split_at(HASH);

        let mut block = [0; MAX_MODULUS_BYTES];
        let block = &mut block[..masked.len()];
        for (chunk, counter) in block.chunks_mut(HASH).zip(0u32..) {
            let mask = Sha256::default().chain(digest).chain(&counter.to_be_bytes()).finish();
            chunk.copy_from_slice(&mask[..chunk.len()]);
        }
        block.iter_mut().zip(masked).for_each(|(byte, masked)| *byte ^= masked);
        block[0] &= 0x7F;
        let (padding, salt) = block.split_at(block.len() - SALT);
        let (one, zeros) = padding.split_last().ok_or(Invalid)?;
        let expected = Sha256::default().chain(&[0; 8]).chain(hash).chain(salt).finish();
        let valid = trailer == [0xBC] && zeros.iter().all(|&byte| byte == 0) && *one == 1 && expected == *digest;
        if valid { Ok(()) } else { Err(Invalid) }
    }
}
