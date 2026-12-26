use alloc::vec::Vec;
use core::ops::Range;

use web::attributes::{find, has};
use web::text::Text;
use web::{entity, reader};

use crate::form::{Choices, Form, enclosing_form, options};
use crate::html::{is_space, tag_len};
use crate::picture::Pictures;
use crate::platform::Platform;
use crate::sheet::{Ancestor, Element};
use crate::style::{Case, Look};
use crate::token::{Page, Paint, Target, Token, Word};
use crate::value::{Viewport, starts};

const MAX_TITLE: usize = 63;
const MAX_SCRIPT: usize = 256 << 10;
pub const MAX_TAG: usize = 11;

pub struct Open {
    pub tag: Text<MAX_TAG>,
    pub classes: Vec<u8>,
    pub depth: usize,
    pub saved: Current,
    pub look: Option<Look>,
    pub is_hidden: bool,
    pub has_border: bool,
    pub has_flex: bool,
    pub has_frame: bool,
    pub has_background: bool,
    pub padding_bottom: i32,
    pub margin_bottom: i32,
}

impl Ancestor for Open {
    fn tag(&self) -> &[u8] {
        &self.tag
    }

    fn classes(&self) -> &[u8] {
        &self.classes
    }
}

#[derive(Clone, Copy)]
pub struct Current {
    pub paint: Paint,
    pub case: Option<Case>,
    pub keeps_spaces: bool,
    pub look: Look,
}

pub struct List {
    pub is_ordered: bool,
    pub numbering: u8,
    pub count: i32,
    pub mark: Option<u8>,
}

struct Clickable {
    tag: Text<MAX_TAG>,
    depth: usize,
    link: Option<usize>,
    look: Look,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Raw {
    Script,
    Style,
    TextArea,
    Select,
}

impl Raw {
    fn name(self) -> &'static [u8] {
        match self {
            Self::Script => b"script",
            Self::Style => b"style",
            Self::TextArea => b"textarea",
            Self::Select => b"select",
        }
    }
}

struct RawElement {
    kind: Raw,
    start: usize,
    id: Vec<u8>,
    name: Vec<u8>,
}

#[derive(Default)]
struct Details {
    count: usize,
    depth: usize,
    hidden_from: Option<usize>,
    current: usize,
    summary: Option<(Option<usize>, Look)>,
}

pub struct Settings<'a> {
    pub viewport: Viewport,
    pub is_reader: bool,
    pub is_loading: bool,
    pub open_details: &'a mut Vec<Option<bool>>,
}

pub struct Parser<'a, P> {
    pub body: &'a [u8],
    pub page: Page,
    pub form: &'a mut Form,
    pub pictures: &'a mut Pictures,
    pub platform: &'a mut P,
    pub settings: Settings<'a>,
    pub now: Current,
    pub link: Option<usize>,
    pub link_depth: usize,
    pub open: Vec<Open>,
    pub lists: Vec<List>,
    pub hidden: usize,
    pub margin: i32,
    pub cells: usize,
    pub action: Vec<u8>,
    clickable: Option<Clickable>,
    word: Option<usize>,
    details: Details,
    raw: Option<RawElement>,
    is_in_svg: bool,
    is_in_title: bool,
    is_in_head: bool,
    is_in_pre: bool,
    title_space: bool,
    region: Option<Range<usize>>,
}

pub struct Tag<'a> {
    pub name: Text<MAX_TAG>,
    pub is_closing: bool,
    pub attributes: &'a [u8],
    pub at: usize,
}

impl<'a> Tag<'a> {
    pub fn is(&self, name: &[u8]) -> bool {
        *self.name == *name
    }

    pub fn attribute(&self, name: &[u8]) -> Option<&'a [u8]> {
        find(self.attributes, name)
    }

    pub fn filled(&self, name: &[u8]) -> Option<&'a [u8]> {
        self.attribute(name).filter(|value| !value.is_empty())
    }

    pub fn element(&self) -> Element<'_> {
        Element { tag: &self.name, attributes: self.attributes }
    }
}

impl<'a, P: Platform> Parser<'a, P> {
    pub fn new(
        body: &'a [u8],
        form: &'a mut Form,
        pictures: &'a mut Pictures,
        platform: &'a mut P,
        settings: Settings<'a>,
    ) -> Self {
        form.areas.clear();
        form.choices.clear();
        pictures.start();
        let region = if settings.is_reader { reader::main_region(body) } else { None };
        Self {
            body,
            page: Page::default(),
            form,
            pictures,
            platform,
            settings,
            now: Current { paint: Paint::default(), case: None, keeps_spaces: false, look: Look::Normal },
            link: None,
            link_depth: 0,
            open: Vec::new(),
            lists: Vec::new(),
            hidden: 0,
            margin: 0,
            cells: 0,
            action: Vec::new(),
            clickable: None,
            word: None,
            details: Details::default(),
            raw: None,
            is_in_svg: false,
            is_in_title: false,
            is_in_head: false,
            is_in_pre: false,
            title_space: false,
            region,
        }
    }

    pub fn push(&mut self, token: Token) {
        self.page.push(token);
    }

    fn add_word(&mut self, start: usize, look: Look, link: Option<usize>) {
        let len = self.page.text.len() - start;
        if len > 0 && self.hidden == 0 {
            self.push(Token::Word(Word { start, len, link, look, paint: self.now.paint }));
        }
    }

    pub fn literal(&mut self, text: &[u8], look: Look, link: Option<usize>) {
        let start = self.page.text.len();
        self.page.add_text(text);
        self.add_word(start, look, link);
    }

    pub fn link_or_plain(&mut self, text: &[u8], target: Option<Target>) {
        match target.and_then(|target| self.page.add_link(target)) {
            Some(link) => self.literal(text, Look::Link, Some(link)),
            None => self.literal(text, Look::Emphasis, None),
        }
    }

    pub fn line_break(&mut self, is_paragraph: bool) {
        let margin = core::mem::take(&mut self.margin);
        if self.hidden > 0 {
            return;
        }
        match self.page.tokens.last_mut() {
            Some(Token::Word(_) | Token::BorderClose { .. } | Token::BackgroundClose) => {
                self.push(Token::Break { is_paragraph, margin });
            }
            Some(Token::Break { is_paragraph: known, margin: known_margin }) => {
                *known |= is_paragraph;
                *known_margin = margin.max(*known_margin);
            }
            _ => {}
        }
    }

    fn end_word(&mut self) {
        if let Some(start) = self.word.take() {
            self.add_word(start, self.now.look, self.link);
        }
    }

    fn add_byte(&mut self, byte: u8) {
        self.word.get_or_insert(self.page.text.len());
        self.page.add_text(&[byte]);
    }

    fn is_outside_region(&self, at: usize) -> bool {
        self.region.as_ref().is_some_and(|region| !region.contains(&at))
    }

    fn is_folded(&self) -> bool {
        self.details.hidden_from.is_some() && self.details.summary.is_none()
    }

    pub fn parse(mut self) -> Page {
        let mut at = 0;
        while at < self.body.len() {
            at = if self.body[at] == b'<' { self.markup(at) } else { self.text(at) };
        }
        self.end_word();
        self.page
    }

    fn text(&mut self, at: usize) -> usize {
        let next = at + 1;
        if self.raw.is_some() || self.is_in_svg || self.is_folded() || self.hidden > 0 {
            return next;
        }
        let rest = &self.body[at..];
        let (byte, len) = match rest[0] {
            b'&' => entity::decode(rest).unwrap_or((b'&', 1)),
            0x80.. => {
                let (code_point, len) = entity::utf8(rest);
                (entity::ascii(code_point), len.max(1))
            }
            byte => (byte, 1),
        };
        if self.is_in_title {
            self.title_byte(byte);
        } else if !self.is_in_head && !self.is_outside_region(at) {
            self.body_byte(byte);
        }
        at + len
    }

    fn title_byte(&mut self, byte: u8) {
        let title = &mut self.page.title;
        if is_space(byte) {
            self.title_space = !title.is_empty();
            return;
        }
        if core::mem::take(&mut self.title_space) && title.len() < MAX_TITLE {
            title.push(b' ');
        }
        if title.len() < MAX_TITLE {
            title.push(byte);
        }
    }

    fn body_byte(&mut self, byte: u8) {
        let byte = match self.now.case {
            Some(Case::Upper) => byte.to_ascii_uppercase(),
            Some(Case::Lower) => byte.to_ascii_lowercase(),
            None => byte,
        };
        if self.is_in_pre || self.now.keeps_spaces {
            match byte {
                b'\r' => {}
                b'\n' => {
                    self.end_word();
                    if !self.page.tokens.is_empty() {
                        self.push(Token::Break { is_paragraph: false, margin: 0 });
                    }
                }
                b'\t' => self.add_byte(b' '),
                _ => self.add_byte(byte),
            }
        } else if is_space(byte) {
            self.end_word();
        } else {
            self.add_byte(byte);
        }
    }

    fn markup(&mut self, at: usize) -> usize {
        let rest = &self.body[at + 1..];
        if let Some(raw) = &self.raw {
            let name = raw.kind.name();
            let is_end = rest.starts_with(b"/") && starts(&rest[1..], name);
            let after = rest.get(1 + name.len());
            if !is_end || !after.is_none_or(|&byte| is_space(byte) || matches!(byte, b'>' | b'/')) {
                return at + 1;
            }
        }
        self.end_word();
        if let Some(comment) = rest.strip_prefix(b"!--") {
            let end = comment.windows(3).position(|three| three == b"-->");
            return end.map_or(self.body.len(), |end| at + 4 + end + 3);
        }
        let is_closing = rest.starts_with(b"/");
        let name_start = at + 1 + usize::from(is_closing);
        let name = self.body[name_start..].split(|byte| matches!(byte, b'>' | b' ' | b'/' | b'\t' | b'\n')).next();
        let name = Text::cut(name.unwrap_or(b"")).lowercase();
        let start = name_start + name.len();
        let len = tag_len(&self.body[start..]);
        let tag = Tag { name, is_closing, attributes: &self.body[start..start + len], at: start };
        self.element(&tag, at, start + len + 1)
    }

    fn element(&mut self, tag: &Tag, at: usize, after: usize) -> usize {
        let is_outside = self.is_outside_region(at);
        match &*tag.name {
            b"script" => self.raw_element(tag, Raw::Script, at, after),
            b"style" => self.raw_element(tag, Raw::Style, at, after),
            b"textarea" => self.raw_element(tag, Raw::TextArea, at, after),
            b"select" => self.raw_element(tag, Raw::Select, at, after),
            b"svg" => self.is_in_svg = !tag.is_closing,
            b"title" if !self.is_in_svg => self.is_in_title = !tag.is_closing,
            b"head" => self.is_in_head = !tag.is_closing,
            b"body" => {
                (self.is_in_head, self.is_in_title) = (false, false);
                self.now.paint.align = self.page.sheet.root().align.or(self.now.paint.align);
            }
            _ if is_outside => {}
            b"pre" => {
                self.is_in_pre = !tag.is_closing;
                self.line_break(true);
            }
            b"details" => self.details(tag),
            b"summary" => self.summary(tag),
            _ if self.is_in_title || self.is_in_head || self.is_in_svg || self.is_folded() => {}
            b"table" if !tag.is_closing && !crate::table::has_field(self.after(after)) => {
                return after + self.table(self.after(after));
            }
            _ => self.tag(tag),
        }
        after
    }

    fn after(&self, at: usize) -> &'a [u8] {
        &self.body[at.min(self.body.len())..]
    }

    fn raw_element(&mut self, tag: &Tag, kind: Raw, at: usize, after: usize) {
        if !tag.is_closing {
            let text = |name| tag.attribute(name).unwrap_or(b"").to_vec();
            let (id, name) = (text(b"id"), text(b"name"));
            if kind == Raw::TextArea && !id.is_empty() {
                self.form.areas.push(id.clone());
            }
            self.raw = Some(RawElement { kind, start: after, id, name });
            return;
        }
        let Some(raw) = self.raw.take() else { return };
        let content = &self.body[raw.start.min(at)..at];
        match kind {
            Raw::Script => self.add_script(content),
            Raw::Style => self.page.sheet.add(content, self.settings.viewport),
            Raw::TextArea if !raw.id.is_empty() => {
                if self.form.value(&raw.id).is_none() {
                    self.form.set(&raw.id, content.strip_prefix(b"\n").unwrap_or(content));
                }
                if !raw.name.is_empty() {
                    self.form.set_name(&raw.id, &raw.name);
                }
                self.text_area(&raw.id);
            }
            Raw::Select if !raw.id.is_empty() => self.select(&raw, content),
            Raw::TextArea | Raw::Select => {}
        }
    }

    fn add_script(&mut self, script: &[u8]) {
        let scripts = &mut self.page.scripts;
        if script.is_empty() || scripts.len() + script.len() > MAX_SCRIPT {
            return;
        }
        if !scripts.is_empty() {
            scripts.extend_from_slice(b"\n;");
        }
        scripts.extend_from_slice(script);
    }

    fn select(&mut self, raw: &RawElement, html: &[u8]) {
        let choices = options(html);
        if choices.is_empty() {
            return;
        }
        let value = self.form.value(&raw.id);
        let known = value.and_then(|value| choices.iter().position(|choice| choice.value == value));
        let chosen = known.or_else(|| choices.iter().rposition(|choice| choice.is_selected)).unwrap_or(0);
        if value.is_none() {
            self.form.set(&raw.id, &choices[chosen].value);
        }
        if !raw.name.is_empty() {
            self.form.set_name(&raw.id, &raw.name);
        }
        let label = &choices[chosen].label;
        let shown = [b"[ ", &label[..label.len().min(48)], b" v]"].concat();
        self.link_or_plain(&shown, Some(Target::Select(raw.id.clone())));
        let values = choices.into_iter().map(|choice| choice.value).collect();
        self.form.choices.push(Choices { id: raw.id.clone(), values });
    }

    fn text_area(&mut self, id: &[u8]) {
        let value = self.form.value(id).unwrap_or(b"").to_vec();
        let is_focused = self.form.is_focused(id);
        let cursor = self.form.cursor_in(&value);
        let link = self.page.add_link(Target::Field(id.to_vec()));
        self.line_break(true);
        if value.is_empty() {
            self.literal(if is_focused { b"[|         ]" } else { b"[ ......... ]" }, Look::Link, link);
            self.line_break(true);
            return;
        }
        let mut start = 0;
        for (at, line) in value.split(|&byte| byte == b'\n').enumerate() {
            if at > 0 {
                self.line_break(false);
            }
            let mut shown = line.to_vec();
            if is_focused && (start..=start + line.len()).contains(&cursor) {
                shown.insert(cursor - start, b'|');
            }
            self.literal(&shown, Look::Link, link);
            start += line.len() + 1;
        }
        self.line_break(true);
    }

    fn details(&mut self, tag: &Tag) {
        let details = &mut self.details;
        if tag.is_closing {
            if details.hidden_from == Some(details.depth) {
                details.hidden_from = None;
            }
            details.depth = details.depth.saturating_sub(1);
        } else {
            let index = details.count;
            details.count += 1;
            details.current = index;
            details.depth += 1;
            let open = &mut self.settings.open_details;
            if open.len() <= index {
                open.resize(index + 1, None);
            }
            if !*open[index].get_or_insert_with(|| has(tag.attributes, b"open")) {
                details.hidden_from.get_or_insert(details.depth);
            }
        }
        self.line_break(true);
    }

    fn summary(&mut self, tag: &Tag) {
        if tag.is_closing {
            if let Some((link, look)) = self.details.summary.take() {
                (self.link, self.now.look) = (link, look);
            }
            return;
        }
        if self.details.depth == 0 {
            return;
        }
        self.details.summary = Some((self.link, self.now.look));
        let index = self.details.current;
        if let Some(link) = self.page.add_link(Target::Details(index)) {
            self.link = Some(link);
            self.look_like(Look::Link);
            let is_open = self.settings.open_details.get(index).copied().flatten() == Some(true);
            self.literal(if is_open { b"[-] " } else { b"[+] " }, Look::Link, Some(link));
        }
    }

    pub fn look_like(&mut self, look: Look) {
        if self.now.look == Look::Normal {
            self.now.look = look;
        }
    }

    pub fn close_clickable(&mut self, tag: &Tag) {
        let Some(clickable) = self.clickable.as_mut().filter(|clickable| tag.is(&clickable.tag)) else { return };
        if !tag.is_closing {
            clickable.depth += 1;
            return;
        }
        clickable.depth -= 1;
        if clickable.depth == 0 {
            self.link = clickable.link;
            if self.now.look == Look::Link {
                self.now.look = clickable.look;
            }
            self.clickable = None;
        }
    }

    pub fn open_clickable(&mut self, tag: &Tag) {
        if self.clickable.is_some() {
            return;
        }
        let target = if let Some(code) = tag.attribute(b"onclick") {
            (!code.is_empty()).then(|| Target::Script(code.to_vec()))
        } else if tag.attribute(b"data-jsh").is_some() {
            tag.filled(b"id").map(|id| Target::Event(id.to_vec()))
        } else if tag.is(b"button") {
            let kind = tag.attribute(b"type").unwrap_or(b"");
            (!crate::value::is_any(kind, &[b"button", b"reset"])).then(|| self.submit(tag))
        } else {
            None
        };
        let Some(link) = target.and_then(|target| self.page.add_link(target)) else { return };
        self.clickable = Some(Clickable { tag: tag.name, depth: 1, link: self.link, look: self.now.look });
        self.link = Some(link);
        self.look_like(Look::Link);
    }

    pub fn submit(&self, tag: &Tag) -> Target {
        Target::Submit { form: enclosing_form(self.body, tag.at), action: self.action.clone() }
    }
}
