use alloc::borrow::ToOwned;
use alloc::vec::Vec;

use web::attributes::{find, has};

use crate::html::is_tag_at;

const MAX_FIELDS: usize = 64;
pub const MAX_VALUE: usize = 4000;
const MAX_OPTIONS: usize = 64;

#[derive(Default)]
pub struct Field {
    pub id: Vec<u8>,
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

pub struct Choices {
    pub id: Vec<u8>,
    pub values: Vec<Vec<u8>>,
}

#[derive(Default)]
pub struct Form {
    pub fields: Vec<Field>,
    pub areas: Vec<Vec<u8>>,
    pub choices: Vec<Choices>,
    pub focused: Option<Vec<u8>>,
    pub cursor: usize,
}

impl Form {
    pub fn field(&self, id: &[u8]) -> Option<&Field> {
        self.fields.iter().find(|field| field.id == id)
    }

    pub fn value(&self, id: &[u8]) -> Option<&[u8]> {
        self.field(id).map(|field| field.value.as_slice())
    }

    pub fn is_on(&self, id: &[u8]) -> bool {
        self.value(id) == Some(b"on")
    }

    pub fn set(&mut self, id: &[u8], value: &[u8]) {
        let value = &value[..value.len().min(MAX_VALUE)];
        if let Some(field) = self.fields.iter_mut().find(|field| field.id == id) {
            value.clone_into(&mut field.value);
        } else if self.fields.len() < MAX_FIELDS && !id.is_empty() {
            self.fields.push(Field { id: id.to_vec(), name: Vec::new(), value: value.to_vec() });
        }
    }

    pub fn set_name(&mut self, id: &[u8], name: &[u8]) {
        if let Some(field) = self.fields.iter_mut().find(|field| field.id == id) {
            name.clone_into(&mut field.name);
        }
    }

    pub fn is_focused(&self, id: &[u8]) -> bool {
        self.focused.as_deref() == Some(id)
    }

    pub fn is_area(&self, id: &[u8]) -> bool {
        self.areas.iter().any(|area| area == id)
    }

    pub fn cursor_in(&self, value: &[u8]) -> usize {
        self.cursor.min(value.len())
    }
}

pub struct Choice {
    pub value: Vec<u8>,
    pub label: Vec<u8>,
    pub is_selected: bool,
}

pub fn options(html: &[u8]) -> Vec<Choice> {
    let mut choices = Vec::new();
    let mut at = 0;
    while choices.len() < MAX_OPTIONS
        && let Some(start) = (at..html.len()).find(|&at| is_tag_at(html, at, b"option"))
    {
        let attributes = &html[start + b"<option".len()..];
        let len = crate::html::tag_len(attributes);
        let attributes = &attributes[..len];
        let label_start = (start + b"<option".len() + len + 1).min(html.len());
        let label = html[label_start..].split(|&byte| byte == b'<').next().unwrap_or(b"");
        at = label_start + label.len();
        let label = crate::html::trim(label).to_vec();
        let value = find(attributes, b"value").filter(|value| !value.is_empty()).unwrap_or(&label).to_vec();
        choices.push(Choice { value, label, is_selected: has(attributes, b"selected") });
    }
    choices
}

pub fn enclosing_form(html: &[u8], position: usize) -> Option<usize> {
    let mut form = None;
    for at in (0..position.min(html.len())).filter(|&at| html[at] == b'<') {
        if is_tag_at(html, at, b"form") {
            form = Some(at);
        } else if crate::value::starts(&html[at..], b"</form") {
            form = None;
        }
    }
    form
}

pub fn url_encode(text: &[u8], into: &mut Vec<u8>) {
    for &byte in text {
        match byte {
            b' ' => into.push(b'+'),
            _ if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) => into.push(byte),
            _ => into.extend(alloc::format!("%{byte:02X}").into_bytes()),
        }
    }
}
