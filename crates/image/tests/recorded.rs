use std::path::{Path, PathBuf};

use codec::deflate::Matcher;
use image::gif::decode_animation;
use image::png;
use testkit::{Fold, Recording, Rng};

const MARKUP: &[u8] = b"0123456789.-+eE%,() \"'<>/=#;:MLHVCSQTAZmlhvcsqtaz";

fn decode(fold: &mut Fold, data: &[u8]) {
    let image = image::decode(data);
    fold.number(image.as_ref().map_or(-1, |image| image.width as i64));
    if let Some(image) = image {
        fold.bytes(&image.rgba);
    }
    if data[0] != b'G' {
        return;
    }
    let mut frames = vec![0; 64 * 48 * 4 * 8];
    let mut delays = [0; 8];
    let Some(animation) = decode_animation(data, &mut frames, &mut delays) else { return fold.number(-1) };
    fold.number(animation.frames as i64);
    for &delay in &delays[..animation.frames] {
        fold.number(delay);
    }
    fold.bytes(&frames[..animation.width * animation.height * 4 * animation.frames]);
}

fn pictures() -> Vec<PathBuf> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/pictures");
    let mut paths: Vec<_> = folder.read_dir().unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("images");
    let mut rng = Rng::new(0x1A6E5);
    let mut fold = Fold::default();
    for path in pictures() {
        let file = std::fs::read(&path).unwrap();
        let len = file.len() as u32;
        decode(&mut fold, &file);
        recording.check_fold(path.file_name().unwrap().to_str().unwrap(), &mut fold);
        for i in 0..400 {
            let mut damaged = file.clone();
            for _ in 0..1 + rng.below(3) {
                let at = rng.below(if i % 2 == 1 { len } else { len.min(200) });
                damaged[at] = if file[0] == b'<' { rng.pick(MARKUP) } else { rng.byte() };
            }
            let end = if i % 8 != 0 { file.len() } else { 60 + rng.below(len - 60) };
            decode(&mut fold, &damaged[..end]);
        }
        recording.check_fold("damaged", &mut fold);
    }

    let mut matcher = Box::new(Matcher::new());
    let mut out = vec![0; 200_000];
    for i in 0..200 {
        let (width, height, noise) = (1 + rng.below(60), 1 + rng.below(60), rng.below(3));
        let mut byte = |k: usize| if rng.below(8) < noise { rng.byte() } else { (k / 7) as u8 };
        let rgb: Vec<u8> = (0..width * height * 3).map(&mut byte).collect();
        let room = if i % 8 != 0 { out.len() } else { rng.below(6000) };
        let len = png::encode(&mut matcher, &rgb, width, &mut out[..room]);
        fold.number(len.map_or(-1, |len| len as i64));
        if let Some(len) = len {
            fold.bytes(&out[..len]);
        }
    }
    recording.check_fold("written", &mut fold);
    recording.finish();
}

#[test]
fn a_restart_interval_without_a_value_is_refused() {
    for file in [&[0xFF, 0xD8, 0xFF, 0xDD, 0, 2][..], &[0xFF, 0xD8, 0xFF, 0xDD, 0, 3, 0]] {
        assert!(image::decode(file).is_none());
    }
}
