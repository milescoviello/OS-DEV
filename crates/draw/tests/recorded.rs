use draw::{Rect, Surface};
use testkit::{Fold, Recording, Rng};

const WIDTH: usize = 97;
const HEIGHT: usize = 61;
const ROW: usize = 104;
const PICTURE: usize = 64 * 64;

fn near(rng: &mut Rng, size: usize) -> i32 {
    rng.below(size as u32 * 2) as i32 - size as i32 / 2
}

fn bytes(pixels: &[u32]) -> Vec<u8> {
    pixels.iter().flat_map(|pixel| pixel.to_le_bytes()).collect()
}

struct Screen {
    rng: Rng,
    fold: Fold,
    clip: Rect,
    picture: Vec<u32>,
}

impl Screen {
    fn near(&mut self, size: usize) -> i32 {
        near(&mut self.rng, size)
    }

    fn rect(&mut self) -> Rect {
        let [x, y] = [WIDTH, HEIGHT].map(|size| self.near(size));
        let [width, height] = [WIDTH, HEIGHT].map(|size| self.near(size));
        Rect::new(x, y, width, height)
    }

    fn draw(&mut self, back: &mut [u32]) {
        let [x, y] = [WIDTH, HEIGHT].map(|size| self.near(size));
        let [width, height] = [WIDTH, HEIGHT].map(|size| self.near(size));
        let area = Rect::new(x, y, width, height);
        let color = self.rng.next_u64() as u32;
        let kind = self.rng.below(9);
        let mut surface = Surface::new(back, [WIDTH, HEIGHT], WIDTH).unwrap().clipped(self.clip);
        let rng = &mut self.rng;
        match kind {
            0 => {
                let start = [WIDTH, HEIGHT].map(|size| near(rng, size));
                self.clip = Rect::between(start, [WIDTH, HEIGHT].map(|size| near(rng, size)));
            }
            1 => self.clip = Rect::EVERYTHING,
            2 => surface.fill(area, color),
            3 => surface.glyph(x, y, color as u8, color >> 8, Some(rng.next_u64() as u32)),
            4 => surface.glyph(x, y, color as u8, color >> 8, None),
            5 => {
                let text = [33 + rng.below(90) as u8, 33 + rng.below(90) as u8];
                surface.text(x, y, &text, color, 1 + rng.below(3) as i32);
            }
            6 => {
                let size = [1 + rng.below(40), 1 + rng.below(40)];
                surface.copy_picture(x, y, &self.picture, size, 1 + rng.below(3));
            }
            7 => surface.set_pixel(x, y, color),
            _ => {
                let whole = Surface::new(back, [WIDTH, HEIGHT], WIDTH).unwrap();
                self.fold.number(whole.pixel(x, y).unwrap_or(0));
            }
        }
    }
}

#[test]
fn draws_like_the_c() {
    let mut recording = Recording::open("drawing");
    let mut rng = Rng::new(0xD4A3);
    let picture: Vec<u32> = (0..PICTURE).map(|_| rng.next_u64() as u32).collect();
    let mut screen = Screen { rng, fold: Fold::default(), clip: Rect::EVERYTHING, picture };
    let (mut display, mut back) = (vec![0; ROW * HEIGHT], vec![0; WIDTH * HEIGHT]);
    let mut shown: Option<Vec<u32>> = None;
    for part in 0..40 {
        (0..200).for_each(|_| screen.draw(&mut back));
        screen.fold.bytes(&bytes(&back));
        let mut surface = Surface::new(&mut display, [WIDTH, HEIGHT], ROW).unwrap();
        if part % 2 == 0 {
            surface.copy_part(&back, screen.rect());
        } else if let Some(shown) = &mut shown {
            surface.copy_changes(&back, shown);
        } else {
            surface.copy_part(&back, Rect::EVERYTHING);
            shown = Some(back.clone());
        }
        screen.fold.bytes(&bytes(&display));
        recording.check_fold("drawing", &mut screen.fold);
    }
    check_scrolling(&mut recording, &mut screen, &mut display[..WIDTH * HEIGHT]);
    recording.finish();
}

fn check_scrolling(recording: &mut Recording, screen: &mut Screen, display: &mut [u32]) {
    for _ in 0..20 {
        let mut surface = Surface::new(display, [WIDTH, HEIGHT], WIDTH).unwrap();
        if screen.rng.below(5) == 0 {
            surface.fill(Rect::EVERYTHING, screen.rng.next_u64() as u32);
        }
        for _ in 0..9 {
            let [x, y] = [WIDTH, HEIGHT].map(|size| screen.near(size));
            let character = screen.rng.next_u64() as u8;
            surface.glyph(x, y, character, screen.rng.next_u64() as u32, Some(0));
        }
        let lines = screen.rng.below(HEIGHT as u32 + 1);
        surface.scroll_up(lines, screen.rng.next_u64() as u32);
        screen.fold.bytes(&bytes(display));
    }
    recording.check_fold("scrolling", &mut screen.fold);
}
