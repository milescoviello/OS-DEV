use super::{at, from, name_len};

pub type Lookup<'a> = dyn Fn(&[u8]) -> i64 + 'a;

struct Parser<'a> {
    text: &'a [u8],
    index: usize,
    find: &'a Lookup<'a>,
}

fn digits(text: &[u8]) -> (i64, usize) {
    if matches!(text, [b'0', b'x' | b'X', ..]) {
        let hex = text[2..].iter().map_while(|&byte| char::from(byte).to_digit(16));
        let (value, len) =
            hex.fold((0_u64, 2), |(value, len), digit| (value.wrapping_mul(16).wrapping_add(digit.into()), len + 1));
        return (value.cast_signed(), len);
    }
    let decimal = text.iter().take_while(|byte| byte.is_ascii_digit());
    let (value, len) = decimal
        .fold((0_i64, 0), |(value, len), byte| (value.wrapping_mul(10).wrapping_add((byte - b'0').into()), len + 1));
    (value, len)
}

pub fn number(text: &[u8]) -> i64 {
    let text = text.trim_prefix_spaces();
    match text.strip_prefix(b"-") {
        Some(text) => digits(text).0.wrapping_neg(),
        None => digits(text).0,
    }
}

trait TrimSpaces {
    fn trim_prefix_spaces(&self) -> &[u8];
}

impl TrimSpaces for [u8] {
    fn trim_prefix_spaces(&self) -> &[u8] {
        &self[self.iter().take_while(|&&byte| byte == b' ').count()..]
    }
}

pub fn evaluate(text: &[u8], find: &Lookup) -> (i64, usize) {
    let mut parser = Parser { text, index: 0, find };
    (parser.choice(), parser.index)
}

impl Parser<'_> {
    fn peek(&mut self) -> [u8; 2] {
        while matches!(at(self.text, self.index), b' ' | b'\t') {
            self.index += 1;
        }
        [at(self.text, self.index), at(self.text, self.index + 1)]
    }

    fn take(&mut self, byte: u8) {
        if self.peek()[0] == byte {
            self.index += 1;
        }
    }

    fn variable(&mut self) -> i64 {
        let rest = from(self.text, self.index);
        let len = name_len(rest);
        self.index += len;
        if len == 0 { 0 } else { (self.find)(&rest[..len]) }
    }

    fn factor(&mut self) -> i64 {
        let [first, second] = self.peek();
        let is_operator = matches!(first, b'-' | b'+' | b'~' | b'(' | b'$') || first == b'!' && second != b'=';
        self.index += usize::from(is_operator);
        match first {
            b'-' => self.factor().wrapping_neg(),
            b'+' => self.factor(),
            b'~' => !self.factor(),
            b'!' if is_operator => (self.factor() == 0).into(),
            b'(' => {
                let value = self.choice();
                self.take(b')');
                value
            }
            b'0'..=b'9' => {
                let (value, len) = digits(&self.text[self.index..]);
                self.index += len;
                value
            }
            _ => self.variable(),
        }
    }

    fn power(&mut self) -> i64 {
        const BITS: i64 = 64;
        let base = self.factor();
        if self.peek() != *b"**" {
            return base;
        }
        self.index += 2;
        let exponent = self.power();
        if exponent < 0 { 0 } else { (0..exponent.min(BITS)).fold(1, |power: i64, _| power.wrapping_mul(base)) }
    }

    fn product(&mut self) -> i64 {
        let mut value = self.power();
        loop {
            let operator = self.peek();
            if operator == *b"**" || !matches!(operator[0], b'*' | b'/' | b'%') {
                return value;
            }
            self.index += 1;
            let other = self.power();
            value = match operator[0] {
                b'*' => value.wrapping_mul(other),
                _ if other == 0 => 0,
                b'/' => value.wrapping_div(other),
                _ => value.wrapping_rem(other),
            };
        }
    }

    fn sum(&mut self) -> i64 {
        let mut value = self.product();
        loop {
            let operator = self.peek()[0];
            if operator != b'+' && operator != b'-' {
                return value;
            }
            self.index += 1;
            let other = self.product();
            value = if operator == b'+' { value.wrapping_add(other) } else { value.wrapping_sub(other) };
        }
    }

    fn shift(&mut self) -> i64 {
        let mut value = self.sum();
        loop {
            let operator = self.peek();
            if operator != *b"<<" && operator != *b">>" {
                return value;
            }
            self.index += 2;
            let bits = u32::try_from(self.sum()).unwrap_or(u32::MAX);
            value = if operator == *b"<<" { value.checked_shl(bits) } else { value.checked_shr(bits) }.unwrap_or(0);
        }
    }

    fn comparison(&mut self) -> i64 {
        let mut value = self.shift();
        loop {
            let compare: fn(&i64, &i64) -> bool = match self.peek() {
                [b'<', b'='] => i64::le,
                [b'>', b'='] => i64::ge,
                [b'<', other] if other != b'<' => i64::lt,
                [b'>', other] if other != b'>' => i64::gt,
                _ => return value,
            };
            self.index += if self.peek()[1] == b'=' { 2 } else { 1 };
            value = compare(&value, &self.shift()).into();
        }
    }

    fn equality(&mut self) -> i64 {
        let mut value = self.comparison();
        loop {
            let is_equal = match &self.peek() {
                b"==" => true,
                b"!=" => false,
                _ => return value,
            };
            self.index += 2;
            value = ((value == self.comparison()) == is_equal).into();
        }
    }

    fn bits(&mut self, operator: u8) -> i64 {
        let next = |parser: &mut Self| match operator {
            b'&' => parser.equality(),
            b'^' => parser.bits(b'&'),
            _ => parser.bits(b'^'),
        };
        let mut value = next(self);
        loop {
            let [first, second] = self.peek();
            if first != operator || operator != b'^' && second == operator {
                return value;
            }
            self.index += 1;
            let other = next(self);
            value = match operator {
                b'&' => value & other,
                b'^' => value ^ other,
                _ => value | other,
            };
        }
    }

    fn both(&mut self) -> i64 {
        let mut value = self.bits(b'|');
        while self.peek() == *b"&&" {
            self.index += 2;
            let other = self.bits(b'|');
            value = (value != 0 && other != 0).into();
        }
        value
    }

    fn either(&mut self) -> i64 {
        let mut value = self.both();
        while self.peek() == *b"||" {
            self.index += 2;
            let other = self.both();
            value = (value != 0 || other != 0).into();
        }
        value
    }

    fn choice(&mut self) -> i64 {
        let condition = self.either();
        if self.peek()[0] != b'?' {
            return condition;
        }
        self.index += 1;
        let first = self.choice();
        self.take(b':');
        let second = self.choice();
        if condition != 0 { first } else { second }
    }
}
