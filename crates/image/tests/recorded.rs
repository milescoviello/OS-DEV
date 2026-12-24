use std::path::{Path, PathBuf};

use image::gif::decode_animation;
use testkit::{Fold, Recording, Rng};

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
                damaged[at] = rng.byte();
            }
            let end = if i % 8 != 0 { file.len() } else { 60 + rng.below(len - 60) };
            decode(&mut fold, &damaged[..end]);
        }
        recording.check_fold("damaged", &mut fold);
    }
    recording.finish();
}
