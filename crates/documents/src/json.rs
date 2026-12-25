use alloc::vec::Vec;

const DEEPEST: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Indented,
    Compact,
}

pub struct Formatted {
    pub text: Vec<u8>,
    pub error_at: Option<usize>,
}

struct SyntaxError;

struct Formatter<'a> {
    text: &'a [u8],
    at: usize,
    out: Vec<u8>,
    layout: Layout,
}

pub fn format(text: &[u8], layout: Layout) -> Formatted {
    let mut formatter = Formatter { text, at: 0, out: Vec::new(), layout };
    let is_valid = formatter.value(0).is_ok();
    if is_valid {
        formatter.skip_spaces();
    }
    let is_whole = is_valid && formatter.peek().is_none();
    Formatted { error_at: (!is_whole).then_some(formatter.at), text: formatter.out }
}

impl Formatter<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn copy(&mut self) {
        self.out.extend(self.peek());
        self.at += 1;
    }

    fn copy_if(&mut self, is_wanted: impl Fn(u8) -> bool) -> Result<(), SyntaxError> {
        self.peek().filter(|&byte| is_wanted(byte)).ok_or(SyntaxError)?;
        self.copy();
        Ok(())
    }

    fn start_line(&mut self, depth: usize) {
        if self.layout == Layout::Indented {
            self.out.push(b'\n');
            self.out.extend(core::iter::repeat_n(b' ', depth * 2));
        }
    }

    fn string(&mut self) -> Result<(), SyntaxError> {
        self.copy_if(|byte| byte == b'"')?;
        loop {
            match self.peek() {
                Some(b'"') => {
                    self.copy();
                    return Ok(());
                }
                Some(b'\\') => {
                    self.copy();
                    if self.peek() == Some(b'u') {
                        self.copy();
                        for _ in 0..4 {
                            self.copy_if(|byte| byte.is_ascii_hexdigit())?;
                        }
                    } else {
                        self.copy_if(|byte| b"\"\\/bfnrt".contains(&byte))?;
                    }
                }
                _ => self.copy_if(|byte| byte >= b' ')?,
            }
        }
    }

    fn digits(&mut self) -> Result<(), SyntaxError> {
        let count = self.text[self.at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        self.at += count;
        if count == 0 { Err(SyntaxError) } else { Ok(()) }
    }

    fn skip_one_of(&mut self, bytes: &[u8]) -> bool {
        let is_next = self.peek().is_some_and(|byte| bytes.contains(&byte));
        self.at += usize::from(is_next);
        is_next
    }

    fn number(&mut self) -> Result<(), SyntaxError> {
        let start = self.at;
        self.skip_one_of(b"-");
        if !self.skip_one_of(b"0") {
            self.digits()?;
        }
        if self.skip_one_of(b".") {
            self.digits()?;
        }
        if self.skip_one_of(b"eE") {
            self.skip_one_of(b"+-");
            self.digits()?;
        }
        self.out.extend_from_slice(&self.text[start..self.at]);
        Ok(())
    }

    fn word(&mut self) -> Result<(), SyntaxError> {
        let rest = &self.text[self.at..];
        let words: [&[u8]; 3] = [b"true", b"false", b"null"];
        let word = words.into_iter().find(|word| rest.starts_with(word)).ok_or(SyntaxError)?;
        self.out.extend_from_slice(word);
        self.at += word.len();
        Ok(())
    }

    fn list(
        &mut self,
        close: u8,
        depth: usize,
        item: fn(&mut Self, usize) -> Result<(), SyntaxError>,
    ) -> Result<(), SyntaxError> {
        self.copy();
        self.skip_spaces();
        if self.peek() == Some(close) {
            self.copy();
            return Ok(());
        }
        loop {
            self.start_line(depth + 1);
            item(self, depth + 1)?;
            self.skip_spaces();
            if self.peek() == Some(close) {
                self.start_line(depth);
                self.copy();
                return Ok(());
            }
            self.copy_if(|byte| byte == b',')?;
        }
    }

    fn member(&mut self, depth: usize) -> Result<(), SyntaxError> {
        self.skip_spaces();
        self.string()?;
        self.skip_spaces();
        self.copy_if(|byte| byte == b':')?;
        if self.layout == Layout::Indented {
            self.out.push(b' ');
        }
        self.value(depth)
    }

    fn value(&mut self, depth: usize) -> Result<(), SyntaxError> {
        if depth == DEEPEST {
            return Err(SyntaxError);
        }
        self.skip_spaces();
        match self.peek() {
            Some(b'"') => self.string(),
            Some(b'{') => self.list(b'}', depth, Self::member),
            Some(b'[') => self.list(b']', depth, Self::value),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.word(),
        }
    }
}
