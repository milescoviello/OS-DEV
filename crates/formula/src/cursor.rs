pub(crate) struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        Self { text, at: 0 }
    }

    pub fn rest(&self) -> &'a [u8] {
        &self.text[self.at..]
    }

    pub fn peek(&self) -> Option<u8> {
        self.rest().first().copied()
    }

    pub fn place(&self) -> usize {
        self.at
    }

    pub fn return_to(&mut self, place: usize) {
        self.at = place;
    }

    pub fn skip_spaces(&mut self) {
        self.at += self.rest().iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count();
    }

    pub fn is_at_end(&mut self) -> bool {
        self.skip_spaces();
        self.peek().is_none()
    }

    pub fn eat(&mut self, text: &[u8]) -> bool {
        let is_next = self.rest().starts_with(text);
        if is_next {
            self.at += text.len();
        }
        is_next
    }

    pub fn eat_either(&mut self, texts: [&[u8]; 2]) -> bool {
        texts.into_iter().any(|text| self.eat(text))
    }

    pub fn eat_after_spaces(&mut self, text: &[u8]) -> bool {
        self.skip_spaces();
        self.eat(text)
    }

    pub fn digit(&mut self, radix: u32) -> Option<u32> {
        let digit = char::from(self.peek()?).to_digit(radix)?;
        self.at += 1;
        Some(digit)
    }

    pub fn whole_number(&mut self) -> Option<i32> {
        let mut number = None;
        while let Some(digit) = self.digit(10) {
            number = Some(number.unwrap_or(0_i32).wrapping_mul(10).wrapping_add(digit.cast_signed()));
        }
        number
    }

    pub fn word(&mut self, most: usize, is_in_word: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let len = rest.iter().take(most).take_while(|&&byte| is_in_word(byte)).count();
        self.at += len;
        &rest[..len]
    }

    pub fn number(&mut self) -> Option<f64> {
        let start = self.at;
        let mut value = 0.0;
        let mut has_digits = false;
        while let Some(digit) = self.digit(10) {
            value = value * 10.0 + f64::from(digit);
            has_digits = true;
        }
        if self.eat(b".") {
            let mut place = 0.1;
            while let Some(digit) = self.digit(10) {
                value += f64::from(digit) * place;
                place *= 0.1;
                has_digits = true;
            }
        }
        if !has_digits {
            self.at = start;
            return None;
        }
        let end = self.at;
        if self.eat_either([b"e", b"E"]) {
            let is_negative = self.eat(b"-");
            if !is_negative {
                self.eat(b"+");
            }
            if let Some(exponent) = self.whole_number() {
                let exponent = f64::from(exponent);
                value *= number::pow(10.0, if is_negative { -exponent } else { exponent });
            } else {
                self.at = end;
            }
        }
        Some(value)
    }
}

pub(crate) trait Arithmetic<'a> {
    fn cursor(&mut self) -> &mut Cursor<'a>;
    fn operand(&mut self) -> f64;

    fn product(&mut self) -> f64 {
        let mut value = self.operand();
        loop {
            self.cursor().skip_spaces();
            if self.cursor().eat(b"*") {
                value *= self.operand();
            } else if self.cursor().eat(b"/") {
                value /= self.operand();
            } else if self.cursor().eat(b"%") {
                value = number::remainder(value, self.operand());
            } else {
                return value;
            }
        }
    }

    fn sum(&mut self) -> f64 {
        let mut value = self.product();
        loop {
            self.cursor().skip_spaces();
            if self.cursor().eat(b"+") {
                value += self.product();
            } else if self.cursor().eat(b"-") {
                value -= self.product();
            } else {
                return value;
            }
        }
    }
}
