use alloc::vec::Vec;

use codec::{gzip, tar, zip};
use crypto::sha2::sha256;

use super::{Arguments, calls};
use crate::{compress, disk_cipher, files};

const LARGEST: usize = 32 << 20;

pub fn read_start(path: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut data = zeros(most)?;
    let len = files::read_at(path, 0, &mut data).ok()?;
    data.truncate(len);
    Some(data)
}

/// Some files do not know their size, so this reads until one ends before the room does.
pub fn read_whole(path: &[u8]) -> Option<Vec<u8>> {
    const FIRST: usize = 64 << 10;
    let sizes = core::iter::successors(Some(FIRST), |size| Some(size * 2)).take_while(|&size| size <= LARGEST);
    for size in sizes {
        let data = read_start(path, size)?;
        if data.len() < size {
            return Some(data);
        }
    }
    None
}

fn zeros(len: usize) -> Option<Vec<u8>> {
    let mut zeros = Vec::new();
    zeros.try_reserve_exact(len).ok()?;
    zeros.resize(len, 0);
    Some(zeros)
}

fn unpack(a: &Arguments) -> Option<usize> {
    const SMALLEST: usize = 18;
    let packed = read_whole(a.path(0)?.bytes()).filter(|packed| packed.len() >= SMALLEST)?;
    let size = u32::from_le_bytes(*packed.last_chunk()?) as usize;
    let mut out = zeros(Some(size.max(1)).filter(|&size| size <= LARGEST)?)?;
    let len = gzip::decompress(&packed, &mut out)?;
    save(a, &out[..len])
}

fn pack(a: &Arguments) -> Option<usize> {
    let data = read_whole(a.path(0)?.bytes())?;
    let mut out = zeros(data.len() + data.len() / 2 + 1024)?;
    let len = compress::pack(&data, &mut out)?;
    save(a, &out[..len])
}

fn save(a: &Arguments, data: &[u8]) -> Option<usize> {
    if !data.is_empty() {
        files::write(a.path(1)?.bytes(), data).ok()?;
    }
    Some(data.len())
}

/// The boot volume only knows names of eight and three letters.
fn short_name(name: &[u8]) -> Option<Vec<u8>> {
    let name = name.rsplit(|&byte| byte == b'/').next()?;
    let dot = name.iter().rposition(|&byte| byte == b'.');
    let (start, end) = name.split_at(dot.unwrap_or(name.len()));
    let mut short: Vec<u8> = start.iter().take(8).chain(end.iter().take(4)).map(u8::to_ascii_uppercase).collect();
    short.truncate(12);
    (!short.is_empty() && short != b".").then_some(short)
}

fn save_each(extract: impl FnOnce(&mut dyn FnMut(&[u8], &[u8])) -> Option<usize>) -> Option<usize> {
    let mut count = 0;
    extract(&mut |name, data| {
        if short_name(name).is_some_and(|name| files::write(&name, data).is_ok()) {
            count += 1;
        }
    })?;
    Some(count)
}

fn extract_zip(a: &Arguments) -> Option<usize> {
    const LARGEST_FILE: usize = 1 << 20;
    let archive = read_whole(a.path(0)?.bytes())?;
    let mut room = zeros(LARGEST_FILE)?;
    save_each(|save| zip::extract(&archive, &mut room, save))
}

fn extract_tar(a: &Arguments) -> Option<usize> {
    const LARGEST_UNPACKED: usize = 4 << 20;
    const GZIP: &[u8] = &[0x1F, 0x8B];
    let mut archive = read_whole(a.path(0)?.bytes()).filter(|archive| !archive.is_empty())?;
    if archive.len() > GZIP.len() && archive.starts_with(GZIP) {
        let mut unpacked = zeros(LARGEST_UNPACKED)?;
        let len = gzip::decompress(&archive, &mut unpacked).filter(|&len| len > 0)?;
        unpacked.truncate(len);
        archive = unpacked;
    }
    save_each(|save| tar::extract(&archive, save))
}

/// The same call encrypts and decrypts.
fn encrypt(a: &Arguments) -> Option<usize> {
    let path = a.path(0)?;
    let mut data = read_whole(path.bytes())?;
    let key = sha256(&a.text(1)?);
    let (key, start) = key.split_at(16);
    disk_cipher::apply(&mut data, key.try_into().ok()?, start.try_into().ok()?);
    files::write(path.bytes(), &data).ok()
}

calls! {
    SYS_gunzip WPATH |a| => unpack(a)?;
    SYS_gzip WPATH |a| => pack(a)?;
    SYS_unzip WPATH |a| => extract_zip(a)?;
    SYS_untar WPATH |a| => extract_tar(a)?;
    SYS_crypt WPATH |a| => encrypt(a)?;
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn names_are_cut_to_what_the_boot_volume_knows() {
        let short = |name: &str| short_name(name.as_bytes()).map(|name| String::from_utf8(name).unwrap());
        assert_eq!(short("a/b/readme.markdown").as_deref(), Some("README.MAR"));
        assert_eq!(short("averylongname.c").as_deref(), Some("AVERYLON.C"));
        assert_eq!(short("a.b.c").as_deref(), Some("A.B.C"));
        assert_eq!(short("dir/"), None);
        assert_eq!(short("."), None);
    }
}
