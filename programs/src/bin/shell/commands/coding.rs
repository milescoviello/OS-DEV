use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use codec::crc32;
use shell::quote::unmarked;
use ulib::files;
use ulib::system::{Name, encrypt, sha1, sha256, sha512, store_content, stored_content};

use super::super::words::Words;
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("sha1", Something, |shell, names| show_hashes(shell, names, "sha1", sha1)),
    ("sha256", Something, |shell, names| show_hashes(shell, names, "sha256", sha256)),
    ("sha512", Something, |shell, names| show_hashes(shell, names, "sha512", sha512)),
    ("crc32", Something, checksum),
    ("base64", Something, base64),
    ("crypt", Something, crypt),
    ("cas", Anything, content_store),
];

fn show_hashes(shell: &mut Shell, names: &[u8], command: &str, hash: fn(Name, &mut [u8]) -> Option<u64>) {
    let mut words = Words(names);
    if words.is_empty() {
        say!(shell, "usage: ", command, " <file>...\n");
    }
    while let Some(name) = words.next() {
        let mut room = [0; 136];
        if hash(Name(&name), &mut room).is_some() {
            let hash = room.split(|&byte| byte == 0).next().unwrap_or_default();
            say!(shell, "  ", hash, "  ", name, "\n");
        } else {
            say!(shell, command, ": no such file: ", name, "\n");
            shell.status = 1;
        }
    }
}

fn checksum(shell: &mut Shell, names: &[u8]) {
    let mut words = Words(names);
    if words.is_empty() {
        say!(shell, "usage: crc32 <file>...\n");
    }
    while let Some(name) = words.next() {
        match shell.read(&name) {
            Some(text) => say!(shell, format!("  {:08x}  ", crc32(&text)), name, "\n"),
            None => say!(shell, "crc32: no such file: ", name, "\n"),
        }
    }
}

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn decoded(text: &[u8]) -> Vec<u8> {
    let letters = text.iter().filter(|byte| !matches!(byte, b'\n' | b'\r' | b' ' | b'\t'));
    let values = letters.map_while(|byte| LETTERS.iter().position(|letter| letter == byte));
    let (mut out, mut bits, mut len) = (Vec::new(), 0_u32, 0);
    for value in values {
        bits = bits << 6 | value as u32;
        len += 6;
        if len >= 8 {
            len -= 8;
            out.push((bits >> len) as u8);
        }
    }
    out
}

fn encoded(bytes: &[u8]) -> [u8; 4] {
    let byte = |index: usize| bytes.get(index).copied().map_or(0, u32::from);
    let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
    core::array::from_fn(
        |index| {
            if index > bytes.len() { b'=' } else { LETTERS[(bits >> (18 - 6 * index) & 63) as usize] }
        },
    )
}

fn base64(shell: &mut Shell, rest: &[u8]) {
    const BYTES_PER_LINE: usize = 30;
    let mut words = Words(rest);
    if words.take(b"-d ") {
        let text = words.next().and_then(|name| shell.read(&name));
        let out_name = words.next().unwrap_or_else(|| b"OUT".to_vec());
        let Some(text) = text else {
            return say!(shell, "base64: no such file (usage: base64 -d <file> [out])\n");
        };
        let bytes = decoded(&text);
        if files::write(&out_name, &bytes) {
            say!(shell, "base64: wrote ", out_name, format!(" ({} bytes)\n", bytes.len()));
        } else {
            shell.error("base64: write failed\n");
        }
        return;
    }
    let Some(text) = words.next().and_then(|name| shell.read(&name)) else {
        return say!(shell, "base64: no such file\n");
    };
    for line in text.chunks(BYTES_PER_LINE) {
        let letters: Vec<u8> = line.chunks(3).flat_map(encoded).collect();
        say!(shell, letters, "\n");
    }
}

fn crypt(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let name = words.next().unwrap_or_default();
    let password = unmarked(words.rest());
    if name.is_empty() || password.is_empty() {
        say!(shell, "usage: crypt <file> <pass>\n");
    } else if encrypt(Name(&name), Name(&password)).is_none() {
        shell.error("crypt: failed\n");
    } else {
        say!(shell, "crypt: ", name, " (run again to reverse)\n");
    }
}

fn key(text: &[u8]) -> Option<[u8; 32]> {
    let digit = |index: usize| char::from(*text.get(index)?).to_digit(16);
    let mut key = [0; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = (digit(2 * index)? << 4 | digit(2 * index + 1)?) as u8;
    }
    Some(key)
}

fn content_store(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = (256 << 10) - 1;
    let mut words = Words(rest);
    if words.take(b"store ") {
        let name = words.marked().unwrap_or_default();
        let Some(text) = shell.read_or_complain("cas", name) else { return };
        let mut key = [0; 32];
        if store_content(&text, &mut key).is_some() {
            key.iter().for_each(|byte| say!(shell, format!("{byte:02x}")));
            say!(shell, "\n");
        } else {
            say!(shell, "cas: store full\n");
            shell.status = 1;
        }
    } else if words.take(b"fetch ") {
        let Some(key) = key(words.rest()) else {
            say!(shell, "cas: fetch needs a 64-hex-char key\n");
            shell.status = 1;
            return;
        };
        let mut room = vec![0; LARGEST];
        if let Some(len) = stored_content(&key, &mut room) {
            say!(shell, room[..len as usize]);
        } else {
            say!(shell, "cas: not found / integrity check failed / too big\n");
            shell.status = 1;
        }
    } else {
        let text = shell.read(b"/proc/cas").unwrap_or_else(|| b"cas: store unavailable\n".to_vec());
        say!(shell, text);
    }
}
