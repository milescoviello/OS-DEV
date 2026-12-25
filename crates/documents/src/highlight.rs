use alloc::vec::Vec;
use core::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    C,
    Script,
    Shell,
    Style,
    Markup,
    Markdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Plain,
    Comment,
    Text,
    Keyword,
    Number,
    Directive,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Plain,
    LineComment,
    BlockComment,
    MarkupComment,
    Text(u8),
    Tag,
    TagText(u8),
}

const C_WORDS: &str = "auto break case char const continue default do double else enum extern float for goto if inline \
    int long register return short signed sizeof static struct switch typedef union unsigned void volatile while";
const SCRIPT_WORDS: &str = "async await break case catch class const continue debugger default delete do else export \
    extends false finally for function if import in instanceof let new null of return static super switch this throw \
    true try typeof undefined var void while yield";
const SHELL_WORDS: &str =
    "if then else elif fi for while until do done case esac in function return break continue local select time";

fn starts_word(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_in_word(byte: u8) -> bool {
    starts_word(byte) || byte.is_ascii_digit()
}

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn count(text: &[u8], is_wanted: impl Fn(u8) -> bool) -> usize {
    text.iter().take_while(|&&byte| is_wanted(byte)).count()
}

impl Language {
    pub fn of_file(name: &[u8]) -> Option<Self> {
        let dot = name.iter().rposition(|&byte| byte == b'.')?;
        Some(match &*name[dot + 1..].to_ascii_lowercase() {
            b"c" | b"h" => Self::C,
            b"js" | b"json" => Self::Script,
            b"sh" => Self::Shell,
            b"htm" | b"html" | b"svg" | b"xml" => Self::Markup,
            b"css" => Self::Style,
            b"md" | b"markdown" => Self::Markdown,
            _ => return None,
        })
    }

    fn is_keyword(self, word: &[u8]) -> bool {
        let words = match self {
            Self::C => C_WORDS,
            Self::Script => SCRIPT_WORDS,
            Self::Shell => SHELL_WORDS,
            _ => return false,
        };
        words.split_ascii_whitespace().any(|keyword| keyword.as_bytes() == word)
    }

    fn code(self, rest: &[u8], before: &[u8]) -> (usize, Part, State) {
        let has_comments = matches!(self, Self::C | Self::Script);
        let is_first = before.iter().rfind(|&&byte| !is_blank(byte)).is_none_or(|&byte| byte == b'\n');
        let line = count(rest, |byte| byte != b'\n');
        match rest {
            [b'/', b'/', ..] if has_comments => (2, Part::Comment, State::LineComment),
            [b'/', b'*', ..] if has_comments || self == Self::Style => (2, Part::Comment, State::BlockComment),
            [b'#', rest @ ..] if self == Self::Style => (1 + count(rest, is_in_word), Part::Number, State::Plain),
            [b'#', ..] if self == Self::Shell && before.last().is_none_or(|&byte| is_blank(byte) || byte == b'\n') => {
                (1, Part::Comment, State::LineComment)
            }
            [b'#', ..] if self == Self::C && is_first => (line, Part::Directive, State::Plain),
            [quote @ (b'"' | b'\''), ..] => (1, Part::Text, State::Text(*quote)),
            [b'`', ..] if has_comments => (1, Part::Text, State::Text(b'`')),
            [b'0'..=b'9', ..] if !before.last().is_some_and(|&byte| is_in_word(byte)) => {
                (count(rest, |byte| is_in_word(byte) || byte == b'.'), Part::Number, State::Plain)
            }
            [first, ..] if starts_word(*first) => {
                let len = count(rest, is_in_word);
                let part = if self.is_keyword(&rest[..len]) { Part::Keyword } else { Part::Plain };
                (len, part, State::Plain)
            }
            _ => (1, Part::Plain, State::Plain),
        }
    }
}

fn markdown(rest: &[u8], before: &[u8]) -> (usize, Part) {
    let is_first = before.iter().rfind(|&&byte| !is_blank(byte)).is_none_or(|&byte| byte == b'\n');
    let line = count(rest, |byte| byte != b'\n');
    let digits = count(rest, |byte| byte.is_ascii_digit());
    match rest {
        [b'#', ..] if is_first => (line, Part::Keyword),
        [b'>', ..] if is_first => (line, Part::Comment),
        [b'-' | b'*' | b'+', b' ' | b'\t', ..] if is_first => (1, Part::Keyword),
        [b'0'..=b'9', ..] if is_first && matches!(rest[digits..], [b'.', b' ' | b'\t', ..]) => {
            (digits + 1, Part::Keyword)
        }
        [b'`', rest @ ..] => {
            let len = count(rest, |byte| byte != b'`' && byte != b'\n');
            (1 + len + usize::from(rest.get(len) == Some(&b'`')), Part::Text)
        }
        [mark @ (b'*' | b'_'), rest @ ..] => {
            let is_mark = |at: usize| usize::from(rest.get(at) == Some(mark));
            let start = is_mark(0);
            let end = start + count(&rest[start..], |byte| byte != *mark && byte != b'\n');
            let closing = is_mark(end) * (1 + is_mark(end + 1));
            (1 + end + closing, Part::Number)
        }
        _ => (1, Part::Plain),
    }
}

pub struct Highlighter {
    language: Language,
    state: State,
}

impl Highlighter {
    pub fn new(language: Language) -> Self {
        Self { language, state: State::Plain }
    }

    fn next(&self, rest: &[u8], before: &[u8]) -> (usize, Part, State) {
        let first = rest[0];
        match self.state {
            State::LineComment => (1, Part::Comment, if first == b'\n' { State::Plain } else { self.state }),
            State::BlockComment if rest.starts_with(b"*/") => (2, Part::Comment, State::Plain),
            State::MarkupComment if rest.starts_with(b"-->") => (3, Part::Comment, State::Plain),
            State::BlockComment | State::MarkupComment => (1, Part::Comment, self.state),
            State::Text(_) if first == b'\\' && rest.len() > 1 => (2, Part::Text, self.state),
            State::Text(quote) if first == quote || first == b'\n' && quote != b'`' => (1, Part::Text, State::Plain),
            State::TagText(quote) if first == quote => (1, Part::Text, State::Tag),
            State::Text(_) | State::TagText(_) => (1, Part::Text, self.state),
            State::Tag if first == b'"' || first == b'\'' => (1, Part::Text, State::TagText(first)),
            State::Tag => (1, Part::Keyword, if first == b'>' { State::Plain } else { State::Tag }),
            State::Plain => match self.language {
                Language::Markup if rest.starts_with(b"<!--") => (1, Part::Comment, State::MarkupComment),
                Language::Markup if first == b'<' => (1, Part::Keyword, State::Tag),
                Language::Markup => (1, Part::Plain, State::Plain),
                Language::Markdown => {
                    let (len, part) = markdown(rest, before);
                    (len, part, State::Plain)
                }
                language => language.code(rest, before),
            },
        }
    }

    pub fn parts(&mut self, text: &[u8], range: Range<usize>) -> Vec<Part> {
        let mut parts = Vec::with_capacity(range.len());
        let text = &text[..range.end];
        while range.start + parts.len() < range.end {
            let (before, rest) = text.split_at(range.start + parts.len());
            let (len, part, state) = self.next(rest, before);
            parts.extend(core::iter::repeat_n(part, len));
            self.state = state;
        }
        parts
    }
}
