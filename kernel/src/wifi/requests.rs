use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use wifi::handshake::key_of_password;

use crate::lock::TaskLock;

pub struct Wanted {
    pub name: Vec<u8>,
    pub key: Option<[u8; 32]>,
}

pub enum Request {
    Scan,
    Join(Wanted),
    Leave,
}

static WAITING: TaskLock<Option<Request>> = TaskLock::new(None);
static IS_PREFERRED: AtomicBool = AtomicBool::new(false);

fn key(secret: &[u8], name: &[u8]) -> Option<[u8; 32]> {
    const HEX_DIGITS: usize = 64;
    if secret.len() != HEX_DIGITS {
        return (8..HEX_DIGITS).contains(&secret.len()).then(|| key_of_password(secret, name));
    }
    let digits = str::from_utf8(secret).ok()?;
    let mut key = [0; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(digits.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(key)
}

/// The lines are what to do, the name of the network, and its password or the key made of that.
fn read(text: &[u8]) -> Option<Request> {
    const LONGEST_NAME: usize = 32;
    let mut lines = text.split(|&byte| byte == b'\n');
    match lines.next()? {
        b"scan" => Some(Request::Scan),
        b"leave" => Some(Request::Leave),
        b"join" => {
            let name = lines.next().filter(|name| (1..=LONGEST_NAME).contains(&name.len()))?;
            let secret = lines.next().unwrap_or_default();
            let key = if secret.is_empty() { None } else { Some(key(secret, name)?) };
            Some(Request::Join(Wanted { name: name.to_vec(), key }))
        }
        _ => None,
    }
}

pub fn ask(text: &[u8]) -> Option<()> {
    match text.trim_ascii_end() {
        b"prefer wifi" => IS_PREFERRED.store(true, Relaxed),
        b"prefer cable" => IS_PREFERRED.store(false, Relaxed),
        _ => {
            *WAITING.lock() = Some(read(text)?);
            super::wake();
        }
    }
    Some(())
}

pub fn take() -> Option<Request> {
    WAITING.lock().take()
}

pub fn is_waiting() -> bool {
    WAITING.lock().is_some()
}

pub fn is_preferred() -> bool {
    IS_PREFERRED.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_has_a_name_and_a_password_or_a_key() {
        let wanted = |text: &[u8]| match read(text) {
            Some(Request::Join(Wanted { name, key })) => Some((name, key)),
            _ => None,
        };
        let (name, key) = wanted(b"join\nIEEE\npassword\n").unwrap();
        assert_eq!((&name[..], &key.unwrap()[..4]), (&b"IEEE"[..], &[0xF4, 0x2C, 0x6F, 0xC5][..]));
        let hex = [&b"join\nhome\n"[..], &b"0f".repeat(32)].concat();
        assert_eq!(wanted(&hex).unwrap().1, Some([0x0F; 32]));
        assert_eq!(wanted(b"join\ncafe").unwrap().1, None);
        for wrong in [&b"join"[..], b"join\n\npassword", b"join\nhome\nshort", b"dance", b""] {
            assert!(read(wrong).is_none());
        }
        assert!(matches!(read(b"scan\n"), Some(Request::Scan)) && matches!(read(b"leave"), Some(Request::Leave)));
    }
}
