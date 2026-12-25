#![no_std]
#![no_main]

use ulib::keys::{ESCAPE, Mouse, mouse, poll_key};
use ulib::{Canvas, canvas, sleep_ms};

const WIDTH: i32 = 320;
const HEIGHT: i32 = 240;
const FRACTION_BITS: u32 = 28;
const ONE: i64 = 1 << FRACTION_BITS;
const MOST_STEPS: u32 = 150;

struct View {
    middle: [i64; 2],
    scale: i64,
}

const WHOLE: View = View { middle: [-3 * ONE / 4, 0], scale: 3 * ONE / WIDTH as i64 };

fn steps_until_escape([real, imaginary]: [i64; 2]) -> u32 {
    let (mut x, mut y) = (0i64, 0i64);
    for step in 0..MOST_STEPS {
        let [x_square, y_square] = [x, y].map(|part| (part * part) >> FRACTION_BITS);
        if x_square + y_square > 4 * ONE {
            return step;
        }
        y = ((x * y) >> (FRACTION_BITS - 1)) + imaginary;
        x = x_square - y_square + real;
    }
    MOST_STEPS
}

fn color(steps: u32) -> u32 {
    if steps == MOST_STEPS {
        return 0;
    }
    u32::from_be_bytes([0, (steps * 8) as u8, (steps * 5 + 80) as u8, (steps * 11 + 160) as u8])
}

impl View {
    fn at(&self, x: i32, y: i32) -> [i64; 2] {
        [
            self.middle[0] + i64::from(x - WIDTH / 2) * self.scale,
            self.middle[1] + i64::from(y - HEIGHT / 2) * self.scale,
        ]
    }

    fn show(&self, canvas: &mut Canvas) {
        for (y, row) in (0..).zip(canvas.rows_mut()) {
            (0..).zip(row).for_each(|(x, pixel)| *pixel = color(steps_until_escape(self.at(x, y))));
        }
        canvas.show();
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    let mut view = WHOLE;
    view.show(&mut canvas);
    let mut before = Mouse::default();
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b'r') => {
                view = WHOLE;
                view.show(&mut canvas);
            }
            _ => {}
        }
        let now = mouse();
        if now.is_left_down && !before.is_left_down && now.x >= 0 {
            view = View { middle: view.at(now.x, now.y), scale: view.scale / 2 };
            view.show(&mut canvas);
        } else if now.is_right_down && !before.is_right_down {
            view.scale *= 2;
            view.show(&mut canvas);
        }
        before = now;
        sleep_ms(20);
    }
}

ulib::main!(run);
