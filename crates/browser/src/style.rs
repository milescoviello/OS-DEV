use web::color;
use web::css::{Border, border, property};

use crate::value::{Viewport, contains, first, font_scale, is, is_any, line_height, starts, words};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Normal,
    Heading,
    Subheading,
    Link,
    Bold,
    Emphasis,
    Code,
    Struck,
    Marked,
    Below,
    Above,
}

impl Look {
    pub fn color(self) -> u32 {
        match self {
            Self::Heading => 0x10_306E,
            Self::Subheading => 0x24_3B70,
            Self::Link => 0x15_60C0,
            Self::Bold | Self::Marked => 0x10_1015,
            Self::Emphasis => 0x6A_4A1A,
            Self::Code => 0xA8_3254,
            Self::Struck => 0x80_8890,
            Self::Normal | Self::Below | Self::Above => 0x20_2024,
        }
    }

    pub fn line_height(self) -> i32 {
        match self {
            Self::Heading => 34,
            Self::Subheading => 24,
            _ => 18,
        }
    }

    pub fn scale(self) -> i32 {
        if self == Self::Heading { 2 } else { 1 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Underline {
    Line,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Case {
    Upper,
    Lower,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spaces {
    Kept,
    Joined,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Center,
    End,
    Between,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Sides {
    pub left: bool,
    pub right: bool,
}

impl Sides {
    pub fn any(self) -> bool {
        self.left || self.right
    }

    pub fn has(self, side: Side) -> bool {
        if side == Side::Left { self.left } else { self.right }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Padding {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Style {
    pub color: Option<u32>,
    pub look: Option<Look>,
    pub underline: Option<Underline>,
    pub case: Option<Case>,
    pub background: Option<u32>,
    pub align: Option<Align>,
    pub scale: u8,
    pub is_hidden: bool,
    pub is_flex: bool,
    pub margin_top: i32,
    pub indent: i32,
    pub border: Option<Border>,
    pub list_mark: Option<u8>,
    pub line_height: i32,
    pub spaces: Option<Spaces>,
    pub width: i32,
    pub max_width: i32,
    pub auto_margins: Sides,
    pub padding: Padding,
    pub height: i32,
}

#[derive(Clone, Copy, Default)]
pub struct BoxStyle {
    pub gap: i32,
    pub justify: Option<Justify>,
    pub margin_bottom: i32,
    pub is_border_box: bool,
    pub min_height: i32,
    pub max_height: i32,
    pub clips: bool,
    pub clear: Sides,
}

fn look(style: &[u8]) -> Option<Look> {
    let is_heavy =
        |value: &[u8]| is_any(value, &[b"bold", b"bolder"]) || value.len() >= 3 && matches!(value[0], b'6'..=b'9');
    if property(style, b"font-weight").is_some_and(is_heavy) {
        return Some(Look::Bold);
    }
    if property(style, b"font-style").is_some_and(|value| is_any(value, &[b"italic", b"oblique"])) {
        return Some(Look::Emphasis);
    }
    if let Some(font) = property(style, b"font") {
        if contains(font, b"bold") {
            return Some(Look::Bold);
        }
        if contains(font, b"italic") {
            return Some(Look::Emphasis);
        }
    }
    decoration(style).filter(|value| contains(value, b"line-through")).map(|_| Look::Struck)
}

fn decoration(style: &[u8]) -> Option<&[u8]> {
    first(style, &[b"text-decoration", b"text-decoration-line"])
}

fn list_mark(style: &[u8]) -> Option<u8> {
    words(first(style, &[b"list-style-type", b"list-style"])?).find_map(|word| match word {
        _ if is(word, b"none") => Some(b'N'),
        _ if is(word, b"disc") => Some(b'-'),
        _ if is(word, b"circle") => Some(b'*'),
        _ if is(word, b"square") => Some(b'+'),
        _ if is(word, b"decimal") => Some(b'1'),
        _ => None,
    })
}

fn auto_margins(style: &[u8]) -> Sides {
    let is_auto = |name| property(style, name).is_some_and(|value| starts(value, b"auto"));
    let sides = Sides { left: is_auto(b"margin-left"), right: is_auto(b"margin-right") };
    let both = property(style, b"margin").is_some_and(|value| words(value).any(|word| is(word, b"auto")));
    if !sides.any() && both { Sides { left: true, right: true } } else { sides }
}

fn padding(style: &[u8], viewport: Viewport) -> Padding {
    let all = property(style, b"padding");
    let side = |name, from_all: fn(Viewport, &[u8]) -> i32| match property(style, name) {
        Some(value) => viewport.space(value),
        None => all.map_or(0, |value| from_all(viewport, value)),
    };
    Padding {
        left: side(b"padding-left", Viewport::side_space),
        right: side(b"padding-right", Viewport::side_space),
        top: side(b"padding-top", Viewport::space),
        bottom: side(b"padding-bottom", Viewport::space),
    }
}

pub fn is_hidden(style: &[u8]) -> bool {
    property(style, b"display").is_some_and(|value| is(value, b"none"))
        || property(style, b"visibility").is_some_and(|value| is(value, b"hidden"))
}

pub fn is_flex(style: &[u8]) -> bool {
    property(style, b"display").is_some_and(|value| is_any(value, &[b"flex", b"inline-flex"]))
        && !property(style, b"flex-direction").is_some_and(|value| is(value, b"column"))
}

pub fn float(style: &[u8]) -> Option<Side> {
    let value = property(style, b"float")?;
    if starts(value, b"left") {
        Some(Side::Left)
    } else if starts(value, b"right") {
        Some(Side::Right)
    } else {
        None
    }
}

impl Style {
    pub fn parse(style: &[u8], viewport: Viewport) -> Self {
        let margin = property(style, b"margin");
        let indent = property(style, b"margin-left").map(|value| viewport.space(value));
        let underline = decoration(style).and_then(|value| match value {
            _ if contains(value, b"underline") => Some(Underline::Line),
            _ if contains(value, b"none") => Some(Underline::None),
            _ => None,
        });
        let case = property(style, b"text-transform").and_then(|value| match value {
            _ if is(value, b"uppercase") => Some(Case::Upper),
            _ if is(value, b"lowercase") => Some(Case::Lower),
            _ => None,
        });
        let align = property(style, b"text-align").and_then(|value| match value {
            _ if is(value, b"center") => Some(Align::Center),
            _ if is(value, b"right") => Some(Align::Right),
            _ => None,
        });
        let spaces = property(style, b"white-space").and_then(|value| match value {
            _ if is_any(value, &[b"pre", b"pre-wrap", b"pre-line"]) => Some(Spaces::Kept),
            _ if is_any(value, &[b"normal", b"nowrap"]) => Some(Spaces::Joined),
            _ => None,
        });
        Self {
            color: property(style, b"color").and_then(color::parse),
            look: look(style),
            underline,
            case,
            background: first(style, &[b"background-color", b"background"]).and_then(color::parse),
            align,
            scale: font_scale(style),
            is_hidden: is_hidden(style),
            is_flex: is_flex(style),
            margin_top: first(style, &[b"margin-top", b"margin"]).map_or(0, |value| viewport.space(value)),
            indent: indent.unwrap_or_else(|| margin.map_or(0, |value| viewport.side_space(value))),
            border: border(style),
            list_mark: list_mark(style),
            line_height: property(style, b"line-height").map_or(0, line_height),
            spaces,
            width: viewport.length(style, b"width"),
            max_width: viewport.length(style, b"max-width"),
            auto_margins: auto_margins(style),
            padding: padding(style, viewport),
            height: viewport.length(style, b"height"),
        }
    }

    pub fn add_inline(&mut self, inline: &Self) {
        self.color = inline.color.or(self.color);
        self.look = inline.look.or(self.look);
        self.underline = inline.underline.or(self.underline);
        self.case = inline.case.or(self.case);
        self.background = inline.background.or(self.background);
        self.align = inline.align.or(self.align);
        self.border = inline.border.or(self.border);
        self.spaces = inline.spaces.or(self.spaces);
        self.is_hidden |= inline.is_hidden;
        self.is_flex |= inline.is_flex;
        if inline.scale > 0 {
            self.scale = inline.scale;
        }
        if inline.auto_margins.any() {
            self.auto_margins = inline.auto_margins;
        }
        for (known, value) in [
            (&mut self.margin_top, inline.margin_top),
            (&mut self.indent, inline.indent),
            (&mut self.line_height, inline.line_height),
            (&mut self.width, inline.width),
            (&mut self.max_width, inline.max_width),
            (&mut self.height, inline.height),
            (&mut self.padding.left, inline.padding.left),
            (&mut self.padding.right, inline.padding.right),
            (&mut self.padding.top, inline.padding.top),
            (&mut self.padding.bottom, inline.padding.bottom),
        ] {
            if value > 0 {
                *known = value;
            }
        }
    }
}

impl BoxStyle {
    pub fn parse(style: &[u8], viewport: Viewport) -> Self {
        let justify = property(style, b"justify-content").and_then(|value| match value {
            _ if is(value, b"center") => Some(Justify::Center),
            _ if is_any(value, &[b"flex-end", b"end", b"right"]) => Some(Justify::End),
            _ if is_any(value, &[b"space-between", b"space-around", b"space-evenly"]) => Some(Justify::Between),
            _ => None,
        });
        let clear = property(style, b"clear").unwrap_or(b"");
        let is_both = starts(clear, b"both");
        let overflow = first(style, &[b"overflow", b"overflow-y"]).unwrap_or(b"");
        Self {
            gap: first(style, &[b"gap", b"column-gap"]).map_or(0, |value| viewport.space(value)),
            justify,
            margin_bottom: first(style, &[b"margin-bottom", b"margin"]).map_or(0, |value| viewport.space(value)),
            is_border_box: property(style, b"box-sizing").is_some_and(|value| starts(value, b"bor")),
            min_height: viewport.length(style, b"min-height"),
            max_height: viewport.length(style, b"max-height"),
            clips: starts(overflow, b"hidden") || starts(overflow, b"clip"),
            clear: Sides { left: is_both || starts(clear, b"left"), right: is_both || starts(clear, b"right") },
        }
    }
}
