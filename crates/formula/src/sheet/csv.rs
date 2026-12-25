use alloc::vec::Vec;

use super::display::text_of;
use super::{COLUMNS, Fault, Place, ROWS, Sheet, Value};

fn put_field(text: &[u8], out: &mut Vec<u8>) {
    if !text.iter().any(|byte| b",\"\n\r".contains(byte)) {
        return out.extend_from_slice(text);
    }
    out.push(b'"');
    for &byte in text {
        if byte == b'"' {
            out.push(b'"');
        }
        out.push(byte);
    }
    out.push(b'"');
}

fn quoted<'a>(mut rest: &'a [u8], field: &mut Vec<u8>) -> &'a [u8] {
    loop {
        rest = match rest {
            [b'"', b'"', rest @ ..] => {
                field.push(b'"');
                rest
            }
            [b'"', rest @ ..] => return rest,
            [byte, rest @ ..] => {
                field.push(*byte);
                rest
            }
            [] => return rest,
        };
    }
}

fn take_field<'a>(text: &'a [u8], field: &mut Vec<u8>) -> (bool, &'a [u8]) {
    let is_quoted = text.first() == Some(&b'"');
    let text = if is_quoted { quoted(&text[1..], field) } else { text };
    let len = text.iter().take_while(|byte| !b",\n\r".contains(byte)).count();
    let (plain, rest) = text.split_at(len);
    if !is_quoted {
        field.extend_from_slice(plain);
    }
    match rest {
        [b',', rest @ ..] => (true, rest),
        [b'\r', b'\n', rest @ ..] | [b'\r' | b'\n', rest @ ..] => (false, rest),
        rest => (false, rest),
    }
}

impl Sheet {
    pub fn to_csv(&self) -> Vec<u8> {
        let used = || Place::all().filter(|&place| !self.text(place).is_empty());
        let rows = used().map(|place| place.row + 1).max().unwrap_or(0);
        let columns = used().map(|place| place.column + 1).max().unwrap_or(0);
        let mut out = Vec::new();
        for row in 0..rows {
            for column in 0..columns {
                if column > 0 {
                    out.push(b',');
                }
                let place = Place { row, column };
                match self.value(place) {
                    Value::Fault(Fault::Circular) => out.extend_from_slice(b"#CIRC"),
                    Value::Fault(Fault::Syntax) => out.extend_from_slice(b"#ERR"),
                    Value::Number(number) => put_field(text_of(number).as_bytes(), &mut out),
                    Value::Empty | Value::Text => put_field(self.text(place), &mut out),
                }
            }
            out.push(b'\n');
        }
        out
    }

    pub fn from_csv(mut text: &[u8]) -> Self {
        let mut sheet = Self::default();
        for row in 0..ROWS {
            let mut has_more = !text.is_empty();
            for column in 0.. {
                if !has_more {
                    break;
                }
                let mut field = Vec::new();
                (has_more, text) = take_field(text, &mut field);
                if column < COLUMNS {
                    sheet.set_text(Place { row, column }, &field);
                }
            }
        }
        sheet
    }
}
