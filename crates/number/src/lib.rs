#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub const PI: f64 = core::f64::consts::PI;
const HALF_PI: f64 = core::f64::consts::FRAC_PI_2;
const TWO_PI: f64 = core::f64::consts::TAU;
const LN_2: f64 = core::f64::consts::LN_2;
const TWO_52: f64 = 4_503_599_627_370_496.0;
const TWO_32: f64 = 4_294_967_296.0;
const DIGITS: usize = 15;

/// What `cvttsd2si` gives: the smallest integer stands for every value that does not fit, NaN included. Index checks
/// rely on that value being negative.
pub fn to_int(x: f64) -> i32 {
    if x > -2_147_483_649.0 && x < 2_147_483_648.0 { x as i32 } else { i32::MIN }
}

pub fn to_long(x: f64) -> i64 {
    if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&x) { x as i64 } else { i64::MIN }
}

pub fn to_int_or_zero(x: f64) -> i32 {
    if x.is_nan() { 0 } else { to_int(x) }
}

pub fn to_int32(mut x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    if x.abs() >= 9.2e18 {
        x -= trunc(x / TWO_32) * TWO_32;
    }
    to_long(x) as i32
}

pub fn trunc(x: f64) -> f64 {
    if x.is_finite() && x.abs() < TWO_52 { to_long(x) as f64 } else { x }
}

pub fn floor(x: f64) -> f64 {
    let whole = trunc(x);
    if x.is_finite() && whole > x { whole - 1.0 } else { whole }
}

pub fn ceil(x: f64) -> f64 {
    let whole = trunc(x);
    if x.is_finite() && whole < x { whole + 1.0 } else { whole }
}

pub fn round(x: f64) -> f64 {
    if x.is_finite() { floor(x + 0.5) } else { x }
}

pub fn remainder(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() || a.is_infinite() || b == 0.0 {
        f64::NAN
    } else if b.is_infinite() {
        a
    } else {
        a - trunc(a / b) * b
    }
}

fn settle(mut guess: f64, steps: usize, next: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..steps {
        let better = next(guess);
        if better == guess {
            break;
        }
        guess = better;
    }
    guess
}

pub fn sqrt(x: f64) -> f64 {
    if x < 0.0 {
        f64::NAN
    } else if x == 0.0 || !x.is_finite() {
        x
    } else {
        settle(if x > 1.0 { x } else { 1.0 }, 64, |guess| 0.5 * (guess + x / guess))
    }
}

pub fn cbrt(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let size = x.abs();
    let root = settle(if size > 1.0 { size } else { 1.0 }, 80, |guess| (2.0 * guess + size / (guess * guess)) / 3.0);
    if x < 0.0 { -root } else { root }
}

pub fn ln(mut x: f64) -> f64 {
    if x <= 0.0 {
        return if x == 0.0 { f64::NEG_INFINITY } else { f64::NAN };
    }
    if !x.is_finite() {
        return x;
    }
    let mut halvings = 0;
    while x >= 2.0 {
        x *= 0.5;
        halvings += 1;
    }
    while x < 1.0 {
        x *= 2.0;
        halvings -= 1;
    }
    let t = (x - 1.0) / (x + 1.0);
    let (square, mut term, mut sum) = (t * t, t, 0.0);
    for i in (1..=25).step_by(2) {
        sum += term / f64::from(i);
        term *= square;
    }
    2.0 * sum + f64::from(halvings) * LN_2
}

pub fn exp(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    if x.is_infinite() {
        return if x < 0.0 { 0.0 } else { x };
    }
    let doublings = round(x / LN_2);
    let rest = x - doublings * LN_2;
    let (mut term, mut sum) = (1.0, 1.0);
    for i in 1..=20 {
        term *= rest / f64::from(i);
        sum += term;
    }
    let factor = if doublings >= 0.0 { 2.0 } else { 0.5 };
    let mut power = 1.0_f64;
    for _ in 0..doublings.abs() as u64 {
        power *= factor;
        if power == 0.0 || power.is_infinite() {
            break;
        }
    }
    sum * power
}

pub fn pow(base: f64, exponent: f64) -> f64 {
    if exponent == 0.0 {
        return 1.0;
    }
    if exponent == trunc(exponent) && exponent.abs() <= 1024.0 {
        let power = (0..to_int(exponent.abs())).fold(1.0, |power, _| power * base);
        return if exponent < 0.0 { 1.0 / power } else { power };
    }
    if base == 0.0 {
        0.0
    } else if base < 0.0 {
        f64::NAN
    } else {
        exp(exponent * ln(base))
    }
}

pub fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let mut x = remainder(x, TWO_PI);
    if x > PI {
        x -= TWO_PI;
    } else if x < -PI {
        x += TWO_PI;
    }
    let (mut term, mut sum, square) = (x, x, x * x);
    for i in 1..=12 {
        term *= -square / (f64::from(2 * i) * f64::from(2 * i + 1));
        sum += term;
    }
    sum
}

pub fn cos(x: f64) -> f64 {
    if x.is_finite() { sin(x + HALF_PI) } else { f64::NAN }
}

pub fn tan(x: f64) -> f64 {
    let cosine = cos(x);
    if cosine == 0.0 { f64::NAN } else { sin(x) / cosine }
}

pub fn atan(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x.is_infinite() {
        return if x < 0.0 { -HALF_PI } else { HALF_PI };
    }
    let mut size = x.abs();
    let mut halvings = 0;
    while size > 0.2 && halvings < 60 {
        size /= 1.0 + sqrt(1.0 + size * size);
        halvings += 1;
    }
    let (mut term, mut sum, square) = (size, size, size * size);
    for i in 1..=14 {
        term *= -square;
        sum += term / f64::from(2 * i + 1);
    }
    for _ in 0..halvings {
        sum *= 2.0;
    }
    if x < 0.0 { -sum } else { sum }
}

pub fn atan2(y: f64, x: f64) -> f64 {
    if x > 0.0 {
        atan(y / x)
    } else if x < 0.0 {
        atan(y / x) + if y >= 0.0 { PI } else { -PI }
    } else if y > 0.0 {
        HALF_PI
    } else if y < 0.0 {
        -HALF_PI
    } else {
        0.0
    }
}

pub fn asin(x: f64) -> f64 {
    if !(-1.0..=1.0).contains(&x) {
        f64::NAN
    } else if x.abs() == 1.0 {
        x * HALF_PI
    } else {
        atan(x / sqrt(1.0 - x * x))
    }
}

pub fn acos(x: f64) -> f64 {
    HALF_PI - asin(x)
}

pub fn sinh(x: f64) -> f64 {
    let e = exp(x);
    (e - 1.0 / e) * 0.5
}

pub fn cosh(x: f64) -> f64 {
    let e = exp(x);
    (e + 1.0 / e) * 0.5
}

pub fn tanh(x: f64) -> f64 {
    if x.abs() > 20.0 {
        return if x > 0.0 { 1.0 } else { -1.0 };
    }
    let e = exp(2.0 * x);
    (e - 1.0) / (e + 1.0)
}

const LONGEST: usize = MAX_DIGITS + 34;

pub struct Text {
    bytes: [u8; LONGEST],
    len: usize,
}

impl core::ops::Deref for Text {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl Text {
    fn new() -> Self {
        Self { bytes: [0; LONGEST], len: 0 }
    }

    fn of(text: &[u8]) -> Self {
        let mut out = Self::new();
        out.add(text);
        out
    }

    fn put(&mut self, byte: u8) {
        self.bytes[self.len] = byte;
        self.len += 1;
    }

    fn add(&mut self, text: &[u8]) {
        text.iter().for_each(|&byte| self.put(byte));
    }

    fn whole(&mut self, value: u64) {
        let mut digits = [0; 20];
        let used = digits_of(value, &mut digits);
        self.add(used);
    }

    fn exponent(&mut self, exponent: i32) {
        self.put(b'e');
        self.put(if exponent < 0 { b'-' } else { b'+' });
        self.whole(u64::from(exponent.unsigned_abs()));
    }

    fn plain(&mut self, digits: &[u8], exponent: i32) {
        let digit = |at: usize| digits.get(at).copied().unwrap_or(b'0');
        if exponent < 0 {
            self.add(b"0.");
            (0..-exponent - 1).for_each(|_| self.put(b'0'));
            self.add(digits);
            return;
        }
        let whole = exponent as usize + 1;
        (0..whole).for_each(|at| self.put(digit(at)));
        if digits.len() > whole {
            self.put(b'.');
            self.add(&digits[whole..]);
        }
    }

    fn scientific(&mut self, digits: &[u8], exponent: i32) {
        self.put(digits[0]);
        if digits.len() > 1 {
            self.put(b'.');
            self.add(&digits[1..]);
        }
        self.exponent(exponent);
    }
}

fn digits_of(mut value: u64, out: &mut [u8]) -> &[u8] {
    let mut at = out.len();
    loop {
        at -= 1;
        out[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &out[at..];
        }
    }
}

fn special(x: f64) -> Option<Text> {
    match x {
        _ if x.is_nan() => Some(Text::of(b"NaN")),
        f64::INFINITY => Some(Text::of(b"Infinity")),
        f64::NEG_INFINITY => Some(Text::of(b"-Infinity")),
        _ => None,
    }
}

fn normalized(mut x: f64) -> (f64, i32) {
    let mut exponent = 0;
    while x >= 10.0 {
        x *= 0.1;
        exponent += 1;
    }
    while x < 1.0 {
        x *= 10.0;
        exponent -= 1;
    }
    (x, exponent)
}

pub fn to_text(x: f64) -> Text {
    if let Some(text) = special(x) {
        return text;
    }
    let mut out = Text::new();
    if x < 0.0 {
        out.put(b'-');
    }
    if x == trunc(x) && x.abs() <= 9.0e18 {
        out.whole(to_long(x).unsigned_abs());
        return out;
    }
    let (leading, mut exponent) = normalized(x.abs());
    let mut scaled = floor(leading * 1e14 + 0.5);
    if scaled >= 1e15 {
        scaled *= 0.1;
        exponent += 1;
    }
    let mut digits = [b'0'; DIGITS];
    digits_of(scaled as u64, &mut digits);
    let used = digits.iter().rposition(|&digit| digit != b'0').map_or(1, |at| at + 1);
    let digits = &digits[..used];
    if (-6..21).contains(&exponent) {
        out.plain(digits, exponent);
    } else {
        out.scientific(digits, exponent);
    }
    out
}

const DIGIT_NAMES: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const MAX_DIGITS: usize = 1024;

pub fn to_radix(x: f64, radix: u8) -> Text {
    if radix == 10 || !(2..=36).contains(&radix) || !x.is_finite() {
        return to_text(x);
    }
    let mut out = Text::new();
    if x < 0.0 {
        out.put(b'-');
    }
    let whole = trunc(x.abs());
    let mut digits = [0; MAX_DIGITS];
    let mut at = digits.len();
    let mut left = whole;
    while left >= 1.0 || at == digits.len() {
        let digit = remainder(left, f64::from(radix));
        at -= 1;
        digits[at] = DIGIT_NAMES[usize::from(digit as u8)];
        left = (left - digit) / f64::from(radix);
    }
    out.add(&digits[at..]);
    let mut rest = x.abs() - whole;
    if rest > 0.0 {
        out.put(b'.');
    }
    for _ in 0..32 {
        if rest <= 0.0 {
            break;
        }
        rest *= f64::from(radix);
        let digit = (rest as u8).min(radix - 1);
        out.put(DIGIT_NAMES[usize::from(digit)]);
        rest -= f64::from(digit);
    }
    out
}

pub fn to_fixed(x: f64, places: i32) -> Text {
    if let Some(text) = special(x) {
        return text;
    }
    if x.abs() >= 1e21 {
        return to_text(x);
    }
    let places = places.clamp(0, 100) as usize;
    let scale = (0..places).fold(1.0, |scale, _| scale * 10.0);
    let scaled = floor(x.abs() * scale + 0.5);
    let mut digits = [b'0'; 128];
    let mut at = digits.len();
    let mut rest = scaled;
    while rest >= 1.0 && rest.is_finite() && at > 0 {
        let tens = floor(rest / 10.0);
        at -= 1;
        digits[at] = b'0' + to_int(rest - tens * 10.0) as u8;
        rest = tens;
    }
    let digits = &digits[at.min(digits.len() - places - 1)..];
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let mut out = Text::new();
    if x < 0.0 && scaled != 0.0 {
        out.put(b'-');
    }
    out.add(whole);
    if places > 0 {
        out.put(b'.');
        out.add(fraction);
    }
    out
}

fn rounded(x: f64, count: usize, digits: &mut [u8; 18]) -> (&[u8], i32) {
    let (leading, mut exponent) = if x == 0.0 { (0.0, 0) } else { normalized(x.abs()) };
    let scale = (1..count).fold(1.0, |scale, _| scale * 10.0);
    let mut scaled = floor(leading * scale + 0.5);
    if scaled >= 10.0 * scale {
        scaled *= 0.1;
        exponent += 1;
    }
    digits.fill(b'0');
    digits_of(to_long(scaled).unsigned_abs(), digits);
    (&digits[digits.len() - count..], exponent)
}

pub fn to_exponential(x: f64, places: i32) -> Text {
    if let Some(text) = special(x) {
        return text;
    }
    let mut out = if x < 0.0 { Text::of(b"-") } else { Text::new() };
    let mut digits = [0; 18];
    let (digits, exponent) = rounded(x, places.clamp(0, 17) as usize + 1, &mut digits);
    out.scientific(digits, exponent);
    out
}

pub fn to_precision(x: f64, count: i32) -> Text {
    if let Some(text) = special(x) {
        return text;
    }
    let mut out = if x < 0.0 { Text::of(b"-") } else { Text::new() };
    let mut digits = [0; 18];
    let count = count.clamp(1, 17);
    let (digits, exponent) = rounded(x, count as usize, &mut digits);
    if (-6..count).contains(&exponent) {
        out.plain(digits, exponent);
    } else {
        out.scientific(digits, exponent);
    }
    out
}

pub fn with_separators(x: f64) -> Text {
    let text = to_text(x);
    if !x.is_finite() {
        return text;
    }
    let sign = usize::from(text.starts_with(b"-"));
    let end = text.iter().position(|byte| b".eE".contains(byte)).unwrap_or(text.len());
    let mut out = Text::of(&text[..sign]);
    for (at, &digit) in text[sign..end].iter().enumerate() {
        if at > 0 && (end - sign - at).is_multiple_of(3) {
            out.put(b',');
        }
        out.put(digit);
    }
    out.add(&text[end..]);
    out
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

fn skip_spaces(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|&&byte| is_space(byte)).count()..]
}

fn sign(text: &[u8]) -> (bool, &[u8]) {
    match text.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, text),
    }
}

pub fn digit(byte: u8, radix: u8) -> Option<u8> {
    char::from(byte).to_digit(36).map(|digit| digit as u8).filter(|&digit| digit < radix)
}

pub fn integer(text: &[u8], radix: u8) -> (Option<i64>, &[u8]) {
    let count = text.iter().take_while(|&&byte| digit(byte, radix).is_some()).count();
    let (digits, rest) = text.split_at(count);
    let value = digits
        .iter()
        .filter_map(|&byte| digit(byte, radix))
        .fold(0_i64, |value, digit| value.wrapping_mul(i64::from(radix)).wrapping_add(i64::from(digit)));
    ((count > 0).then_some(value), rest)
}

pub fn decimal(text: &[u8]) -> (Option<f64>, &[u8]) {
    let mut value = 0.0;
    let mut rest = text;
    let mut any = false;
    while let Some((&byte @ b'0'..=b'9', after)) = rest.split_first() {
        value = value * 10.0 + f64::from(byte - b'0');
        (rest, any) = (after, true);
    }
    if let Some((b'.', after)) = rest.split_first() {
        rest = after;
        let mut place = 0.1;
        while let Some((&byte @ b'0'..=b'9', after)) = rest.split_first() {
            value += f64::from(byte - b'0') * place;
            place *= 0.1;
            (rest, any) = (after, true);
        }
    }
    (any.then_some(value), rest)
}

pub fn exponent(text: &[u8]) -> Option<(f64, &[u8])> {
    let rest = text.strip_prefix(b"e").or_else(|| text.strip_prefix(b"E"))?;
    let (negative, digits) = sign(rest);
    let (value, rest) = integer(digits, 10);
    let value = value? as i32;
    Some((pow(10.0, if negative { -f64::from(value) } else { f64::from(value) }), rest))
}

pub fn parse(text: &[u8]) -> f64 {
    let text = skip_spaces(text);
    if text.is_empty() {
        return 0.0;
    }
    let (negative, digits) = sign(text);
    let radix = match digits {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'b' | b'B', ..] => 2,
        [b'0', b'o' | b'O', ..] => 8,
        _ => 10,
    };
    let (value, rest) = if radix != 10 {
        let (value, rest) = integer(&digits[2..], radix);
        (value.map(|value| value as f64), rest)
    } else if let Some(rest) = digits.strip_prefix(b"Infinity") {
        (Some(f64::INFINITY), rest)
    } else {
        let (value, rest) = decimal(digits);
        match (value, rest) {
            (Some(value), [b'e' | b'E', ..]) => match exponent(rest) {
                Some((power, rest)) => (Some(value * power), rest),
                None => (None, rest),
            },
            _ => (value, rest),
        }
    };
    let Some(value) = value.filter(|_| skip_spaces(rest).is_empty()) else { return f64::NAN };
    if negative { -value } else { value }
}

pub fn parse_start(text: &[u8]) -> f64 {
    let (negative, digits) = sign(skip_spaces(text));
    let value = if digits.starts_with(b"Infinity") {
        f64::INFINITY
    } else {
        let (Some(value), rest) = decimal(digits) else { return f64::NAN };
        exponent(rest).map_or(value, |(power, _)| value * power)
    };
    if negative { -value } else { value }
}

pub fn parse_integer(text: &[u8], radix: i32) -> f64 {
    let (negative, mut digits) = sign(skip_spaces(text));
    let mut radix = radix;
    if matches!(radix, 0 | 16) && matches!(digits, [b'0', b'x' | b'X', ..]) {
        radix = 16;
        digits = &digits[2..];
    }
    let radix = if (2..=36).contains(&radix) { radix as u8 } else { 10 };
    let (Some(value), _) = integer(digits, radix) else { return f64::NAN };
    if negative { value.wrapping_neg() as f64 } else { value as f64 }
}

#[cfg(test)]
mod tests {
    use super::exp;

    #[test]
    fn exp_of_huge_numbers() {
        assert_eq!([710.0, 1e10, 1e300].map(exp), [f64::INFINITY; 3]);
        assert_eq!([-1e10, -1e300].map(exp), [0.0; 2]);
    }
}
