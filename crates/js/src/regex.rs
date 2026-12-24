mod parse;
mod program;

use alloc::vec::Vec;

use program::{Instruction, Program};

pub const MAX_GROUPS: usize = 9;
const SLOTS: usize = 2 * (MAX_GROUPS + 1);
const MAX_STEPS: u32 = 300_000;
const MAX_DEPTH: u32 = 900;

#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
}

impl Flags {
    pub fn parse(text: &[u8]) -> Self {
        let has = |flag| text.contains(&flag);
        Self { global: has(b'g'), ignore_case: has(b'i'), multiline: has(b'm'), dot_all: has(b's') }
    }
}

#[derive(Clone, Copy)]
pub struct Captures {
    slots: [Option<usize>; SLOTS],
}

impl Captures {
    pub fn group(&self, group: usize) -> Option<core::ops::Range<usize>> {
        let (start, end) = (self.slots[2 * group]?, self.slots[2 * group + 1]?);
        (start <= end).then_some(start..end)
    }

    pub fn whole(&self) -> core::ops::Range<usize> {
        self.group(0).unwrap_or(0..0)
    }

    /// An empty match has to move on by one, or the next search finds it again.
    pub fn next_start(&self) -> usize {
        let whole = self.whole();
        whole.end + usize::from(whole.is_empty())
    }
}

pub struct Regex {
    pub flags: Flags,
    pub groups: usize,
    pub names: [Option<Vec<u8>>; MAX_GROUPS + 1],
    program: Option<Program>,
}

enum Outcome {
    Match,
    Fail,
    GaveUp,
}

struct Matcher<'a> {
    program: &'a [Instruction],
    flags: Flags,
    text: &'a [u8],
    captures: Captures,
    steps: u32,
}

fn is_word(byte: Option<&u8>) -> bool {
    byte.is_some_and(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

impl Matcher<'_> {
    fn same(&self, a: u8, b: u8) -> bool {
        a == b || self.flags.ignore_case && a.eq_ignore_ascii_case(&b)
    }

    fn at_line_start(&self, at: usize) -> bool {
        at == 0 || self.flags.multiline && self.text[at - 1] == b'\n'
    }

    fn at_line_end(&self, at: usize) -> bool {
        at == self.text.len() || self.flags.multiline && self.text[at] == b'\n'
    }

    fn at_word_edge(&self, at: usize) -> bool {
        is_word(at.checked_sub(1).and_then(|before| self.text.get(before))) != is_word(self.text.get(at))
    }

    fn after_group(&self, group: usize, at: usize) -> Option<usize> {
        let Some(range) = self.captures.group(group) else { return Some(at) };
        let rest = self.text.get(at..at + range.len())?;
        let same = rest.iter().zip(&self.text[range]).all(|(&a, &b)| self.same(a, b));
        same.then_some(at + rest.len())
    }

    fn run(&mut self, mut next: usize, mut at: usize, depth: u32) -> Outcome {
        let Some(steps) = self.steps.checked_sub(1).filter(|_| depth <= MAX_DEPTH) else { return Outcome::GaveUp };
        self.steps = steps;
        let program = self.program;
        loop {
            let byte = self.text.get(at).copied();
            let advance = match &program[next] {
                Instruction::Byte(wanted) => byte.filter(|&byte| self.same(byte, *wanted)).map(|_| at + 1),
                Instruction::Any => byte.filter(|&byte| self.flags.dot_all || byte != b'\n').map(|_| at + 1),
                Instruction::Class { set, negated } => {
                    let has = |byte: u8| {
                        set.has(byte) || self.flags.ignore_case && set.has(swap_case(byte))
                    };
                    byte.filter(|&byte| has(byte) != *negated).map(|_| at + 1)
                }
                Instruction::LineStart => self.at_line_start(at).then_some(at),
                Instruction::LineEnd => self.at_line_end(at).then_some(at),
                Instruction::WordEdge { inside } => (self.at_word_edge(at) != *inside).then_some(at),
                Instruction::Repeated(group) => self.after_group(*group, at),
                Instruction::Look { negated, behind, end } => {
                    let found = match at.checked_sub(*behind) {
                        Some(start) => match self.run(next + 1, start, depth + 1) {
                            Outcome::Match => true,
                            Outcome::Fail => false,
                            Outcome::GaveUp => return Outcome::GaveUp,
                        },
                        None => false,
                    };
                    if found == *negated {
                        return Outcome::Fail;
                    }
                    next = *end;
                    continue;
                }
                Instruction::Jump(to) => {
                    next = *to;
                    continue;
                }
                Instruction::Split { first, second } => match self.run(*first, at, depth + 1) {
                    Outcome::Fail => {
                        next = *second;
                        continue;
                    }
                    outcome => return outcome,
                },
                Instruction::Save(slot) => {
                    let old = self.captures.slots[*slot].replace(at);
                    let outcome = self.run(next + 1, at, depth + 1);
                    if matches!(outcome, Outcome::Fail) {
                        self.captures.slots[*slot] = old;
                    }
                    return outcome;
                }
                Instruction::LookEnd | Instruction::Match => return Outcome::Match,
            };
            let Some(after) = advance else { return Outcome::Fail };
            at = after;
            next += 1;
        }
    }
}

fn swap_case(byte: u8) -> u8 {
    if byte.is_ascii_alphabetic() { byte ^ 0x20 } else { byte }
}

impl Regex {
    pub fn new(source: &[u8], flags: Flags) -> Self {
        let mut names = [const { None }; MAX_GROUPS + 1];
        let Some(pattern) = parse::parse(source) else { return Self { flags, groups: 0, names, program: None } };
        names.clone_from_slice(&pattern.names);
        Self { flags, groups: pattern.groups, names, program: Program::new(&pattern) }
    }

    pub fn is_valid(&self) -> bool {
        self.program.is_some()
    }

    pub fn has_names(&self) -> bool {
        self.names.iter().any(Option::is_some)
    }

    pub fn search(&self, text: &[u8], start: usize) -> Option<Captures> {
        let program = self.program.as_deref()?;
        (start..=text.len()).find_map(|start| {
            let captures = Captures { slots: [None; SLOTS] };
            let mut matcher = Matcher { program, flags: self.flags, text, captures, steps: MAX_STEPS };
            matches!(matcher.run(0, start, 0), Outcome::Match).then_some(matcher.captures)
        })
    }
}
