use std::path::Path;

use codec::deflate::Matcher;
use codec::{crc32, gzip, inflate::inflate, tar, wav, zip};
use testkit::{Fold, Recording, Rng};

fn fill(rng: &mut Rng, len: usize) -> Vec<u8> {
    let kind = rng.below(4);
    let mut data = Vec::with_capacity(len);
    for i in 0..len {
        let byte = match kind {
            0 => rng.byte(),
            1 => b"the quick brown fox "[rng.below(20)],
            2 if i > 40 && rng.below(8) != 0 => data[i - 1 - rng.below(40)],
            _ => (i / 97) as u8,
        };
        data.push(byte);
    }
    data
}

fn number(len: Option<usize>) -> i64 {
    len.map_or(-1, |len| len as i64)
}

fn load(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../disk").join(name)).unwrap()
}

fn damage(rng: &mut Rng, bytes: &[u8], changes: usize, value: fn(&mut Rng) -> u8) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    for _ in 0..changes {
        let at = rng.below(bytes.len() as u32);
        bytes[at] = value(rng);
    }
    bytes
}

fn result(fold: &mut Fold, out: &[u8], len: Option<usize>) {
    fold.number(number(len));
    if let Some(len) = len.filter(|&len| len > 0) {
        fold.bytes(&out[..len]);
    }
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("codec");
    let mut rng = Rng::new(0xDEF1A7E);
    let mut fold = Fold::default();
    let mut matcher = Box::new(Matcher::new());
    let mut packed = vec![0; 80_000];
    let mut out = vec![0; 80_000];
    for i in 0..300 {
        let len = if i < 40 { i } else { rng.below(if i < 290 { 3000 } else { 70_000 }) };
        let data = fill(&mut rng, len);
        let room = if i % 16 == 15 { rng.below(400) } else { packed.len() };
        let len = gzip::compress(&mut matcher, &data, &mut packed[..room]);
        result(&mut fold, &packed, len);
    }
    recording.check_fold("compress", &mut fold);

    for _ in 0..6000 {
        let len = rng.below(600);
        let data = fill(&mut rng, len);
        let len = gzip::compress(&mut matcher, &data, &mut packed).unwrap();
        let changes = rng.below(3);
        let damaged = damage(&mut rng, &packed[..len], changes, Rng::byte);
        let len = if rng.below(8) == 0 { rng.below(len as u32) } else { len };
        let len = gzip::decompress(&damaged[..len], &mut out[..700]);
        result(&mut fold, &out, len);
        let len = rng.below(200);
        let raw: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        let len = inflate(&raw, &mut out[..5000]);
        result(&mut fold, &out, len);
    }
    recording.check_fold("decompress", &mut fold);

    let zipped = load("TEST.ZIP");
    let len = gzip::decompress(&load("TEST.TGZ"), &mut out).unwrap();
    let tarred = out[..len].to_vec();
    for i in 0..4000 {
        let changes = if i > 0 { 1 + rng.below(3) } else { 0 };
        let damaged = damage(&mut rng, &zipped, changes, Rng::byte);
        let mut file = |name: &[u8], data: &[u8]| {
            fold.bytes(name);
            fold.bytes(data);
        };
        let count = zip::extract(&damaged, &mut out[..4000], &mut file);
        fold.number(number(count));
        let changes = if i > 0 { 1 + rng.below(3) } else { 0 };
        let damaged = damage(&mut rng, &tarred, changes, |rng| b'0' + rng.below(9) as u8);
        let len = if i % 5 != 0 { damaged.len() } else { rng.below(damaged.len() as u32) };
        let mut file = |name: &[u8], data: &[u8]| {
            fold.bytes(name);
            fold.bytes(data);
        };
        let count = tar::extract(&damaged[..len], &mut file);
        fold.number(number(count));
    }
    recording.check_fold("archives", &mut fold);

    let sound = b"RIFF....WAVELIST\x05\0\0\0infoXYfmt \x12\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0\0\0\
        data\x0a\0\0\0abcdefghij\0";
    for i in 0..6000 {
        let changes = if i > 0 { 1 + rng.below(3) } else { 0 };
        let damaged = damage(&mut rng, sound, changes, |rng| rng.below(5) as u8);
        let len = if i % 4 != 0 { sound.len() } else { rng.below(sound.len() as u32) };
        let sound = wav::parse(&damaged[..len]);
        fold.number(sound.is_some());
        if let Some(sound) = sound {
            fold.number(sound.channels);
            fold.number(sound.rate);
            fold.number(sound.samples.start as i64);
            fold.number(sound.samples.len() as i64);
        }
    }
    recording.check_fold("sounds", &mut fold);
    recording.finish();
}

#[test]
fn a_file_that_expands_past_its_room_is_refused() {
    let mut packed = vec![0; 4000];
    let len = gzip::compress(&mut Box::new(Matcher::new()), &[0; 100_000], &mut packed).unwrap();
    assert_eq!(gzip::decompress(&packed[..len], &mut vec![0; 99_999]), None);
    assert_eq!(gzip::decompress(&packed[..len], &mut vec![0; 100_000]), Some(100_000));
}

#[test]
fn lists_name_the_files_that_come_out() {
    fn files<'a>(entries: impl Iterator<Item = codec::Entry<'a>>) -> Vec<(Vec<u8>, usize)> {
        entries.filter(|entry| !entry.is_directory).map(|entry| (entry.name.to_vec(), entry.size)).collect()
    }
    let mut room = vec![0; 1 << 20];
    let mut extracted = Vec::new();
    let zipped = load("TEST.ZIP");
    zip::extract(&zipped, &mut room, |name, data| extracted.push((name.to_vec(), data.len())));
    assert_eq!(files(zip::list(&zipped).unwrap()), extracted);

    let len = gzip::decompress(&load("TEST.TGZ"), &mut room).unwrap();
    extracted.clear();
    tar::extract(&room[..len], |name, data| extracted.push((name.to_vec(), data.len())));
    assert_eq!(files(tar::list(&room[..len])), extracted);
}

#[test]
fn crc32_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn sounds_are_brought_to_48_khz_as_the_c_did() {
    let mut recording = Recording::open("music");
    let (mut rng, mut fold) = (Rng::new(47), Fold::default());
    for _ in 0..3000 {
        let len = rng.below(513) as u32;
        let rates = [8000, 11_025, 22_050, 44_100, 48_000, 96_000, 1 + rng.below(200_000) as u32];
        let channels = 1 + rng.below(2) as u8;
        let rate = rates[rng.below(7)];
        let mut file = [&b"RIFF....WAVEfmt \x10\0\0\0\x01\0"[..], &[channels, 0], &rate.to_le_bytes()].concat();
        file.extend(b"\0\0\0\0\x04\0\x10\0data");
        file.extend(len.to_le_bytes());
        file.extend((0..len).map(|_| rng.byte()));
        let frames: Vec<_> = wav::parse(&file).unwrap().frames_at(48_000, &file).collect();
        frames.as_flattened().iter().for_each(|&sample| fold.number(sample));
        fold.number(frames.len() as i64);
    }
    recording.check_fold("sounds at 48 kHz", &mut fold);
    recording.finish();
}
