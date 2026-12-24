use alloc::vec::Vec;

use web::attributes;
use web::color;
use web::css::Border;

use crate::form::MAX_VALUE;
use crate::html::{heading, is_block, is_void};
use crate::parse::{Current, List, Open, Parser, Tag};
use crate::platform::Platform;
use crate::style::{Align, BoxStyle, Look, Style, Underline};
use crate::token::{Background, Picture, Target, Token, frame};
use crate::value::{is, is_any};

const MAX_OPEN: usize = 64;
const MAX_LISTS: usize = 8;
const BORDER_PADDING: i32 = 6;
const QUOTE_INDENT: i32 = 24;
const QUOTE_COLOR: u32 = 0xC8_CED8;
const LEFT_SIDE: u8 = 0b1000;
pub const ALL_SIDES: u8 = 0b1111;
const MOST_FIELD: usize = 91;

fn inline_look(tag: &[u8]) -> Option<Look> {
    Some(match tag {
        b"b" | b"strong" => Look::Bold,
        b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"address" => Look::Emphasis,
        b"code" | b"tt" | b"kbd" | b"samp" => Look::Code,
        b"s" | b"del" | b"strike" => Look::Struck,
        b"mark" => Look::Marked,
        b"sub" => Look::Below,
        b"sup" => Look::Above,
        _ => return None,
    })
}

fn font_scale(size: &[u8]) -> u8 {
    match size {
        [b'-', ..] => 0,
        [b'+', digit, ..] | [digit, ..] => match digit {
            b'6'.. => 3,
            b'4' | b'5' => 2,
            _ => 0,
        },
        [] => 0,
    }
}

fn roman(mut number: i32) -> Vec<u8> {
    const VALUES: [(i32, &[u8]); 13] = [
        (1000, b"m"),
        (900, b"cm"),
        (500, b"d"),
        (400, b"cd"),
        (100, b"c"),
        (90, b"xc"),
        (50, b"l"),
        (40, b"xl"),
        (10, b"x"),
        (9, b"ix"),
        (5, b"v"),
        (4, b"iv"),
        (1, b"i"),
    ];
    let mut text = Vec::new();
    for (value, letters) in VALUES {
        while number >= value {
            text.extend_from_slice(letters);
            number -= value;
        }
    }
    text
}

fn item_number(number: i32, numbering: u8) -> Vec<u8> {
    let mut number = number.max(1);
    let mut text = match numbering {
        b'a' | b'A' => {
            let mut letters = Vec::new();
            while number > 0 {
                number -= 1;
                letters.insert(0, b'a' + (number % 26) as u8);
                number /= 26;
            }
            letters
        }
        b'i' | b'I' => roman(number.min(3999)),
        _ => alloc::format!("{number}").into_bytes(),
    };
    if numbering.is_ascii_uppercase() {
        text.make_ascii_uppercase();
    }
    text
}

impl<P: Platform> Parser<'_, P> {
    pub fn tag(&mut self, tag: &Tag) {
        self.margin = 0;
        self.close_clickable(tag);
        if tag.is_closing {
            self.close(tag);
        } else {
            if !is_void(&tag.name) {
                self.open(tag);
                self.open_clickable(tag);
            }
            let is_link = tag.is(b"a");
            let anchor = tag.attribute(b"id").or_else(|| tag.attribute(b"name").filter(|_| is_link));
            if let Some(anchor) = anchor.filter(|anchor| !anchor.is_empty()) {
                self.page.anchors.push((anchor.to_vec(), self.page.tokens.len()));
            }
        }
        self.content(tag);
    }

    fn close(&mut self, tag: &Tag) {
        let Some(open) = self.open.last_mut().filter(|open| tag.is(&open.tag)) else { return };
        open.depth -= 1;
        if open.depth > 0 {
            return;
        }
        let Some(open) = self.open.pop() else { return };
        let look = self.now.look;
        self.now = open.saved;
        if open.look != Some(look) {
            self.now.look = look;
        }
        self.hidden -= usize::from(open.is_hidden);
        if open.has_border {
            self.push(Token::BorderClose { padding_bottom: open.padding_bottom });
        }
        if open.has_flex {
            self.push(Token::FlexClose);
        }
        if open.has_frame {
            self.push(Token::FrameClose);
        }
        if open.has_background {
            self.push(Token::BackgroundClose);
        }
        self.margin = open.margin_bottom.max(self.margin);
    }

    fn style_of(&mut self, tag: &Tag) -> (Style, BoxStyle) {
        let mut style = self.page.sheet.style(tag.element(), &self.open);
        let mut frame = BoxStyle::default();
        if let Some(inline) = tag.attribute(b"style") {
            style.add_inline(&Style::parse(inline, self.settings.viewport));
            frame = BoxStyle::parse(inline, self.settings.viewport);
        }
        self.margin = style.margin_top;
        style.is_hidden |= attributes::has(tag.attributes, b"hidden");
        if tag.is(b"big") && style.scale == 0 {
            style.scale = 2;
        }
        if tag.is(b"font")
            && let Some(size) = tag.attribute(b"size")
            && font_scale(size) > 0
        {
            style.scale = font_scale(size);
        }
        if tag.is(b"center") {
            style.align = Some(Align::Center);
        }
        match tag.attribute(b"align") {
            Some(align) if is(align, b"center") => style.align = Some(Align::Center),
            Some(align) if is(align, b"right") => style.align = Some(Align::Right),
            _ => {}
        }
        if tag.is(b"u") || tag.is(b"ins") {
            style.underline = Some(Underline::Line);
        }
        (style, frame)
    }

    fn open(&mut self, tag: &Tag) {
        let (style, more) = self.style_of(tag);
        let look = style.look.filter(|_| self.now.look == Look::Normal);
        let frame = frame(&style, &more);
        let is_plain = Style { look, margin_top: 0, list_mark: None, ..style } == Style::default();
        if is_plain && frame.is_none() && !more.clips {
            if let Some(open) = self.open.last_mut().filter(|open| tag.is(&open.tag)) {
                open.depth += 1;
            }
            return;
        }
        if self.open.len() >= MAX_OPEN {
            return;
        }
        let saved = self.now;
        self.hidden += usize::from(style.is_hidden);
        self.apply(&style, look, is_block(&tag.name));
        let draws = is_block(&tag.name) && self.hidden == 0;
        let border = style.border.filter(|_| draws);
        if let Some(border) = border {
            let indent = self.now.paint.indent;
            self.push(Token::BorderOpen { border, indent, fits_frame: frame.is_some() });
            if border.sides == ALL_SIDES {
                self.now.paint.indent += BORDER_PADDING;
            }
        }
        if style.is_flex && draws {
            self.push(Token::FlexOpen { gap: more.gap, justify: more.justify });
        }
        let shown_frame = frame.filter(|_| draws);
        if let Some(frame) = shown_frame {
            self.push(Token::FrameOpen(frame));
        }
        let background = style.background.filter(|_| draws);
        if let Some(color) = background {
            self.push(Token::BackgroundOpen { color, fits_frame: shown_frame.is_some() });
        }
        self.open.push(Open {
            tag: tag.name,
            classes: tag.attribute(b"class").unwrap_or(b"").to_vec(),
            depth: 1,
            saved,
            look,
            is_hidden: style.is_hidden,
            has_border: border.is_some(),
            has_flex: style.is_flex && draws,
            has_frame: shown_frame.is_some(),
            has_background: background.is_some(),
            padding_bottom: shown_frame.map_or(0, |frame| frame.padding.bottom),
            margin_bottom: more.margin_bottom,
        });
    }

    fn apply(&mut self, style: &Style, look: Option<Look>, fills_block: bool) {
        let Current { paint, case, keeps_spaces, look: known_look } = &mut self.now;
        paint.color = style.color.or(paint.color);
        paint.background = style.background.map(|color| Background { color, fills_block }).or(paint.background);
        paint.underline = style.underline.or(paint.underline);
        paint.align = style.align.or(paint.align);
        paint.indent += style.indent;
        if style.scale > 0 {
            paint.scale = style.scale;
        }
        if style.line_height > 0 {
            paint.line_height = style.line_height;
        }
        *case = style.case.or(*case);
        *keeps_spaces = style.spaces.map_or(*keeps_spaces, |spaces| spaces == crate::style::Spaces::Kept);
        *known_look = look.unwrap_or(*known_look);
    }

    fn content(&mut self, tag: &Tag) {
        let is_opening = !tag.is_closing;
        if let Some(level) = heading(&tag.name) {
            if is_opening {
                self.line_break(true);
                self.now.look = if level <= 2 { Look::Heading } else { Look::Subheading };
            } else {
                self.now.look = Look::Normal;
                self.line_break(true);
            }
            return;
        }
        if let Some(look) = inline_look(&tag.name) {
            if is_opening {
                self.look_like(look);
            } else if self.now.look == look {
                self.now.look = Look::Normal;
            }
            return;
        }
        match &*tag.name {
            b"br" => self.line_break(false),
            b"a" => self.anchor(tag),
            b"font" => {
                if tag.is_closing {
                    self.now.paint.color = None;
                } else if let Some(color) = tag.attribute(b"color").and_then(color::parse) {
                    self.now.paint.color = Some(color);
                }
            }
            b"hr" if self.hidden == 0 => self.push(Token::Rule),
            b"canvas" if is_opening && self.hidden == 0 => self.canvas(tag),
            b"input" if is_opening => self.input(tag),
            b"img" if is_opening => self.image(tag),
            b"ul" | b"ol" => self.list(tag),
            b"li" if is_opening => self.list_item(tag),
            b"dd" if is_opening => {
                self.line_break(false);
                self.literal(b"  ", Look::Normal, None);
            }
            b"tr" if is_opening => {
                self.line_break(false);
                self.cells = 0;
            }
            b"td" | b"th" => self.cell(tag),
            b"form" => {
                self.action = tag.attribute(b"action").filter(|_| is_opening).unwrap_or(b"").to_vec();
                self.line_break(false);
            }
            b"p" | b"dt" => self.line_break(true),
            b"table" => {
                self.line_break(true);
                self.cells = 0;
            }
            b"blockquote" => self.quote(is_opening),
            b"div" | b"section" | b"article" | b"header" | b"footer" | b"nav" | b"pre" | b"dl" | b"main" => {
                self.line_break(false);
            }
            _ => {}
        }
    }

    fn anchor(&mut self, tag: &Tag) {
        if !tag.is_closing {
            let address = tag.filled(b"href").map(|address| Target::Address(address.to_vec()));
            self.link = address.and_then(|address| self.page.add_link(address));
            self.look_like(Look::Link);
            self.link_depth += 1;
            return;
        }
        self.link_depth = self.link_depth.saturating_sub(1);
        if self.link_depth == 0 {
            if self.now.look == Look::Link {
                self.now.look = Look::Normal;
            }
            self.link = None;
        }
    }

    fn quote(&mut self, is_opening: bool) {
        self.line_break(true);
        if !is_opening {
            if self.hidden == 0 {
                self.push(Token::BorderClose { padding_bottom: 0 });
            }
            self.now.paint.indent = (self.now.paint.indent - QUOTE_INDENT).max(0);
            return;
        }
        if self.now.paint.indent < 200 {
            self.now.paint.indent += QUOTE_INDENT;
        }
        if self.hidden == 0 {
            let indent = (self.now.paint.indent - QUOTE_INDENT / 2).max(0);
            let border = Border { width: 3, sides: LEFT_SIDE, color: QUOTE_COLOR };
            self.push(Token::BorderOpen { border, indent, fits_frame: false });
        }
    }

    fn cell(&mut self, tag: &Tag) {
        let is_header = tag.is(b"th");
        if tag.is_closing {
            if is_header && self.now.look == Look::Bold {
                self.now.look = Look::Normal;
            }
            return;
        }
        if self.cells > 0 {
            self.literal(b"|", Look::Normal, None);
        }
        self.cells += 1;
        if is_header {
            self.look_like(Look::Bold);
        }
    }

    fn list(&mut self, tag: &Tag) {
        if tag.is_closing {
            self.lists.pop();
        } else if self.lists.len() < MAX_LISTS {
            let is_ordered = tag.is(b"ol");
            let numbering = tag.attribute(b"type").filter(|_| is_ordered).and_then(|kind| kind.first().copied());
            let start = if is_ordered { attributes::number(tag.attributes, b"start") } else { 0 };
            let viewport = self.settings.viewport;
            let inline = tag.attribute(b"style").and_then(|style| Style::parse(style, viewport).list_mark);
            self.lists.push(List {
                is_ordered,
                numbering: numbering.filter(|kind| b"aAiI1".contains(kind)).unwrap_or(b'1'),
                count: (start - 1).max(0),
                mark: inline.or_else(|| self.page.sheet.style(tag.element(), &self.open).list_mark),
            });
        }
        self.line_break(false);
    }

    fn list_item(&mut self, tag: &Tag) {
        self.line_break(false);
        let depth = self.lists.len().max(1);
        let is_flex = tag.attribute(b"style").is_some_and(crate::style::is_flex)
            || self.page.sheet.style(tag.element(), &self.open).is_flex;
        let mut marker = b"  ".repeat(depth.min(9));
        let list = self.lists.last_mut();
        let mark = list.as_ref().and_then(|list| list.mark);
        let has_own_bullet = matches!(mark, Some(b'-' | b'*' | b'+'));
        match list {
            _ if mark == Some(b'N') || is_flex => {}
            Some(list) if mark == Some(b'1') || list.is_ordered && !has_own_bullet => {
                list.count += 1;
                marker.extend(item_number(list.count, list.numbering));
                marker.push(b'.');
            }
            _ => marker.push(match mark {
                Some(mark) if has_own_bullet => mark,
                _ => b"-*+"[(depth - 1).min(2)],
            }),
        }
        self.literal(&marker, Look::Normal, None);
    }

    fn canvas(&mut self, tag: &Tag) {
        let size = |name, default, most| match attributes::number(tag.attributes, name) {
            0 => default,
            size => size.min(most),
        };
        let (width, height) = (size(b"width", 300, 800), size(b"height", 150, 600));
        let Some(slot) = self.pictures.add_canvas(tag.attribute(b"id").unwrap_or(b""), width, height) else { return };
        self.line_break(false);
        let align = self.now.paint.align;
        self.push(Token::Picture(Picture { slot, width, height, float: None, align }));
        self.line_break(false);
    }

    fn image(&mut self, tag: &Tag) {
        let style = tag.attribute(b"style").unwrap_or(b"");
        if attributes::has(tag.attributes, b"hidden") || crate::style::is_hidden(style) {
            return;
        }
        let source = crate::picture::source(tag.attributes);
        let float = crate::style::float(style);
        if let Some(source) = source
            && self.hidden == 0
            && let Some(slot) = self.pictures.find(source, self.platform, !self.settings.is_loading)
        {
            let size = |name| attributes::number(tag.attributes, name);
            let picture =
                Picture { slot, width: size(b"width"), height: size(b"height"), float, align: self.now.paint.align };
            if float.is_none() {
                self.line_break(false);
            }
            self.push(Token::Picture(picture));
            if float.is_none() {
                self.line_break(false);
            }
            return;
        }
        let label = tag.filled(b"alt").map_or(b"img".to_vec(), crate::picture::decoded_label);
        let label = [b"[", label.as_slice(), b"]"].concat();
        match source {
            Some(source) => {
                let link = self.page.add_link(Target::Address(source.to_vec()));
                self.literal(&label, Look::Link, link);
            }
            None => self.literal(&label, Look::Emphasis, None),
        }
    }

    fn input(&mut self, tag: &Tag) {
        let kind = tag.attribute(b"type").unwrap_or(b"");
        let id = tag.filled(b"id").or_else(|| tag.filled(b"name")).unwrap_or(b"");
        if is_any(kind, &[b"radio", b"checkbox"]) {
            return self.check(tag, id, is(kind, b"radio"));
        }
        if is_any(kind, &[b"submit", b"image"]) {
            let label = tag.filled(b"value").unwrap_or(b"Submit");
            let label = [b"[", &label[..label.len().min(59)], b"]"].concat();
            let target = self.submit(tag);
            return self.link_or_plain(&label, Some(target));
        }
        if self.form.value(id).is_none()
            && let Some(value) = tag.filled(b"value")
        {
            self.form.set(id, &value[..value.len().min(MAX_VALUE)]);
        }
        if let Some(name) = tag.filled(b"name") {
            self.form.set_name(id, name);
        }
        if !is(kind, b"hidden") {
            self.text_field(tag, id, is(kind, b"password"));
        }
    }

    fn check(&mut self, tag: &Tag, id: &[u8], is_radio: bool) {
        if self.form.value(id).is_none() && attributes::has(tag.attributes, b"checked") {
            self.form.set(id, b"on");
        }
        let is_on = self.form.is_on(id);
        if let Some(name) = tag.filled(b"name") {
            self.form.set_name(id, if is_on { name } else { b"" });
        }
        let shown: &[u8] = match (is_radio, is_on) {
            (true, true) => b"(o)",
            (true, false) => b"( )",
            (false, true) => b"[x]",
            (false, false) => b"[ ]",
        };
        self.link_or_plain(shown, (!id.is_empty()).then(|| Target::Check(id.to_vec())));
    }

    fn text_field(&mut self, tag: &Tag, id: &[u8], is_secret: bool) {
        let stored = self.form.value(id);
        let is_focused = !id.is_empty() && self.form.is_focused(id);
        let value = stored.or_else(|| tag.filled(b"value"));
        let mut shown = match value.or_else(|| tag.filled(b"placeholder")) {
            Some(text) => text.to_vec(),
            None => b"____".to_vec(),
        };
        if is_secret && value.is_some() {
            shown.fill(b'*');
        }
        shown.truncate(MOST_FIELD);
        if is_focused {
            let cursor = if stored.is_some() { self.form.cursor.min(shown.len()) } else { shown.len() };
            shown.insert(cursor, b'|');
        }
        let shown = [b"[", shown.as_slice(), b"]"].concat();
        self.link_or_plain(&shown, (!id.is_empty()).then(|| Target::Field(id.to_vec())));
    }
}
