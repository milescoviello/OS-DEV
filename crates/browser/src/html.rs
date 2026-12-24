use crate::value::starts;

pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

pub fn trim(text: &[u8]) -> &[u8] {
    let is_text = |byte: &u8| !matches!(byte, b' ' | b'\n' | b'\t');
    let end = text.iter().rposition(is_text).map_or(0, |last| last + 1);
    &text[text[..end].iter().position(is_text).unwrap_or(end)..end]
}

pub fn is_tag_at(html: &[u8], at: usize, name: &[u8]) -> bool {
    let Some(rest) = html[at..].strip_prefix(b"<") else { return false };
    starts(rest, name) && rest.get(name.len()).is_none_or(|&byte| is_space(byte) || matches!(byte, b'>' | b'/'))
}

pub fn tag_len(attributes: &[u8]) -> usize {
    let mut quote = None;
    let end = attributes.iter().position(|&byte| {
        match quote {
            Some(open) if open == byte => quote = None,
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None => return byte == b'>',
            Some(_) => {}
        }
        false
    });
    end.unwrap_or(attributes.len())
}

pub fn is_void(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"input"
            | b"img"
            | b"br"
            | b"hr"
            | b"meta"
            | b"link"
            | b"area"
            | b"col"
            | b"base"
            | b"wbr"
            | b"embed"
            | b"source"
    )
}

pub fn heading(tag: &[u8]) -> Option<u8> {
    if let [b'h', level @ b'1'..=b'6'] = tag { Some(level - b'0') } else { None }
}

pub fn is_block(tag: &[u8]) -> bool {
    heading(tag).is_some()
        || matches!(
            tag,
            b"div"
                | b"p"
                | b"section"
                | b"article"
                | b"header"
                | b"footer"
                | b"nav"
                | b"main"
                | b"aside"
                | b"blockquote"
                | b"ul"
                | b"ol"
                | b"li"
                | b"dl"
                | b"dd"
                | b"dt"
                | b"table"
                | b"tr"
                | b"td"
                | b"th"
                | b"figure"
                | b"form"
                | b"fieldset"
                | b"pre"
                | b"address"
                | b"details"
                | b"summary"
                | b"figcaption"
        )
}
