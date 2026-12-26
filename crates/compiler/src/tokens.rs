use alloc::vec::Vec;

use crate::Operator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyword {
    Char,
    Else,
    Enum,
    If,
    Int,
    Return,
    Sizeof,
    While,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    End,
    Number(i64),
    Text(usize),
    Name(&'a [u8]),
    Keyword(Keyword),
    Operator(Operator),
    Mark(u8),
}

pub struct Tokens<'a> {
    rest: &'a [u8],
    pub line: usize,
    pub data: Vec<u8>,
}

fn keyword(name: &[u8]) -> Option<Keyword> {
    Some(match name {
        b"char" | b"void" => Keyword::Char,
        b"else" => Keyword::Else,
        b"enum" => Keyword::Enum,
        b"if" => Keyword::If,
        b"int" => Keyword::Int,
        b"return" => Keyword::Return,
        b"sizeof" => Keyword::Sizeof,
        b"while" => Keyword::While,
        _ => return None,
    })
}

fn is_in_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl<'a> Tokens<'a> {
    pub fn new(source: &'a [u8], data: Vec<u8>) -> Self {
        Self { rest: source, line: 1, data }
    }

    fn take_while(&mut self, is_part: impl Fn(u8) -> bool) -> &'a [u8] {
        let len = self.rest.iter().position(|&byte| !is_part(byte)).unwrap_or(self.rest.len());
        self.rest.split_off(..len).unwrap_or_default()
    }

    fn follows(&mut self, byte: u8) -> bool {
        let follows = self.rest.first() == Some(&byte);
        if follows {
            self.rest = &self.rest[1..];
        }
        follows
    }

    pub fn next(&mut self) -> Token<'a> {
        loop {
            let start = self.rest;
            let Some(&first) = self.rest.split_off_first().filter(|&&byte| byte != 0) else { return Token::End };
            match first {
                b'\n' => self.line += 1,
                b'#' => _ = self.take_while(|byte| byte != b'\n'),
                b'/' if self.follows(b'/') => _ = self.take_while(|byte| byte != b'\n'),
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    let name = &start[..1 + self.take_while(is_in_name).len()];
                    return keyword(name).map_or(Token::Name(name), Token::Keyword);
                }
                b'0'..=b'9' => return Token::Number(self.number(first)),
                b'\'' | b'"' => return self.quoted(first),
                _ => {
                    if let Some(token) = self.sign(first) {
                        return token;
                    }
                }
            }
        }
    }

    fn number(&mut self, first: u8) -> i64 {
        let (radix, start, digits) = if first != b'0' {
            (10, i64::from(first - b'0'), self.take_while(|byte| byte.is_ascii_digit()))
        } else if self.follows(b'x') || self.follows(b'X') {
            (16, 0, self.take_while(|byte| byte.is_ascii_hexdigit()))
        } else {
            (8, 0, self.take_while(|byte| matches!(byte, b'0'..=b'7')))
        };
        let digits = digits.iter().filter_map(|&digit| char::from(digit).to_digit(16));
        digits.fold(start, |number: i64, digit| number.wrapping_mul(radix).wrapping_add(digit.into()))
    }

    fn quoted(&mut self, quote: u8) -> Token<'a> {
        let (start, mut last) = (self.data.len(), 0);
        while let Some(&byte) = self.rest.split_off_first().filter(|&&byte| byte != quote) {
            last = match byte {
                b'\\' => match self.rest.split_off_first() {
                    Some(b'n') => b'\n',
                    Some(&other) => other,
                    None => break,
                },
                byte => byte,
            };
            self.line += usize::from(byte == b'\n');
            if quote == b'"' {
                self.data.push(last);
            }
        }
        if quote == b'"' { Token::Text(start) } else { Token::Number(last.cast_signed().into()) }
    }

    fn either(&mut self, second: u8, long: Operator, short: Operator) -> Operator {
        if self.follows(second) { long } else { short }
    }

    fn sign(&mut self, first: u8) -> Option<Token<'a>> {
        Some(Token::Operator(match first {
            b'=' => self.either(b'=', Operator::Equal, Operator::Assign),
            b'+' => self.either(b'+', Operator::Increment, Operator::Add),
            b'-' => self.either(b'-', Operator::Decrement, Operator::Subtract),
            b'<' if self.follows(b'<') => Operator::ShiftLeft,
            b'<' => self.either(b'=', Operator::AtMost, Operator::Less),
            b'>' if self.follows(b'>') => Operator::ShiftRight,
            b'>' => self.either(b'=', Operator::AtLeast, Operator::Greater),
            b'|' => self.either(b'|', Operator::OrElse, Operator::Or),
            b'&' => self.either(b'&', Operator::AndThen, Operator::And),
            b'!' if self.follows(b'=') => Operator::NotEqual,
            b'^' => Operator::Xor,
            b'%' => Operator::Remainder,
            b'*' => Operator::Multiply,
            b'/' => Operator::Divide,
            b'[' => Operator::Index,
            b'?' => Operator::Condition,
            b'!' | b'~' | b';' | b'{' | b'}' | b'(' | b')' | b']' | b',' | b':' => return Some(Token::Mark(first)),
            _ => return None,
        }))
    }
}
