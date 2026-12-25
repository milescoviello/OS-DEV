use crate::Invalid;
use crate::sha2::{Sha256, sha256};

const HASH: usize = 32;
const MAX_INFO: usize = 514;

fn hmac_parts(key: &[u8], parts: &[&[u8]]) -> [u8; HASH] {
    let mut block = [0; 64];
    if key.len() > block.len() {
        block[..HASH].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::default().chain(&block.map(|byte| byte ^ 0x36));
    parts.iter().for_each(|part| inner.update(part));
    Sha256::default().chain(&block.map(|byte| byte ^ 0x5C)).chain(&inner.finish()).finish()
}

pub fn hmac(key: &[u8], message: &[u8]) -> [u8; HASH] {
    hmac_parts(key, &[message])
}

pub fn extract(salt: &[u8], secret: &[u8]) -> [u8; HASH] {
    hmac(salt, secret)
}

fn expand_parts(secret: &[u8; HASH], info: &[&[u8]], out: &mut [u8]) -> Result<(), Invalid> {
    if out.len() > 255 * HASH || info.iter().map(|part| part.len()).sum::<usize>() > MAX_INFO {
        return Err(Invalid);
    }
    let mut previous = [0; HASH];
    for (chunk, n) in out.chunks_mut(HASH).zip(1..=u8::MAX) {
        let mut parts: [&[u8]; 8] = [&[]; 8];
        if n > 1 {
            parts[0] = &previous;
        }
        parts[1..=info.len()].copy_from_slice(info);
        let n = [n];
        parts[7] = &n;
        let block = hmac_parts(secret, &parts);
        chunk.copy_from_slice(&block[..chunk.len()]);
        previous = block;
    }
    Ok(())
}

pub fn expand(secret: &[u8; HASH], info: &[u8], out: &mut [u8]) -> Result<(), Invalid> {
    expand_parts(secret, &[info], out)
}

pub fn expand_label(secret: &[u8; HASH], label: &[u8], context: &[u8], out: &mut [u8]) -> Result<(), Invalid> {
    const PREFIX: &[u8] = b"tls13 ";
    let out_len = u16::try_from(out.len()).map_err(|_| Invalid)?.to_be_bytes();
    let label_len = [u8::try_from(PREFIX.len() + label.len()).map_err(|_| Invalid)?];
    let context_len = [u8::try_from(context.len()).map_err(|_| Invalid)?];
    expand_parts(secret, &[&out_len, &label_len, PREFIX, label, &context_len, context], out)
}

pub fn derive_secret(secret: &[u8; HASH], label: &[u8], transcript: &[u8; HASH]) -> Result<[u8; HASH], Invalid> {
    let mut out = [0; HASH];
    expand_label(secret, label, transcript, &mut out)?;
    Ok(out)
}
