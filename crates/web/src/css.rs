mod border;
mod selector;

pub use border::{Border, border};
pub use selector::{Selector, class_count, has_class, has_classes};

use crate::text::{count, is_blank, starts_with, trim, until};

pub fn property<'a>(style: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    (0..style.len()).rev().find_map(|at| {
        let starts = at == 0 || b" ;\t\n\"'".contains(&style[at - 1]);
        if !starts || !starts_with(&style[at..], name) {
            return None;
        }
        let rest = &style[at + name.len()..];
        let value = rest[count(rest, is_blank)..].strip_prefix(b":")?;
        let value = until(value, |byte| b";}".contains(&byte));
        Some(trim(until(value, |byte| byte == b'!')))
    })
}
