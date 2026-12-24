use alloc::vec::Vec;

use js::{Content, Drawing, Element, Host, Message, Reply, Request};
use web::css::Selector;

use crate::document::{Document, MAX_HTML};
use crate::dom::{self, MAX_FOUND};
use crate::network;
use crate::platform::{Platform, Post};

const MAX_STORED: usize = 64;
const MAX_STORED_BYTES: usize = 4096;

fn place(at: Option<usize>) -> Option<i32> {
    at.and_then(|at| i32::try_from(at).ok())
}

fn places(found: Vec<usize>) -> Vec<i32> {
    found.into_iter().take(MAX_FOUND).filter_map(|at| i32::try_from(at).ok()).collect()
}

fn escaped(text: &[u8]) -> Vec<u8> {
    let mut html = Vec::new();
    for &byte in text {
        match byte {
            b'<' => html.extend_from_slice(b"&lt;"),
            b'>' => html.extend_from_slice(b"&gt;"),
            b'&' => html.extend_from_slice(b"&amp;"),
            _ => html.push(byte),
        }
    }
    html
}

impl<P: Platform> Document<P> {
    fn id_of(&self, element: Element) -> Option<Vec<u8>> {
        if let Element::Named(id) = element {
            return Some(id.to_vec());
        }
        let html = self.body();
        let attributes = dom::attributes_at(html, dom::locate(html, element)?)?;
        let id = dom::attribute_value(html, attributes, b"id")?;
        Some(html[id].to_vec()).filter(|id| !id.is_empty())
    }

    fn at_element<T>(&self, element: Element, find: impl FnOnce(&[u8], usize) -> Option<T>) -> Option<T> {
        find(self.body(), dom::locate(self.body(), element)?)
    }
}

impl<P: Platform> Host for Document<P> {
    fn clock(&mut self) -> [i64; 6] {
        self.platform.clock()
    }

    fn random_seed(&mut self) -> u64 {
        self.platform.random_seed()
    }

    fn write(&mut self, text: &[u8]) -> bool {
        let room = MAX_HTML - self.written.len();
        self.written.extend_from_slice(&text[..text.len().min(room)]);
        true
    }

    fn title(&mut self) -> Vec<u8> {
        self.script_title.as_ref().unwrap_or(&self.page.title).clone()
    }

    fn set_title(&mut self, title: &[u8]) {
        self.script_title = Some(title.to_vec());
    }

    fn stored(&mut self, key: &[u8]) -> Option<Vec<u8>> {
        self.stored.iter().find(|(known, _)| known == key).map(|(_, value)| value.clone())
    }

    fn store(&mut self, key: &[u8], value: &[u8]) {
        let value = value[..value.len().min(MAX_STORED_BYTES)].to_vec();
        if let Some((_, known)) = self.stored.iter_mut().find(|(known, _)| known == key) {
            *known = value;
        } else if self.stored.len() < MAX_STORED {
            self.stored.push((key.to_vec(), value));
        }
    }

    fn remove_stored(&mut self, key: &[u8]) {
        self.stored.retain(|(known, _)| known != key);
    }

    fn clear_stored(&mut self) {
        self.stored.clear();
    }

    fn content(&mut self, element: Element, kind: Content) -> Vec<u8> {
        match kind {
            Content::Value => {
                let value = self.id_of(element).and_then(|id| self.form.value(&id).map(<[u8]>::to_vec));
                value.unwrap_or_default()
            }
            Content::Checked => {
                let is_on = self.id_of(element).is_some_and(|id| self.form.is_on(&id));
                if is_on { b"1".to_vec() } else { b"0".to_vec() }
            }
            Content::Text | Content::Html | Content::Removed => {
                let inner = self.at_element(element, |html, start| Some(html[dom::inner(html, start)?].to_vec()));
                inner.unwrap_or_default()
            }
        }
    }

    fn set_content(&mut self, element: Element, kind: Content, value: &[u8]) {
        match kind {
            Content::Value | Content::Checked => {
                let Some(id) = self.id_of(element) else { return };
                let is_on = !matches!(value, b"" | b"false" | b"0");
                let checked: &[u8] = if is_on { b"on" } else { b"" };
                self.form.set(&id, if kind == Content::Value { value } else { checked });
                self.parse();
            }
            Content::Removed => {
                if let Some(range) = self.at_element(element, dom::outer) {
                    self.replace(range, b"");
                }
            }
            Content::Text | Content::Html => {
                if let Some(range) = self.at_element(element, dom::inner) {
                    self.replace(range, &if kind == Content::Text { escaped(value) } else { value.to_vec() });
                }
            }
        }
    }

    fn attribute(&mut self, element: Element, name: &[u8]) -> Option<Vec<u8>> {
        self.at_element(element, |html, start| {
            let value = dom::attribute_value(html, dom::attributes_at(html, start)?, name)?;
            Some(html[value].to_vec())
        })
    }

    fn set_attribute(&mut self, element: Element, name: &[u8], value: &[u8]) {
        let Some(attributes) = self.at_element(element, dom::attributes_at) else { return };
        let value: Vec<u8> = value.iter().copied().filter(|byte| !matches!(byte, b'"' | b'\'')).collect();
        if let Some(known) = dom::attribute_value(self.body(), attributes.clone(), name) {
            return self.replace(known, &value);
        }
        let name: Vec<u8> = name.iter().copied().filter(|byte| !b"\"'= <>/".contains(byte)).collect();
        if !name.is_empty() {
            self.replace(attributes.end..attributes.end, &[b" ", name.as_slice(), b"=\"", &value, b"\""].concat());
        }
    }

    fn remove_attribute(&mut self, element: Element, name: &[u8]) {
        let range = self
            .at_element(element, |html, start| dom::attribute_with_name(html, dom::attributes_at(html, start)?, name));
        if let Some(range) = range.filter(|_| !name.is_empty()) {
            self.replace(range, b"");
        }
    }

    fn tag(&mut self, element: Element) -> Vec<u8> {
        let name = self.at_element(element, |html, start| {
            let name = &html[start + 1..];
            Some(name[..name.iter().take_while(|byte| byte.is_ascii_alphanumeric()).count()].to_ascii_uppercase())
        });
        name.unwrap_or_default()
    }

    fn query(&mut self, selector: &[u8], most: usize) -> Vec<i32> {
        let selector = Selector::parse(selector);
        selector.map_or(Vec::new(), |selector| places(dom::select(self.body(), &selector, most.min(MAX_FOUND))))
    }

    fn matches(&mut self, element: Element, selector: &[u8]) -> bool {
        let Some(selector) = Selector::parse(selector) else { return false };
        let found =
            self.at_element(element, |html, start| Some(dom::select(html, &selector, MAX_FOUND).contains(&start)));
        found == Some(true)
    }

    fn closest(&mut self, element: Element, selector: &[u8]) -> Option<i32> {
        let selector = Selector::parse(selector)?;
        place(self.at_element(element, |html, start| dom::closest(html, start, &selector)))
    }

    fn children(&mut self, element: Element) -> Vec<i32> {
        places(self.at_element(element, |html, start| Some(dom::children(html, start))).unwrap_or_default())
    }

    fn parent(&mut self, element: Element) -> Option<i32> {
        place(self.at_element(element, dom::parent))
    }

    fn sibling(&mut self, element: Element, forward: bool) -> Option<i32> {
        place(self.at_element(element, |html, start| dom::sibling(html, start, forward)))
    }

    fn draw(&mut self, canvas: &[u8], drawing: &Drawing) {
        self.pictures.draw(canvas, drawing);
    }

    fn has_network(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: Request) -> Option<Reply> {
        let url = network::resolve(&self.url, request.url);
        let is_post = request.method.is_some_and(|method| matches!(method.first(), Some(b'P' | b'p')));
        let post = is_post.then(|| Post {
            content_type: request.content_type.unwrap_or(b"application/x-www-form-urlencoded"),
            body: request.body.unwrap_or(b""),
        });
        let platform = &mut self.platform;
        let (status, body) = network::get(&mut |request| platform.request(request), &url, post, false)?;
        Some(Reply { status, body })
    }

    fn events(&mut self, url: &[u8]) -> Option<Vec<u8>> {
        let url = network::resolve(&self.url, url);
        let platform = &mut self.platform;
        let (_, body) = network::get(&mut |request| platform.request(request), &url, None, true)?;
        Some(network::first_event(&body))
    }

    fn connect(&mut self, url: &[u8]) -> Option<i32> {
        self.platform.connect(url)
    }

    fn exchange(&mut self, socket: i32, sent: &[Message]) -> Option<Vec<Message>> {
        self.platform.exchange(socket, sent)
    }
}
