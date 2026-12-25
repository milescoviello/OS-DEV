extern crate std;

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use testkit::hex;

use super::expand::Variables;
use super::pattern::{Pattern, matches_name};
use super::{arithmetic, braces, condition, expand, format, quote, sed, split, text};

struct Known(Vec<(Vec<u8>, Vec<u8>)>);

impl Variables for Known {
    fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.0.iter().find(|(own, _)| own == name).map(|(_, value)| &value[..])
    }

    fn set(&mut self, name: &[u8], value: &[u8]) {
        match self.0.iter_mut().find(|(own, _)| own == name) {
            Some(known) => known.1 = value.to_owned(),
            None => self.0.push((name.to_owned(), value.to_owned())),
        }
    }

    fn last_status(&self) -> u32 {
        42
    }
}

fn known() -> Known {
    let known: [(&[u8], &[u8]); 10] = [
        (b"FOO", b"bar"),
        (b"E", b""),
        (b"N", b"42"),
        (b"P", b"/usr/local/bin"),
        (b"H", b"Hello World"),
        (b"F", b"archive.tar.gz"),
        (b"R", b"FOO"),
        (b"@", b"one two three"),
        (b"#", b"3"),
        (b"X", b"-7"),
    ];
    Known(known.map(|(name, value)| (name.to_owned(), value.to_owned())).to_vec())
}

fn shown(bytes: &[u8]) -> String {
    format!("x{}", bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

fn place(index: Option<usize>) -> i64 {
    index.map_or(-1, |index| index as i64)
}

fn matches(pattern: &[u8], line: &[u8]) -> String {
    let both = [false, true].map(|ignores_case| {
        let pattern = Pattern::new(pattern, ignores_case);
        let checks = [pattern.is_in(line), pattern.is_word_in(line), pattern.is_whole(line)].map(u8::from);
        let found = pattern.find(line, 0).map_or("-".into(), |(start, end)| format!("{start}-{end}"));
        format!("{}{}{} {found} ", checks[0], checks[1], checks[2])
    });
    format!("{}{}", both.concat(), u8::from(matches_name(pattern, line)))
}

fn answer(kind: &str, words: &[Vec<u8>]) -> String {
    let first = &words[0][..];
    match kind {
        "quote" => {
            const MARK_OF_THE_C: u8 = 0x80;
            let mut marked = quote::mark_quoted(first);
            for byte in marked.iter_mut().filter(|byte| quote::is_marked(**byte)) {
                *byte = quote::unmarked(&[*byte])[0] | MARK_OF_THE_C;
            }
            shown(&marked)
        }
        "split" => {
            let places = [split::find_and_or(first), split::find_here_document(first)].map(place);
            format!("{} {} {}", split::command_len(first), places[0], places[1])
        }
        "expand" => {
            let mut variables = known();
            let text = shown(&expand::expand_variables(first, &mut variables));
            variables.0.iter().fold(text, |text, (_, value)| format!("{text} {}", shown(value)))
        }
        "home" => shown(&expand::expand_home(first)),
        "braces" => shown(&braces::expand(first)),
        "value" => {
            let variables = known();
            let find = |name: &[u8]| variables.get(name).map_or(0, arithmetic::number);
            let (value, len) = arithmetic::evaluate(first, &find);
            format!("{value} {len} {}", arithmetic::number(first))
        }
        "test" => {
            let words: Vec<_> = if first.is_empty() { Vec::new() } else { first.split(|&byte| byte == 1).collect() };
            let is_file = |question: u8, path: &[u8]| !(usize::from(question) + path.len()).is_multiple_of(2);
            u8::from(condition::evaluate(&words, &is_file)).to_string()
        }
        "match" => matches(first, &words[1]),
        "sed" => {
            let replace = |every, folds| shown(&sed::substitute(&words[2], first, &words[1], every, folds));
            format!("{} {}", replace(false, false), replace(true, true))
        }
        "set" => {
            let (set, len) = text::byte_set(first, 256);
            format!("{} {len}", shown(&set))
        }
        "sort" => {
            let fields = [(1, None), (2, None), (3, Some(b','))].map(|(k, by)| shown(text::sort_field(first, k, by)));
            let is_same = u8::from(first.eq_ignore_ascii_case(&words[1]));
            format!("{} {is_same} {}", text::sort_number(first), fields.join(" "))
        }
        "format" => {
            const YEAR_10000: u64 = 253_402_300_800;
            let number: u64 = core::str::from_utf8(first).unwrap().parse().unwrap();
            let mode = format::mode(number as u32 & 0xFFFF);
            format!("{mode} {} {}", format::short_size(number), format::time(number % YEAR_10000))
        }
        _ => panic!("unknown case {kind}"),
    }
}

#[test]
fn works_like_the_c() {
    let path = std::env::var("SHELL_CASES")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/recorded/shell.txt").into());
    let cases = std::fs::read_to_string(path).unwrap();
    for case in cases.lines() {
        let (question, wanted) = case.split_once(" = ").unwrap();
        let (kind, words) = question.split_once(' ').unwrap();
        let words: Vec<_> = words.split(' ').map(|word| hex(&word[1..])).collect();
        let text: Vec<_> = words.iter().map(|word| String::from_utf8_lossy(word)).collect();
        assert_eq!(answer(kind, &words), wanted, "{kind} {text:?}");
    }
}

#[test]
fn quoted_text_comes_out_as_it_went_in() {
    let line = "echo 'Grüße; a|b' \"€ $ \\\" *\"".as_bytes();
    let marked = quote::mark_quoted(line);
    assert!(!marked.contains(&b';') && !marked.contains(&b'|') && !marked.contains(&b'*'));
    assert_eq!(quote::unmarked(&marked), "echo Grüße; a|b € $ \" *".as_bytes());
}

#[test]
fn an_escaped_dot_repeats_only_as_a_dot() {
    let found = |pattern: &[u8], line: &[u8]| Pattern::new(pattern, false).find(line, 0);
    assert_eq!(found(b"a\\.*b", b"xa...b"), Some((1, 6)));
    assert_eq!(found(b"a\\.*b", b"a12b"), None);
    assert_eq!(found(b"a.*b", b"a12b"), Some((0, 4)));
}
