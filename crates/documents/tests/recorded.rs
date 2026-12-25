#![allow(clippy::unwrap_used)]

use std::path::Path;

use documents::diff::{Kind, apply, compare, to_patch};
use documents::json::{Layout, format};

fn bytes(field: &str) -> Vec<u8> {
    testkit::hex(field.strip_prefix('x').unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold("x".to_owned(), |text, byte| format!("{text}{byte:02x}"))
}

fn formatted(text: &str, layout: Layout) -> String {
    let result = format(&bytes(text), layout);
    let error = result.error_at.map_or("ok".into(), |at| at.to_string());
    format!("{} {error}", hex(&result.text))
}

#[test]
fn documents() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/documents.txt");
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let (input, expected) = line.split_once(" = ").unwrap();
        let result = match *input.split(' ').collect::<Vec<_>>() {
            ["indented", text] => formatted(text, Layout::Indented),
            ["compact", text] => formatted(text, Layout::Compact),
            ["diff", before, after] => {
                let (before, after) = (bytes(before), bytes(after));
                let changes = compare(&before, &after);
                let mark = |kind: Kind| if kind == Kind::Same { '=' } else { char::from(kind.mark()) };
                let marks: String = changes.iter().map(|line| mark(line.kind)).collect();
                format!("{marks} {}", hex(&to_patch(&changes, [b"a", b"b"])))
            }
            ["apply", text, patch] => apply(&bytes(text), &bytes(patch)).map_or("none".into(), |text| hex(&text)),
            _ => panic!("{input}"),
        };
        assert_eq!(result, expected, "{input} differs from the C");
    }
}
