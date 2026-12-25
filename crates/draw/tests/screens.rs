use draw::Surface;
use image::bmp;
use testkit::{Fold, Recording, Rng};

const MOST: [usize; 2] = [512, 384];

#[test]
fn screens_and_pictures_are_saved_like_in_the_c() {
    let mut recording = Recording::open("screens");
    let mut fold = Fold::default();
    let mut rng = Rng::new(0x5C2EE);
    let mut display: Vec<u32> = (0..1300 * 900).map(|_| rng.next_u64() as u32).collect();
    let picture: Vec<u32> = (0..64 * 64).map(|_| rng.next_u64() as u32).collect();
    for size in [[1300, 900], [1040, 800], [512, 384], [320, 200], [1024, 300]] {
        let surface = Surface::new(&mut display, size, size[0]).unwrap();
        let ([width, height], pixel) = surface.sample(MOST);
        fold.bytes(&bmp::encode([width, height], &pixel).unwrap());
        recording.check_fold("screen as bmp", &mut fold);
        let points = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let rgb: Vec<u8> = points.flat_map(|(x, y)| pixel(x, y).to_be_bytes().into_iter().skip(1)).collect();
        fold.number(width as i64);
        fold.bytes(&rgb);
        recording.check_fold("screen for png", &mut fold);
    }
    for width in 1..=9 {
        fold.bytes(&bmp::encode([width, 7], |x, y| picture[y * width + x]).unwrap());
    }
    recording.check_fold("pictures as bmp", &mut fold);
    recording.finish();
}
