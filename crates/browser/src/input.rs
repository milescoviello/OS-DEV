use alloc::vec::Vec;

use crate::address;
use crate::browser::{BAR, Browser, Mode};
use crate::form::{MAX_VALUE, enclosing_form, url_encode};
use crate::home::{BOOKMARKS, MAX_BOOKMARKS};
use crate::platform::Platform;
use crate::token::{Target, Token};
use crate::value::{contains, is};

const MAX_ZOOM: i32 = 4;
const MAX_QUERY: usize = 39;
pub const LINE: i32 = 40;
const END: i32 = 1 << 24;
const SAVED_PAGE: &[u8] = b"PAGE.TXT";

const HOME_KEY: u8 = 0x01;
const DELETE: u8 = 0x04;
const END_KEY: u8 = 0x05;
const BACKSPACE: u8 = 0x08;
const UP: u8 = 0x11;
const DOWN: u8 = 0x12;
const LEFT: u8 = 0x13;
const RIGHT: u8 = 0x14;
const PAGE_UP: u8 = 0x15;
const PAGE_DOWN: u8 = 0x16;
const ESCAPE: u8 = 0x1B;
const ERASE: u8 = 0x7F;
const FIND: u8 = 0x86;
const HELP: u8 = 0x88;
const ADDRESS: u8 = 0x8C;
const RELOAD: u8 = 0x92;

fn edit(text: &mut Vec<u8>, cursor: &mut usize, key: u8, most: usize) -> bool {
    *cursor = (*cursor).min(text.len());
    match key {
        DELETE if *cursor < text.len() => {
            text.remove(*cursor);
        }
        BACKSPACE | ERASE if *cursor > 0 => {
            *cursor -= 1;
            text.remove(*cursor);
        }
        b'\n' | b' '..=b'~' if text.len() < most => {
            text.insert(*cursor, key);
            *cursor += 1;
        }
        _ => return false,
    }
    true
}

fn move_cursor(len: usize, cursor: &mut usize, key: u8) -> bool {
    *cursor = match key {
        LEFT => cursor.saturating_sub(1),
        RIGHT => (*cursor + 1).min(len),
        HOME_KEY => 0,
        END_KEY => len,
        _ => return false,
    };
    true
}

impl<P: Platform> Browser<P> {
    pub fn click(&mut self, x: i32, y: i32) {
        if y < BAR {
            match x {
                6..24 => self.go_back(),
                26..44 => self.go_forward(),
                _ => self.mode = Mode::Address { cursor: self.document().url.len(), is_fresh: true },
            }
            return;
        }
        if matches!(self.mode, Mode::Address { .. }) {
            self.mode = Mode::Browsing;
        }
        if let Some(link) = self.link_at(x, y) {
            self.follow(link);
        }
    }

    pub(crate) fn link_at(&mut self, x: i32, y: i32) -> Option<usize> {
        let areas = &self.document().positions.areas;
        let is_hit = |area: &&crate::document::LinkArea| {
            (area.x..area.x + area.width).contains(&x) && (area.y..area.y + area.height).contains(&y)
        };
        areas.iter().find(is_hit).map(|area| area.link)
    }

    fn follow(&mut self, link: usize) {
        let Some(target) = self.document().page.links.get(link).cloned() else { return };
        match target {
            Target::Address(address) => self.follow_address(&address),
            Target::Script(code) => self.run_code(&code),
            Target::Event(id) => {
                self.fire(&id, b"click");
            }
            Target::Field(id) => {
                let document = self.document();
                if document.form.value(&id).is_none() {
                    document.form.set(&id, b"");
                }
                document.form.cursor = document.form.value(&id).map_or(0, <[u8]>::len);
                document.form.focused = Some(id);
                document.parse();
                self.say(b"type into the field, Enter when done");
            }
            Target::Details(index) => {
                let document = self.document();
                if let Some(is_open) = document.open_details.get_mut(index) {
                    *is_open = Some(*is_open != Some(true));
                }
                document.parse();
            }
            Target::Check(id) => self.toggle(&id),
            Target::Select(id) => self.choose_next(&id),
            Target::Submit { form, action } => self.submit(form, &action),
        }
    }

    fn form_of(&mut self, id: &[u8]) -> Option<Option<usize>> {
        let html = self.document().body();
        let start = crate::dom::locate(html, js::Element::Named(id))?;
        Some(enclosing_form(html, start))
    }

    fn attribute_of(&mut self, id: &[u8], name: &[u8]) -> Option<Vec<u8>> {
        let html = self.document().body();
        let attributes = crate::dom::attributes_at(html, crate::dom::locate(html, js::Element::Named(id))?)?;
        Some(html[crate::dom::attribute_value(html, attributes, name)?].to_vec())
    }

    fn toggle(&mut self, id: &[u8]) {
        let is_on = !self.document().form.is_on(id);
        self.document().form.set(id, if is_on { b"on" } else { b"" });
        let is_radio = self.attribute_of(id, b"type").is_some_and(|kind| is(&kind, b"radio"));
        let group = self.attribute_of(id, b"name").filter(|name| is_on && is_radio && !name.is_empty());
        if let Some(group) = group {
            let form = self.form_of(id);
            let fields = self.document().form.fields.iter().filter(|field| field.id != id && field.name == group);
            let others: Vec<Vec<u8>> = fields.map(|field| field.id.clone()).collect();
            for other in others {
                if self.form_of(&other) == form {
                    self.document().form.set(&other, b"");
                }
            }
        }
        self.fire_field(id, b"change");
    }

    fn choose_next(&mut self, id: &[u8]) {
        let form = &mut self.document().form;
        let Some(choices) = form.choices.iter().find(|choices| choices.id == id) else { return };
        let known = form.value(id).and_then(|value| choices.values.iter().position(|known| known == value));
        let next = known.map_or(0, |known| (known + 1) % choices.values.len());
        let value = choices.values[next].clone();
        form.set(id, &value);
        self.fire_field(id, b"change");
    }

    fn submit(&mut self, form: Option<usize>, action: &[u8]) {
        let mut url = if action.is_empty() {
            self.document().url.split(|&byte| byte == b'?').next().unwrap_or(b"").to_vec()
        } else {
            action.to_vec()
        };
        let fields = self.document().form.fields.iter().filter(|field| !field.name.is_empty());
        let named: Vec<_> = fields.map(|field| (field.id.clone(), field.name.clone(), field.value.clone())).collect();
        let mut separator = b'?';
        for (id, name, value) in named {
            if self.form_of(&id) == Some(form) {
                url.push(separator);
                separator = b'&';
                url_encode(&name, &mut url);
                url.push(b'=');
                url_encode(&value, &mut url);
            }
        }
        self.document().form.focused = None;
        self.follow_address(&url);
    }

    pub fn key(&mut self, key: u8) {
        if self.mode == Mode::Help {
            self.mode = Mode::Browsing;
            return;
        }
        if let Some(id) = self.document().form.focused.clone() {
            return self.field_key(&id, key);
        }
        match self.mode {
            Mode::Address { cursor, is_fresh } => self.address_key(key, cursor, is_fresh),
            Mode::Finding => self.find_key(key),
            Mode::Browsing | Mode::Help => self.page_key(key),
        }
        self.scroll = self.scroll.max(0);
    }

    fn field_key(&mut self, id: &[u8], key: u8) {
        let form = &mut self.document().form;
        let is_enter = matches!(key, b'\n' | b'\r');
        if key == ESCAPE || is_enter && !form.is_area(id) {
            return self.leave_field(id, is_enter);
        }
        let mut value = form.value(id).unwrap_or(b"").to_vec();
        let mut cursor = form.cursor.min(value.len());
        if move_cursor(value.len(), &mut cursor, key) {
            form.cursor = cursor;
            return self.document().parse();
        }
        if edit(&mut value, &mut cursor, if is_enter { b'\n' } else { key }, MAX_VALUE) {
            form.cursor = cursor;
            form.set(id, &value);
            self.fire_field(id, b"input");
        }
    }

    fn leave_field(&mut self, id: &[u8], is_done: bool) {
        let form = self.form_of(id).flatten();
        self.document().form.focused = None;
        if is_done {
            let mut links = self.document().page.links.iter();
            let submits = |link: &Target| matches!(link, Target::Submit { form: known, .. } if *known == form);
            if let Some(link) = links.position(submits) {
                return self.follow(link);
            }
        }
        self.say(b"");
        self.fire_field(id, b"change");
    }

    fn address_key(&mut self, key: u8, mut cursor: usize, is_fresh: bool) {
        match key {
            b'\n' | b'\r' => {
                self.mode = Mode::Browsing;
                let url = address::from_typed(&self.document().url);
                return self.go(&url);
            }
            ESCAPE => {
                self.mode = Mode::Browsing;
                return;
            }
            _ => {}
        }
        let url = &mut self.document().url;
        if is_fresh && matches!(key, b' '..=b'~') {
            url.clear();
        }
        if move_cursor(url.len(), &mut cursor, key) || edit(url, &mut cursor, key, MAX_VALUE) {
            self.mode = Mode::Address { cursor, is_fresh: false };
        }
    }

    fn find_key(&mut self, key: u8) {
        let found = self.document().found;
        match key {
            b'\n' | b'\r' | DOWN => return self.find(found.map_or(0, |found| found + 1), true),
            UP => return self.find(found.map_or(0, |found| found.wrapping_sub(1)), false),
            ESCAPE => {
                self.mode = Mode::Browsing;
                self.document().found = None;
                return self.say(b"");
            }
            BACKSPACE | ERASE => {
                self.query.pop();
            }
            b' '..=b'~' if self.query.len() < MAX_QUERY => self.query.push(key),
            _ => {}
        }
        let prompt = [b"find: ", self.query.as_slice()].concat();
        self.say(&prompt);
    }

    fn find(&mut self, start: usize, forward: bool) {
        if self.query.is_empty() {
            return self.say(b"find: type text");
        }
        let query = self.query.clone();
        let page = &self.document().page;
        let count = page.tokens.len();
        let start = if start == usize::MAX { count.saturating_sub(1) } else { start };
        let mut order = (0..count).map(|step| (start + if forward { step } else { count - step }) % count);
        let is_match = |&at: &usize| matches!(&page.tokens[at], Token::Word(word) if contains(page.word(word), &query));
        let found = order.find(is_match);
        self.document().found = found;
        let Some(found) = found else {
            return self.say(if count == 0 { b"no text" } else { b"not found" });
        };
        let position = self.document().positions.tokens.get(found).copied().unwrap_or(0);
        self.scroll = (position - 30).max(0);
        let status = [b"found: ", query.as_slice()].concat();
        self.say(&status);
    }

    fn select_link(&mut self, forward: bool) {
        let document = self.document();
        let count = document.page.links.len();
        if count == 0 {
            return self.say(b"no links");
        }
        let link = match (document.selected, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(link), true) => (link + 1) % count,
            (Some(link), false) => (link + count - 1) % count,
        };
        document.selected = Some(link);
        let status = document.page.links[link].describe();
        let position = document.positions.links.get(link).copied().flatten();
        if let Some(position) = position {
            self.scroll = (position - 20).max(0);
        }
        self.say(&status);
    }

    fn set_zoom(&mut self, zoom: i32, status: &[u8]) {
        self.zoom = zoom.clamp(1, MAX_ZOOM);
        self.say(status);
    }

    fn page_key(&mut self, key: u8) {
        let page = if self.view_height > 0 { self.view_height * 3 / 4 } else { 200 };
        match key {
            BACKSPACE | ERASE | b'<' => self.go_back(),
            b'>' => self.go_forward(),
            b' ' | b'f' | PAGE_DOWN => self.scroll += page,
            b'b' | PAGE_UP => self.scroll -= page,
            b'j' | DOWN => self.scroll += LINE,
            b'k' | UP => self.scroll -= LINE,
            b'g' => self.scroll = 0,
            b'G' => self.scroll = END,
            b'+' | b'=' => self.set_zoom(self.zoom + 1, b"zoom in"),
            b'-' | b'_' => self.set_zoom(self.zoom - 1, if self.zoom > 2 { b"zoom out" } else { b"1x" }),
            b'0' => self.set_zoom(1, b"1x"),
            b'h' => self.go(b"home"),
            b'r' | RELOAD => self.reload(),
            b's' => self.save(),
            b'u' => self.toggle_source(),
            b'm' => self.toggle_reader(),
            b'i' => self.show_certificate(),
            b'a' => self.bookmark(),
            b'/' | b'e' | ADDRESS => self.mode = Mode::Address { cursor: 0, is_fresh: true },
            b'\\' | FIND => {
                self.mode = Mode::Finding;
                self.query.clear();
                self.document().found = None;
                self.say(b"find: ");
            }
            b'?' | HELP => self.mode = Mode::Help,
            b'\t' | b'n' => self.select_link(true),
            b'p' => self.select_link(false),
            b'\n' | b'\r' => {
                if let Some(link) = self.document().selected {
                    self.follow(link);
                }
            }
            _ => {}
        }
    }

    fn toggle_source(&mut self) {
        let document = self.document();
        if document.movie.is_some() {
            return;
        }
        document.shows_source = !document.shows_source;
        let status: &[u8] = if document.shows_source { b"source" } else { b"" };
        self.scroll = 0;
        self.say(status);
    }

    fn toggle_reader(&mut self) {
        let document = self.document();
        document.is_reader = !document.is_reader;
        let status: &[u8] = if document.is_reader { b"reader on" } else { b"reader off" };
        if document.movie.is_none() && !document.body.is_empty() {
            document.parse();
            self.scroll = 0;
        }
        self.say(status);
    }

    fn show_certificate(&mut self) {
        let Some(certificate) = &self.certificate else { return self.say(b"not HTTPS") };
        let name: &[u8] = if certificate.name.is_empty() { b"?" } else { &certificate.name };
        let trust: &[u8] = if certificate.is_trusted { b" trusted" } else { b" NOT TRUSTED" };
        let expiry = &certificate.expiry[..certificate.expiry.len().min(6)];
        let status = [&name[..name.len().min(18)], b" exp", expiry, trust].concat();
        self.say(&status);
    }

    fn save(&mut self) {
        let page = &self.document().page;
        if page.tokens.is_empty() {
            return self.say(b"nothing to save");
        }
        let mut text = Vec::new();
        for token in &page.tokens {
            match token {
                Token::Word(word) => {
                    text.extend_from_slice(page.word(word));
                    text.push(b' ');
                }
                Token::Break { is_paragraph: true, .. } => text.extend_from_slice(b"\n\n"),
                Token::Break { .. } | Token::Picture(_) => text.push(b'\n'),
                Token::Rule => text.extend_from_slice(b"\n----\n"),
                _ => {}
            }
        }
        let is_saved = self.document().platform.write_file(SAVED_PAGE, &text);
        self.say(if is_saved { b"saved PAGE.TXT" } else { b"save failed" });
    }

    fn bookmark(&mut self) {
        let url = self.current.clone();
        if !address::is_absolute(&url) {
            return self.say(b"not bookmarkable");
        }
        let platform = &mut self.document().platform;
        let mut known = platform.read_file(BOOKMARKS, MAX_BOOKMARKS).unwrap_or_default();
        if known.split(|byte| matches!(byte, b'\n' | b'\r')).any(|line| line == url) {
            return self.say(b"already saved");
        }
        if !known.is_empty() && !known.ends_with(b"\n") {
            known.push(b'\n');
        }
        known.extend(url);
        known.push(b'\n');
        let is_saved = platform.write_file(BOOKMARKS, &known);
        self.say(if is_saved { b"bookmarked" } else { b"bookmark failed" });
    }
}
