use alloc::vec::Vec;

use number::{pow, sqrt};

use crate::cursor::{Arithmetic, Cursor};
use crate::functions::{Angles, E, PI, angle_of};

const LONGEST_NAME: usize = 8;

struct Expression<'a> {
    cursor: Cursor<'a>,
    is_wrong: bool,
    angles: Angles,
    x: f64,
}

pub fn value(formula: &[u8], x: f64, angles: Angles) -> Option<f64> {
    let mut expression = Expression { cursor: Cursor::new(formula), is_wrong: false, angles, x };
    let value = expression.sum();
    (expression.cursor.is_at_end() && !expression.is_wrong && value.is_finite()).then_some(value)
}

pub fn integral(formula: &[u8], [from, to]: [f64; 2], angles: Angles) -> Option<f64> {
    const STEPS: u32 = 2000;
    let step = (to - from) / f64::from(STEPS);
    let mut sum = 0.0;
    for index in 0..=STEPS {
        let weight = match index {
            0 | STEPS => 1.0,
            _ if index.is_multiple_of(2) => 2.0,
            _ => 4.0,
        };
        sum += weight * value(formula, from + f64::from(index) * step, angles)?;
    }
    Some(sum * step / 3.0)
}

pub fn slope(formula: &[u8], x: f64, step: f64, angles: Angles) -> Option<f64> {
    let (after, before) = (value(formula, x + step, angles)?, value(formula, x - step, angles)?);
    Some((after - before) / (2.0 * step))
}

fn halve(formula: &[u8], mut low: [f64; 2], mut high: f64, angles: Angles) -> f64 {
    const ROUNDS: usize = 60;
    for _ in 0..ROUNDS {
        let middle = (low[0] + high) * 0.5;
        let Some(y) = value(formula, middle, angles) else { break };
        if low[1] < 0.0 && y < 0.0 || low[1] > 0.0 && y > 0.0 {
            low = [middle, y];
        } else {
            high = middle;
        }
    }
    (low[0] + high) * 0.5
}

pub fn roots(formula: &[u8], [from, to]: [f64; 2], samples: u32, most: usize, angles: Angles) -> Vec<f64> {
    let step = (to - from) / f64::from(samples);
    let closest = (to - from) * 1e-6;
    let mut roots: Vec<f64> = Vec::new();
    let mut before: Option<[f64; 2]> = None;
    for index in 0..=samples {
        if roots.len() == most {
            break;
        }
        let x = from + f64::from(index) * step;
        let here = value(formula, x, angles).map(|y| [x, y]);
        let root = match (before, here) {
            (_, Some([x, 0.0])) => Some(x),
            (Some(low), Some([high, y])) if low[1] < 0.0 && y > 0.0 || low[1] > 0.0 && y < 0.0 => {
                Some(halve(formula, low, high, angles))
            }
            _ => None,
        };
        roots.extend(root.filter(|root| roots.last().is_none_or(|last| root - last > closest)));
        before = here;
    }
    roots
}

impl Expression<'_> {
    fn call(&mut self, name: &[u8]) -> Option<f64> {
        let a = self.sum();
        let b = self.cursor.eat_after_spaces(b",").then(|| self.sum());
        self.is_wrong |= !self.cursor.eat_after_spaces(b")");
        let Some(b) = b else { return self.angles.call(name, a) };
        Some(match name {
            b"min" if a < b => a,
            b"max" if a > b => a,
            b"min" | b"max" => b,
            b"hypot" => sqrt(a * a + b * b),
            b"atan2" => self.angles.angle(angle_of(a, b)),
            _ => return None,
        })
    }

    fn named(&mut self) -> Option<f64> {
        let mut room = [0; LONGEST_NAME];
        let name = self.cursor.word(usize::MAX, |byte| byte.is_ascii_alphanumeric());
        let lower = room.get_mut(..name.len()).unwrap_or_default();
        lower.iter_mut().zip(name).for_each(|(lower, byte)| *lower = byte.to_ascii_lowercase());
        if self.cursor.eat_after_spaces(b"(") {
            return self.call(lower);
        }
        match &*lower {
            b"x" => Some(self.x),
            b"pi" => Some(PI),
            b"e" => Some(E),
            _ => None,
        }
    }

    fn factor(&mut self) -> f64 {
        self.cursor.skip_spaces();
        if self.cursor.eat(b"(") {
            let value = self.sum();
            self.is_wrong |= !self.cursor.eat_after_spaces(b")");
            return value;
        }
        let is_name = self.cursor.peek().is_some_and(|byte| byte.is_ascii_alphabetic());
        let value = if is_name { self.named() } else { self.cursor.number() };
        self.is_wrong |= value.is_none();
        value.unwrap_or(0.0)
    }
}

impl<'a> Arithmetic<'a> for Expression<'a> {
    fn cursor(&mut self) -> &mut Cursor<'a> {
        &mut self.cursor
    }

    fn operand(&mut self) -> f64 {
        self.cursor.skip_spaces();
        if self.cursor.eat(b"-") {
            return -self.operand();
        }
        if self.cursor.eat(b"+") {
            return self.operand();
        }
        let base = self.factor();
        if self.cursor.eat_after_spaces(b"^") { pow(base, self.operand()) } else { base }
    }
}
