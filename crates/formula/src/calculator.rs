use alloc::vec::Vec;

use number::{pow, round, sqrt};

use crate::cursor::{Arithmetic, Cursor};
use crate::functions::{Angles, E, PI, angle_of, least, median, most, size, sum};

#[derive(Default)]
pub struct Calculator {
    pub angles: Angles,
    pub answer: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxError;

impl Calculator {
    pub fn value(&self, text: &[u8]) -> Result<f64, SyntaxError> {
        let mut expression = Expression { cursor: Cursor::new(text), is_wrong: false, calculator: self };
        let value = expression.any_bits();
        if expression.is_wrong || !expression.cursor.is_at_end() { Err(SyntaxError) } else { Ok(value) }
    }
}

struct Expression<'a> {
    cursor: Cursor<'a>,
    is_wrong: bool,
    calculator: &'a Calculator,
}

fn to_integer(x: f64) -> i64 {
    const LARGEST: f64 = 9.2e18;
    if !x.is_finite() {
        0
    } else if x >= LARGEST {
        i64::MAX
    } else if x <= -LARGEST {
        i64::MIN
    } else {
        x as i64
    }
}

fn shifted(value: f64, by: f64, shift: impl Fn(i64, u32) -> i64) -> f64 {
    match u32::try_from(to_integer(by)) {
        Ok(by @ 0..64) => shift(to_integer(value), by) as f64,
        _ => 0.0,
    }
}

/// Stops at infinity, which further steps do not change. Without that, a large count would take for ever.
fn repeat(mut steps: impl Iterator<Item = u64>, step: impl Fn(f64, f64) -> f64) -> f64 {
    let result = steps.try_fold(1.0, |result, index| {
        let next: f64 = step(result, index as f64);
        if next.is_finite() { Ok(next) } else { Err(next) }
    });
    result.unwrap_or_else(|infinity| infinity)
}

fn whole(x: f64) -> Option<f64> {
    let whole = round(x);
    (x.is_finite() && size(whole - x) <= 1e-9).then_some(whole)
}

fn factorial(x: f64) -> f64 {
    match whole(x) {
        Some(n) if x >= 0.0 => repeat(2..=n as u64, |product, factor| product * factor),
        _ => f64::NAN,
    }
}

fn choice(n: f64, r: f64) -> Option<(f64, f64)> {
    whole(n).zip(whole(r)).filter(|&(n, r)| n >= 0.0 && r >= 0.0 && r <= n)
}

fn permutations(n: f64, r: f64) -> f64 {
    choice(n, r).map_or(f64::NAN, |(n, r)| repeat(0..r as u64, |product, index| product * (n - index)))
}

fn combinations(n: f64, r: f64) -> f64 {
    choice(n, r).map_or(f64::NAN, |(n, r)| {
        let r = if r > n - r { n - r } else { r };
        round(repeat(1..=r as u64, |product, index| product * (n - r + index) / index))
    })
}

fn common_divisor(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a.wrapping_rem(b));
    }
    a
}

fn greatest_divisor(a: f64, b: f64) -> f64 {
    common_divisor(to_integer(a).wrapping_abs(), to_integer(b).wrapping_abs()) as f64
}

fn least_multiple(a: f64, b: f64) -> f64 {
    let [a, b] = [a, b].map(|x| to_integer(x).wrapping_abs());
    if a == 0 || b == 0 { 0.0 } else { a.wrapping_div(common_divisor(a, b)).wrapping_mul(b) as f64 }
}

fn variance(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return f64::NAN;
    }
    let mean = sum(values) / values.len() as f64;
    let squares = values.iter().fold(0.0, |squares, value| squares + (value - mean) * (value - mean));
    squares / (values.len() - 1) as f64
}

fn of_list(name: &[u8], values: &mut [f64]) -> Option<f64> {
    let count = values.len() as f64;
    Some(match name {
        b"min" => least(values).unwrap_or(f64::NAN),
        b"max" => most(values).unwrap_or(f64::NAN),
        b"hypot" => sqrt(values.iter().fold(0.0, |squares, value| squares + value * value)),
        b"gcd" => values.iter().copied().reduce(greatest_divisor).unwrap_or(0.0),
        b"lcm" => values.iter().copied().reduce(least_multiple).unwrap_or(0.0),
        b"sum" => sum(values),
        b"mean" | b"avg" if values.is_empty() => f64::NAN,
        b"mean" | b"avg" => sum(values) / count,
        b"stdev" | b"stddev" => sqrt(variance(values)),
        b"variance" | b"var" => variance(values),
        b"median" => median(values).unwrap_or(f64::NAN),
        b"count" => count,
        _ => return None,
    })
}

impl Expression<'_> {
    fn expect(&mut self, text: &[u8]) {
        self.is_wrong |= !self.cursor.eat_after_spaces(text);
    }

    fn in_brackets<const COUNT: usize>(&mut self) -> [f64; COUNT] {
        let mut before: &[u8] = b"(";
        let values = core::array::from_fn(|_| {
            self.expect(before);
            before = b",";
            if self.is_wrong { 0.0 } else { self.any_bits() }
        });
        self.expect(b")");
        values
    }

    fn list(&mut self) -> Vec<f64> {
        let mut values = Vec::new();
        self.expect(b"(");
        if self.is_wrong || self.cursor.eat_after_spaces(b")") {
            return values;
        }
        loop {
            values.push(self.any_bits());
            if !self.cursor.eat_after_spaces(b",") {
                self.expect(b")");
                return values;
            }
        }
    }

    fn named(&mut self, name: &[u8]) -> f64 {
        let angles = self.calculator.angles;
        match name {
            b"pi" => return PI,
            b"e" => return E,
            b"ans" => return self.calculator.answer,
            b"atan2" | b"npr" | b"ncr" => {
                let [a, b] = self.in_brackets();
                return match name {
                    b"atan2" => angles.angle(angle_of(a, b)),
                    b"npr" => permutations(a, b),
                    _ => combinations(a, b),
                };
            }
            _ => {}
        }
        if of_list(name, &mut []).is_some() {
            return of_list(name, &mut self.list()).unwrap_or(f64::NAN);
        }
        let [x] = self.in_brackets();
        let value = if name == b"fact" { Some(factorial(x)) } else { angles.call(name, x) };
        self.is_wrong |= value.is_none();
        value.unwrap_or(f64::NAN)
    }

    fn digits(&mut self, radix: u32) -> f64 {
        self.is_wrong |= !self.cursor.peek().is_some_and(|byte| char::from(byte).is_digit(radix));
        let mut value = 0_u64;
        while let Some(digit) = self.cursor.digit(radix) {
            value = value.wrapping_mul(radix.into()).wrapping_add(digit.into());
        }
        value as f64
    }

    fn factor(&mut self) -> f64 {
        self.cursor.skip_spaces();
        if self.cursor.eat(b"(") {
            let value = self.any_bits();
            self.expect(b")");
            return value;
        }
        if self.cursor.peek().is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_') {
            let name = self.cursor.word(usize::MAX, |byte| byte.is_ascii_alphanumeric() || byte == b'_');
            return self.named(name);
        }
        if self.cursor.eat_either([b"0x", b"0X"]) {
            return self.digits(16);
        }
        if self.cursor.eat_either([b"0b", b"0B"]) {
            return self.digits(2);
        }
        let value = self.cursor.number();
        self.is_wrong |= value.is_none();
        value.unwrap_or(0.0)
    }

    fn power(&mut self) -> f64 {
        let mut base = self.factor();
        while self.cursor.eat_after_spaces(b"!") {
            base = factorial(base);
        }
        if self.cursor.eat(b"^") { pow(base, self.operand()) } else { base }
    }

    fn shift(&mut self) -> f64 {
        let mut value = self.sum();
        loop {
            self.cursor.skip_spaces();
            if self.cursor.eat(b"<<") {
                value = shifted(value, self.sum(), i64::wrapping_shl);
            } else if self.cursor.eat(b">>") {
                value = shifted(value, self.sum(), i64::wrapping_shr);
            } else {
                return value;
            }
        }
    }

    fn common_bits(&mut self) -> f64 {
        let mut value = self.shift();
        while self.cursor.eat_after_spaces(b"&") {
            value = (to_integer(value) & to_integer(self.shift())) as f64;
        }
        value
    }

    fn any_bits(&mut self) -> f64 {
        let mut value = self.common_bits();
        while self.cursor.eat_after_spaces(b"|") {
            value = (to_integer(value) | to_integer(self.common_bits())) as f64;
        }
        value
    }
}

impl<'a> Arithmetic<'a> for Expression<'a> {
    fn cursor(&mut self) -> &mut Cursor<'a> {
        &mut self.cursor
    }

    fn operand(&mut self) -> f64 {
        self.cursor.skip_spaces();
        if self.cursor.eat(b"-") {
            -self.operand()
        } else if self.cursor.eat(b"~") {
            !to_integer(self.operand()) as f64
        } else {
            self.power()
        }
    }
}
