use core::fmt::Write;

use crate::Terminal;
use crate::escape::Answer;

pub const LEFT: u8 = 0;
pub const WHEEL_UP: u8 = 64;
pub const WHEEL_DOWN: u8 = 65;
pub const DRAGS: u8 = 32;

#[derive(Clone, Copy)]
pub(crate) struct Wishes {
    presses: bool,
    drags: bool,
    pub is_extended: bool,
}

impl Wishes {
    pub const NONE: Self = Self { presses: false, drags: false, is_extended: false };

    pub fn change(&mut self, mode: i32, is_on: bool) {
        (self.presses, self.drags) = (is_on, is_on && mode != 1000);
    }
}

impl Terminal {
    pub fn wants_mouse(&self) -> bool {
        self.mouse.presses
    }

    pub fn mouse_report(&self, button: u8, [row, column]: [i32; 2], is_pressed: bool) -> Option<Answer> {
        const FIRST: i32 = 33;
        const LAST: i32 = 0x7F;
        const LET_GO: u8 = 3;
        let is_wanted = if button & DRAGS != 0 { self.mouse.drags } else { self.mouse.presses };
        is_wanted.then_some(())?;
        let [row, column] = [row.clamp(0, self.lines as i32 - 1), column.clamp(0, self.columns as i32 - 1)];
        let mut answer = Answer::EMPTY;
        if self.mouse.is_extended {
            let end = if is_pressed { 'M' } else { 'm' };
            write!(answer, "\x1b[<{button};{};{}{end}", column + 1, row + 1).ok()?;
        } else {
            let button = if is_pressed { button } else { LET_GO };
            let [column, row] = [column, row].map(|place| char::from((place + FIRST).min(LAST) as u8));
            write!(answer, "\x1b[M{}{column}{row}", char::from(button + b' ')).ok()?;
        }
        Some(answer)
    }
}
