use alloc::vec::Vec;

use web::attributes;
use web::css::{Selector, class_count, has_classes};
use web::text::trim;

use crate::style::{Align, Style};
use crate::value::{Viewport, is, starts};

const MAX_RULES: usize = 160;
const MAX_VARIABLES: usize = 256;
const MAX_ROUNDS: usize = 6;
const MAX_VARIABLE: usize = 1024;
const MAX_SHEET: usize = 256 << 10;
const MAX_SELECTOR: usize = 95;
const IMPORTANT: u32 = 1 << 16;

const PROPERTIES: [&[&[u8]]; 16] = [
    &[b"color"],
    &[b"font-weight", b"font-style", b"font", b"text-decoration", b"text-decoration-line"],
    &[b"text-decoration", b"text-decoration-line"],
    &[b"text-transform"],
    &[b"background", b"background-color"],
    &[b"text-align"],
    &[b"font-size", b"font"],
    &[b"display", b"visibility"],
    &[b"margin", b"margin-top", b"padding", b"padding-top"],
    &[b"margin-left", b"padding-left"],
    &[b"border", b"border-top", b"border-right", b"border-bottom", b"border-left"],
    &[b"list-style-type", b"list-style"],
    &[b"line-height"],
    &[b"white-space"],
    &[b"width"],
    &[b"height"],
];

#[derive(Clone, Copy)]
enum Group {
    Color,
    Look,
    Underline,
    Case,
    Background,
    Align,
    Scale,
    Display,
    Margin,
    Indent,
    Border,
    ListMark,
    LineHeight,
    Spaces,
    Width,
    Height,
}

struct Rule {
    selector: Selector,
    style: Style,
    specificity: u32,
    important: u16,
}

impl Rule {
    fn priority(&self, group: Group) -> u32 {
        self.specificity + if self.important >> group as u16 & 1 == 1 { IMPORTANT } else { 0 }
    }
}

#[derive(Clone, Copy)]
pub struct Element<'a> {
    pub tag: &'a [u8],
    pub attributes: &'a [u8],
}

pub trait Ancestor {
    fn tag(&self) -> &[u8];
    fn classes(&self) -> &[u8];
}

#[derive(Default)]
pub struct Sheet {
    rules: Vec<Rule>,
}

#[derive(Default)]
pub struct RootStyle {
    pub color: Option<u32>,
    pub background: Option<u32>,
    pub width: i32,
    pub max_width: i32,
    pub auto_margins: crate::style::Sides,
    pub margin_top: i32,
    pub padding: crate::style::Padding,
    pub align: Option<Align>,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn trim_spaces(mut text: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = text
        && is_space(*first)
    {
        text = rest;
    }
    while let [rest @ .., last] = text
        && is_space(*last)
    {
        text = rest;
    }
    text
}

fn is_important(style: &[u8], name: &[u8]) -> bool {
    let starts_here = |&at: &usize| {
        let before = at.checked_sub(1).map_or(b' ', |before| style[before]);
        (is_space(before) || b";{\"'".contains(&before)) && starts(&style[at..], name)
    };
    let value = (0..style.len()).filter(starts_here).find_map(|at| {
        let rest = &style[at + name.len()..];
        rest[rest.iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count()..].strip_prefix(b":")
    });
    let value = value.and_then(|value| value.split(|byte| matches!(byte, b';' | b'}')).next()).unwrap_or(b"");
    value.split(|&byte| byte == b'!').skip(1).any(|word| starts(trim(word), b"important"))
}

struct Variables<'a>(Vec<(&'a [u8], Vec<u8>)>);

impl<'a> Variables<'a> {
    fn collect(sheet: &'a [u8]) -> Self {
        let mut known = Vec::new();
        let mut at = 0;
        while at < sheet.len() {
            if !sheet[at..].starts_with(b"--") {
                at += 1;
                continue;
            }
            let is_name = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
            let name = &sheet[at..][..sheet[at..].iter().take_while(|byte| is_name(byte)).count()];
            at += name.len();
            let spaces = sheet[at..].iter().take_while(|&&byte| is_space(byte)).count();
            if sheet.get(at + spaces) != Some(&b':') {
                continue;
            }
            let start = at + spaces + 1;
            let mut depth = 0;
            let end = sheet[start..].iter().position(|byte| {
                match byte {
                    b'(' => depth += 1,
                    b')' if depth > 0 => depth -= 1,
                    b';' | b'}' if depth == 0 => return true,
                    _ => {}
                }
                false
            });
            at = end.map_or(sheet.len(), |end| start + end);
            if known.len() < MAX_VARIABLES {
                known.push((name, trim_spaces(&sheet[start..at]).to_vec()));
            }
        }
        let mut variables = Self(known);
        for _ in 0..MAX_ROUNDS {
            let mut has_changed = false;
            for index in 0..variables.0.len() {
                if let Some(value) = variables.fill_in(&variables.0[index].1, MAX_VARIABLE) {
                    variables.0[index].1 = value;
                    has_changed = true;
                }
            }
            if !has_changed {
                break;
            }
        }
        variables
    }

    fn fill_in(&self, text: &[u8], limit: usize) -> Option<Vec<u8>> {
        let mut filled = Vec::new();
        let mut has_changed = false;
        let mut at = 0;
        while at < text.len() {
            if filled.len() > limit {
                return None;
            }
            let inner = text[at..].strip_prefix(b"var(");
            let Some((name, fallback, len)) = inner.and_then(split_variable) else {
                filled.push(text[at]);
                at += 1;
                continue;
            };
            let value = self.0.iter().find(|(known, _)| *known == trim(name)).map(|(_, value)| value.as_slice());
            filled.extend_from_slice(value.or(fallback.map(trim)).unwrap_or(b""));
            has_changed = true;
            at += b"var(".len() + len;
        }
        has_changed.then_some(filled)
    }
}

type Variable<'a> = (&'a [u8], Option<&'a [u8]>, usize);

fn split_variable(inner: &[u8]) -> Option<Variable<'_>> {
    let mut depth = 1;
    let mut comma = None;
    let close = inner.iter().enumerate().position(|(at, byte)| {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 1 && comma.is_none() => comma = Some(at),
            _ => {}
        }
        depth == 0
    })?;
    let name = &inner[..comma.unwrap_or(close)];
    Some((name, comma.map(|comma| &inner[comma + 1..close]), close + 1))
}

fn attribute_matches(value: &[u8], wanted: &[u8], operator: u8) -> bool {
    match operator {
        b'=' => value == wanted,
        _ if wanted.is_empty() => !b"^$*~".contains(&operator),
        b'^' => value.starts_with(wanted),
        b'$' => value.ends_with(wanted),
        b'*' => value.windows(wanted.len()).any(|window| window == wanted),
        b'~' => value.split(|&byte| is_space(byte) || byte == 0x0C).any(|word| word == wanted),
        _ => true,
    }
}

pub fn selects(selector: &Selector, element: Element) -> bool {
    let attribute = |name| attributes::find(element.attributes, name);
    if !selector.tag.is_empty() && *selector.tag != *element.tag {
        return false;
    }
    if !selector.classes.is_empty() && !attribute(b"class").is_some_and(|value| has_classes(value, &selector.classes)) {
        return false;
    }
    if !selector.id.is_empty() && !attribute(b"id").is_some_and(|value| is(value, &selector.id)) {
        return false;
    }
    if selector.attribute.is_empty() {
        return true;
    }
    match selector.operator {
        None => attributes::has(element.attributes, &selector.attribute),
        Some(operator) => {
            attribute(&selector.attribute).is_some_and(|value| attribute_matches(value, &selector.value, operator))
        }
    }
}

fn is_inside(selector: &Selector, ancestors: &[impl Ancestor]) -> bool {
    if !selector.inside_classes.is_empty() {
        return ancestors.iter().any(|ancestor| has_classes(ancestor.classes(), &selector.inside_classes));
    }
    selector.inside_tag.is_empty() || ancestors.iter().any(|ancestor| *ancestor.tag() == *selector.inside_tag)
}

impl Sheet {
    pub fn add(&mut self, text: &[u8], viewport: Viewport) {
        let filled = Variables::collect(text).fill_in(text, MAX_SHEET);
        let mut rest = filled.as_deref().unwrap_or(text);
        while self.rules.len() < MAX_RULES {
            let skipped = rest.iter().take_while(|&&byte| is_space(byte) || matches!(byte, b';' | b'}')).count();
            rest = &rest[skipped..];
            let Some(open) = rest.iter().position(|byte| matches!(byte, b'{' | b'}')) else { return };
            let (selectors, from_open) = rest.split_at(open);
            rest = from_open;
            let Some(declarations) = rest.strip_prefix(b"{") else { continue };
            let end = declarations.iter().position(|&byte| byte == b'}').unwrap_or(declarations.len());
            self.add_rules(selectors, &declarations[..end], viewport);
            rest = &declarations[end..];
        }
    }

    fn add_rules(&mut self, selectors: &[u8], declarations: &[u8], viewport: Viewport) {
        let mut style = Style::parse(declarations, viewport);
        style.is_hidden &= !style.is_flex;
        if style == Style::default() {
            return;
        }
        let important = PROPERTIES.iter().enumerate().fold(0, |important, (bit, names)| {
            important | u16::from(names.iter().any(|name| is_important(declarations, name))) << bit
        });
        for text in selectors.split(|&byte| byte == b',').map(trim_spaces) {
            if text.is_empty() || text.len() > MAX_SELECTOR || self.rules.len() >= MAX_RULES {
                continue;
            }
            let Some(selector) = Selector::parse(text) else { continue };
            let count = |is_there: bool| u32::from(is_there);
            let classes = class_count(&selector.classes) + class_count(&selector.inside_classes);
            let specificity = 100 * count(!selector.id.is_empty())
                + 10 * (classes as u32 + count(!selector.attribute.is_empty()))
                + count(!selector.tag.is_empty())
                + count(!selector.inside_tag.is_empty());
            self.rules.push(Rule { selector, style, specificity, important });
        }
    }

    fn matching<'a>(&'a self, element: Element<'a>, ancestors: &'a [impl Ancestor]) -> impl Iterator<Item = &'a Rule> {
        self.rules.iter().filter(move |rule| selects(&rule.selector, element) && is_inside(&rule.selector, ancestors))
    }

    pub fn style(&self, element: Element, ancestors: &[impl Ancestor]) -> Style {
        const PADDING: usize = PROPERTIES.len();
        const AUTO_MARGINS: usize = PADDING + 1;
        const MAX_WIDTH: usize = AUTO_MARGINS + 1;
        let mut style = Style::default();
        let mut best = [0; MAX_WIDTH + 1];
        for rule in self.matching(element, ancestors) {
            let new = &rule.style;
            let mut wins = |is_set: bool, group: Group, slot: usize| {
                let wins = is_set && rule.priority(group) >= best[slot];
                if wins {
                    best[slot] = rule.priority(group);
                }
                wins
            };
            macro_rules! take {
                ($group:ident, $is_set:expr, $($field:ident),+) => {
                    if wins($is_set, Group::$group, Group::$group as usize) {
                        $(style.$field = new.$field;)+
                    }
                };
            }
            take!(Color, new.color.is_some(), color);
            take!(Look, new.look.is_some(), look);
            take!(Underline, new.underline.is_some(), underline);
            take!(Case, new.case.is_some(), case);
            take!(Background, new.background.is_some(), background);
            take!(Align, new.align.is_some(), align);
            take!(Scale, new.scale > 0, scale);
            take!(Display, new.is_hidden || new.is_flex, is_hidden, is_flex);
            take!(Margin, new.margin_top > 0, margin_top);
            take!(Indent, new.indent > 0, indent);
            take!(Border, new.border.is_some(), border);
            take!(ListMark, new.list_mark.is_some(), list_mark);
            take!(LineHeight, new.line_height > 0, line_height);
            take!(Spaces, new.spaces.is_some(), spaces);
            take!(Width, new.width > 0, width);
            take!(Height, new.height > 0, height);
            if wins(new.max_width > 0, Group::Width, MAX_WIDTH) {
                style.max_width = new.max_width;
            }
            if wins(new.auto_margins.any(), Group::Indent, AUTO_MARGINS) {
                style.auto_margins = new.auto_margins;
            }
            if wins(new.padding != crate::style::Padding::default(), Group::Margin, PADDING) {
                style.padding = new.padding;
            }
        }
        style
    }

    pub fn root(&self) -> RootStyle {
        let mut root = RootStyle::default();
        for Rule { selector, style, .. } in &self.rules {
            let is_plain = selector.classes.is_empty() && selector.id.is_empty() && selector.attribute.is_empty();
            if !is_plain || !matches!(&*selector.tag, b"body" | b"html") {
                continue;
            }
            root.background = style.background.or(root.background);
            root.color = style.color.or(root.color);
            if style.width > 0 {
                root.width = style.width;
            }
            if style.max_width > 0 {
                root.max_width = style.max_width;
            }
            if style.padding != crate::style::Padding::default() {
                root.padding = style.padding;
            }
            root.align = style.align.or(root.align);
            if style.auto_margins.any() {
                root.auto_margins = style.auto_margins;
            }
            if style.margin_top > 0 {
                root.margin_top = style.margin_top;
            }
        }
        root
    }
}
