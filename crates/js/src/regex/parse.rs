use alloc::vec::Vec;

use super::MAX_GROUPS;

const MAX_REPEAT: u32 = 1000;
const MAX_DEPTH: usize = 400;

#[derive(Clone, Copy, Default)]
pub struct Set([u32; 8]);

impl Set {
    pub fn has(&self, byte: u8) -> bool {
        self.0[usize::from(byte >> 5)] >> (byte & 31) & 1 != 0
    }

    fn add(&mut self, bytes: impl IntoIterator<Item = u8>) {
        for byte in bytes {
            self.0[usize::from(byte >> 5)] |= 1 << (byte & 31);
        }
    }

    fn add_set(&mut self, other: Self, negated: bool) {
        for (part, other) in self.0.iter_mut().zip(other.0) {
            *part |= if negated { !other } else { other };
        }
    }

    fn named(name: u8) -> Self {
        let mut set = Self::default();
        match name.to_ascii_lowercase() {
            b'd' => set.add(b'0'..=b'9'),
            b'w' => {
                set.add(b'0'..=b'9');
                set.add(b'a'..=b'z');
                set.add(b'A'..=b'Z');
                set.add(*b"_");
            }
            _ => set.add(*b" \t\n\r\x0C\x0B"),
        }
        set
    }
}

#[derive(Clone, Copy)]
pub enum Repeat {
    Any,
    Some,
    Optional,
}

#[derive(Clone)]
pub enum Node {
    Byte(u8),
    Any,
    Class { set: Set, negated: bool },
    LineStart,
    LineEnd,
    WordEdge { inside: bool },
    Repeated(usize),
    Look { body: usize, negated: bool, behind: usize },
    Sequence(Vec<usize>),
    Either(usize, usize),
    Repeat { body: usize, kind: Repeat, lazy: bool },
    Group { body: usize, slot: Option<usize> },
}

pub struct Pattern {
    pub nodes: Vec<Node>,
    pub root: usize,
    pub groups: usize,
    pub names: [Option<Vec<u8>>; MAX_GROUPS + 1],
}

struct Parser<'a> {
    rest: &'a [u8],
    nodes: Vec<Node>,
    groups: usize,
    names: [Option<Vec<u8>>; MAX_GROUPS + 1],
    depth: usize,
}

pub fn parse(source: &[u8]) -> Option<Pattern> {
    let names = [const { None }; MAX_GROUPS + 1];
    let mut parser = Parser { rest: source, nodes: Vec::new(), groups: 0, names, depth: 0 };
    let root = parser.either()?;
    parser.rest.is_empty().then_some(())?;
    Some(Pattern { nodes: parser.nodes, root, groups: parser.groups, names: parser.names })
}

impl<'a> Parser<'a> {
    fn add(&mut self, node: Node) -> Option<usize> {
        self.nodes.try_reserve(1).ok()?;
        self.nodes.push(node);
        Some(self.nodes.len() - 1)
    }

    fn take(&mut self, text: &[u8]) -> bool {
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn next(&mut self) -> Option<u8> {
        self.rest.split_off_first().copied()
    }

    fn either(&mut self) -> Option<usize> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut node = self.sequence()?;
        while self.take(b"|") {
            let other = self.sequence()?;
            node = self.add(Node::Either(node, other))?;
        }
        self.depth -= 1;
        Some(node)
    }

    fn sequence(&mut self) -> Option<usize> {
        let mut parts = Vec::new();
        while !matches!(self.rest.first(), None | Some(b'|' | b')')) {
            parts.push(self.repeated()?);
        }
        self.add(Node::Sequence(parts))
    }

    fn repeated(&mut self) -> Option<usize> {
        let mut body = self.atom()?;
        loop {
            let kind = match self.rest.first() {
                Some(b'*') => Repeat::Any,
                Some(b'+') => Repeat::Some,
                Some(b'?') => Repeat::Optional,
                Some(b'{') => {
                    let Some((least, most)) = self.counts() else { return Some(body) };
                    body = self.expand(body, least, most)?;
                    continue;
                }
                _ => return Some(body),
            };
            self.rest = &self.rest[1..];
            let lazy = self.take(b"?");
            body = self.add(Node::Repeat { body, kind, lazy })?;
        }
    }

    fn count(rest: &mut &[u8]) -> Option<u32> {
        let digits = rest.split_off(..rest.iter().take_while(|byte| byte.is_ascii_digit()).count())?;
        let value = digits.iter().fold(0, |value, digit| MAX_REPEAT.min(value * 10 + u32::from(digit - b'0')));
        (!digits.is_empty()).then_some(value)
    }

    fn counts(&mut self) -> Option<(u32, Option<u32>)> {
        let mut rest = &self.rest[1..];
        let least = Self::count(&mut rest)?;
        let most = match rest.strip_prefix(b",") {
            Some(after) => {
                rest = after;
                Self::count(&mut rest)
            }
            None => Some(least),
        };
        rest = rest.strip_prefix(b"}").filter(|_| most.is_none_or(|most| most >= least))?;
        self.rest = rest;
        Some((least, most))
    }

    fn copy(&mut self, node: usize, depth: usize) -> Option<usize> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut copy = self.nodes[node].clone();
        match &mut copy {
            Node::Look { body, .. } | Node::Repeat { body, .. } | Node::Group { body, .. } => {
                *body = self.copy(*body, depth + 1)?;
            }
            Node::Either(first, second) => {
                *first = self.copy(*first, depth + 1)?;
                *second = self.copy(*second, depth + 1)?;
            }
            Node::Sequence(parts) => {
                for part in parts {
                    *part = self.copy(*part, depth + 1)?;
                }
            }
            _ => {}
        }
        self.add(copy)
    }

    fn expand(&mut self, body: usize, least: u32, most: Option<u32>) -> Option<usize> {
        let mut parts = Vec::new();
        let mut unused = Some(body);
        for _ in 0..least {
            parts.push(unused.take().or_else(|| self.copy(body, 0))?);
        }
        let more = most.map_or(1, |most| most - least);
        let kind = if most.is_none() { Repeat::Any } else { Repeat::Optional };
        for _ in 0..more {
            let body = unused.take().or_else(|| self.copy(body, 0))?;
            parts.push(self.add(Node::Repeat { body, kind, lazy: false })?);
        }
        self.add(Node::Sequence(parts))
    }

    fn body(&mut self) -> Option<usize> {
        let body = self.either()?;
        self.take(b")").then_some(body)
    }

    fn look(&mut self, negated: bool, behind: bool) -> Option<usize> {
        let body = self.body()?;
        let behind = if behind { self.width(body)? } else { 0 };
        self.add(Node::Look { body, negated, behind })
    }

    fn group(&mut self) -> Option<usize> {
        for (opening, negated, behind) in
            [(&b"?="[..], false, false), (b"?!", true, false), (b"?<=", false, true), (b"?<!", true, true)]
        {
            if self.take(opening) {
                return self.look(negated, behind);
            }
        }
        let captures = !self.take(b"?:");
        let name = if captures && self.take(b"?<") {
            let name = self.rest.split_off(..self.rest.iter().take_while(|&&byte| byte != b'>').count())?;
            self.next();
            name
        } else {
            &[]
        };
        let slot = (captures && self.groups < MAX_GROUPS).then(|| {
            self.groups += 1;
            self.groups
        });
        if let Some(slot) = slot.filter(|_| !name.is_empty()) {
            self.names[slot] = Some(name.to_vec());
        }
        let body = self.body()?;
        self.add(Node::Group { body, slot })
    }

    fn escaped(byte: u8) -> u8 {
        match byte {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            _ => byte,
        }
    }

    fn atom(&mut self) -> Option<usize> {
        let byte = self.next()?;
        let node = match byte {
            b'(' => return self.group(),
            b'[' => self.class()?,
            b'.' => Node::Any,
            b'^' => Node::LineStart,
            b'$' => Node::LineEnd,
            b'\\' if !self.rest.is_empty() => self.escape()?,
            _ => Node::Byte(byte),
        };
        self.add(node)
    }

    fn escape(&mut self) -> Option<Node> {
        let byte = self.next()?;
        Some(match byte {
            b'd' | b'w' | b's' | b'D' | b'W' | b'S' => {
                Node::Class { set: Set::named(byte), negated: byte.is_ascii_uppercase() }
            }
            b'b' | b'B' => Node::WordEdge { inside: byte == b'B' },
            b'1'..=b'9' => Node::Repeated(usize::from(byte - b'0')),
            b'x' => {
                let digit = |at: usize| char::from(*self.rest.get(at)?).to_digit(16);
                match digit(0).zip(digit(1)) {
                    Some((high, low)) => {
                        self.rest = &self.rest[2..];
                        Node::Byte((high << 4 | low) as u8)
                    }
                    None => Node::Byte(byte),
                }
            }
            _ => Node::Byte(Self::escaped(byte)),
        })
    }

    fn class(&mut self) -> Option<Node> {
        let mut set = Set::default();
        let negated = self.take(b"^");
        while !self.take(b"]") {
            let mut from = self.next()?;
            if from == b'\\'
                && let Some(byte) = self.next()
            {
                if b"dwsDWS".contains(&byte) {
                    set.add_set(Set::named(byte), byte.is_ascii_uppercase());
                    continue;
                }
                from = Self::escaped(byte);
            }
            match self.rest {
                [b'-', to, rest @ ..] if *to != b']' => {
                    self.rest = rest;
                    let to = if *to == b'\\' { self.next().unwrap_or(*to) } else { *to };
                    set.add(from..=to);
                }
                _ => set.add([from]),
            }
        }
        Some(Node::Class { set, negated })
    }

    fn width(&self, node: usize) -> Option<usize> {
        match &self.nodes[node] {
            Node::Byte(_) | Node::Any | Node::Class { .. } => Some(1),
            Node::LineStart | Node::LineEnd | Node::WordEdge { .. } | Node::Look { .. } => Some(0),
            Node::Sequence(parts) => parts.iter().map(|&part| self.width(part)).sum(),
            Node::Either(first, second) => self.width(*first).filter(|&width| self.width(*second) == Some(width)),
            Node::Group { body, .. } => self.width(*body),
            Node::Repeated(_) | Node::Repeat { .. } => None,
        }
    }
}
