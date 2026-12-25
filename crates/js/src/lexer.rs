use alloc::vec::Vec;

use crate::Stop;
use crate::heap::{Heap, Str};
use crate::number::{decimal, digit, integer};

const KEYWORDS: [&[u8]; 33] = [
    b"var",
    b"let",
    b"const",
    b"function",
    b"return",
    b"if",
    b"else",
    b"while",
    b"for",
    b"true",
    b"false",
    b"null",
    b"undefined",
    b"break",
    b"continue",
    b"typeof",
    b"switch",
    b"case",
    b"default",
    b"do",
    b"try",
    b"catch",
    b"finally",
    b"throw",
    b"this",
    b"new",
    b"class",
    b"extends",
    b"super",
    b"delete",
    b"in",
    b"instanceof",
    b"void",
];
const SYMBOLS: [&[u8]; 33] = [
    b"===", b"!==", b"<<=", b">>>=", b">>=", b"...", b"**=", b"**", b"==", b"!=", b"<=", b">=", b"||=", b"&&=", b"??=",
    b"&&", b"||", b"??", b"?.", b"++", b"--", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"|=", b"^=", b"<<", b">>>",
    b">>", b"=>",
];
const BEFORE_DIVISION: [&[u8]; 10] =
    [b")", b"]", b"++", b"--", b"this", b"true", b"false", b"null", b"undefined", b"super"];
const MAX_EXPONENT: i64 = 308;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    End,
    Number,
    String,
    Word,
    Symbol,
    Keyword,
    Template,
    Regex,
}

#[derive(Clone, Copy)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a [u8],
    pub number: f64,
    pub string: Str,
    pub flags: &'a [u8],
}

impl<'a> Token<'a> {
    fn new(kind: Kind, text: &'a [u8]) -> Self {
        Self { kind, text, number: 0.0, string: Str::EMPTY, flags: &[] }
    }

    pub fn is_symbol(&self, text: &[u8]) -> bool {
        self.kind == Kind::Symbol && self.text == text
    }

    pub fn is_keyword(&self, text: &[u8]) -> bool {
        self.kind == Kind::Keyword && self.text == text
    }

    pub fn is_word(&self, text: &[u8]) -> bool {
        self.kind == Kind::Word && self.text == text
    }
}

#[derive(Clone, Copy)]
pub struct Lexer<'a> {
    source: &'a [u8],
    at: usize,
    last: Token<'a>,
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$')
}

fn is_word(byte: u8) -> bool {
    is_word_start(byte) || byte.is_ascii_digit()
}

fn after_string(text: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while at < text.len() && text[at] != text[start] {
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(text.len())
}

fn end_of_template(text: &[u8], mut at: usize) -> usize {
    while at < text.len() && text[at] != b'`' {
        if text[at] == b'\\' {
            at += 2;
        } else if text[at..].starts_with(b"${") {
            at = end_of_hole(text, at + 2) + 1;
        } else {
            at += 1;
        }
    }
    at.min(text.len())
}

pub fn end_of_hole(text: &[u8], mut at: usize) -> usize {
    let mut depth = 1;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 1,
            b'\'' | b'"' => {
                at = after_string(text, at);
                continue;
            }
            b'`' => at = end_of_template(text, at + 1),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        at += 1;
    }
    at.min(text.len())
}

/// Characters are bytes, so only the low half of a `\u` escape is kept.
pub fn unicode_escape(text: &[u8]) -> Option<u8> {
    let digits: &[u8; 4] = text.first_chunk()?;
    digits.iter().try_fold(0_u8, |value, &byte| Some(value << 4 | digit(byte, 16)?))
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a [u8]) -> Self {
        Self { source, at: 0, last: Token::new(Kind::End, &[]) }
    }

    fn rest(&self) -> &'a [u8] {
        &self.source[self.at..]
    }

    fn take_while(&mut self, wanted: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let taken = &rest[..rest.iter().take_while(|&&byte| wanted(byte)).count()];
        self.at += taken.len();
        taken
    }

    fn skip_blanks(&mut self) {
        loop {
            self.take_while(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'));
            let rest = self.rest();
            if rest.starts_with(b"//") {
                self.take_while(|byte| byte != b'\n');
            } else if let Some(comment) = rest.strip_prefix(b"/*") {
                let end = comment.windows(2).position(|pair| pair == b"*/");
                self.at += end.map_or(rest.len(), |end| end + 4);
            } else {
                return;
            }
        }
    }

    pub fn next(&mut self, heap: &mut Heap) -> Result<Token<'a>, Stop> {
        self.skip_blanks();
        let start = self.at;
        let token = match *self.rest() {
            [] => Token::new(Kind::End, &[]),
            [b'0'..=b'9', ..] => {
                let number = self.number();
                Token { number, ..Token::new(Kind::Number, &self.source[start..self.at]) }
            }
            [quote @ (b'"' | b'\''), ..] => {
                let string = self.string(quote, heap)?;
                Token { string, ..Token::new(Kind::String, &self.source[start..self.at]) }
            }
            [b'`', ..] => {
                let end = end_of_template(self.source, start + 1);
                self.at = (end + 1).min(self.source.len());
                Token::new(Kind::Template, &self.source[start + 1..end])
            }
            [first, ref rest @ ..]
                if is_word_start(first) || first == b'#' && rest.first().is_some_and(|&byte| is_word_start(byte)) =>
            {
                self.at += 1;
                self.take_while(is_word);
                let text = &self.source[start..self.at];
                Token::new(if KEYWORDS.contains(&text) { Kind::Keyword } else { Kind::Word }, text)
            }
            [b'/', ..] if !self.may_divide() => self.regex(),
            _ => self.symbol(),
        };
        self.last = token;
        Ok(token)
    }

    fn may_divide(&self) -> bool {
        match self.last.kind {
            Kind::Number | Kind::String | Kind::Template | Kind::Word | Kind::Regex => true,
            Kind::Symbol | Kind::Keyword => BEFORE_DIVISION.contains(&self.last.text),
            Kind::End => false,
        }
    }

    fn symbol(&mut self) -> Token<'a> {
        let rest = self.rest();
        let len = SYMBOLS.iter().find(|symbol| rest.starts_with(symbol)).map_or(1, |symbol| symbol.len());
        self.at += len;
        Token::new(Kind::Symbol, &rest[..len])
    }

    fn regex(&mut self) -> Token<'a> {
        let start = self.at + 1;
        let (mut at, mut in_class) = (start, false);
        while let Some(&byte) = self.source.get(at) {
            match byte {
                b'\\' => at += 1,
                b'\n' => break,
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                _ => {}
            }
            at += 1;
        }
        let end = at.min(self.source.len());
        self.at = end + usize::from(self.source.get(end) == Some(&b'/'));
        let flags = self.take_while(is_word);
        Token { flags, ..Token::new(Kind::Regex, &self.source[start..end]) }
    }

    fn number(&mut self) -> f64 {
        let digits = |text: &[u8], radix: u8| -> usize {
            text.iter().take_while(|&&byte| byte == b'_' || digit(byte, radix).is_some()).count()
        };
        let radix = match self.rest() {
            [b'0', b'x' | b'X', ..] => 16,
            [b'0', b'b' | b'B', ..] => 2,
            [b'0', b'o' | b'O', ..] => 8,
            _ => 10,
        };
        if radix != 10 {
            self.at += 2;
            let text = self.rest();
            let text = &text[..digits(text, radix)];
            self.at += text.len();
            let value = text.split(|&byte| byte == b'_').flatten().fold(0_i64, |value, &byte| {
                value.wrapping_mul(i64::from(radix)).wrapping_add(i64::from(digit(byte, radix).unwrap_or(0)))
            });
            return value as f64;
        }
        let start = self.at;
        self.at += digits(self.rest(), 10);
        if self.rest().starts_with(b".") {
            self.at += 1;
            self.at += digits(self.rest(), 10);
        }
        let value = without_separators(&self.source[start..self.at]);
        let Some(exponent) = self.rest().strip_prefix(b"e").or_else(|| self.rest().strip_prefix(b"E")) else {
            return value;
        };
        let sign = usize::from(matches!(exponent.first(), Some(b'+' | b'-')));
        let (Some(power), rest) = integer(&exponent[sign..], 10) else { return value };
        self.at = self.source.len() - rest.len();
        let scale = (0..power.clamp(0, MAX_EXPONENT)).fold(1.0, |scale, _| scale * 10.0);
        if exponent[0] == b'-' { value / scale } else { value * scale }
    }

    fn string(&mut self, quote: u8, heap: &mut Heap) -> Result<Str, Stop> {
        let mut bytes = Vec::new();
        self.at += 1;
        while let Some(&byte) = self.source.get(self.at) {
            self.at += 1;
            if byte == quote {
                break;
            }
            let escaped = self.source.get(self.at).copied().filter(|_| byte == b'\\');
            let byte = match escaped {
                None => byte,
                Some(b'u') => {
                    self.at += 1;
                    let byte = unicode_escape(self.rest());
                    self.at += self.rest().iter().take(4).take_while(|byte| byte.is_ascii_hexdigit()).count();
                    byte.unwrap_or(b'u')
                }
                Some(escape) => {
                    self.at += 1;
                    unescape(escape)
                }
            };
            bytes.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
            bytes.push(byte);
        }
        heap.string(&bytes)
    }
}

pub fn unescape(byte: u8) -> u8 {
    match byte {
        b'n' => b'\n',
        b't' => b'\t',
        b'r' => b'\r',
        b'0' => 0,
        _ => byte,
    }
}

fn without_separators(text: &[u8]) -> f64 {
    if !text.contains(&b'_') {
        return decimal(text).0.unwrap_or(0.0);
    }
    let digits: Vec<u8> = text.iter().copied().filter(|&byte| byte != b'_').collect();
    decimal(&digits).0.unwrap_or(0.0)
}
