use alloc::vec::Vec;

use crate::value::starts;

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Bullets,
    Numbers,
}

impl List {
    fn tag(self) -> &'static [u8] {
        if self == Self::Bullets { b"ul>" } else { b"ol>" }
    }
}

#[derive(Default)]
struct Writer {
    html: Vec<u8>,
    is_in_paragraph: bool,
    list: Option<List>,
}

fn escape(html: &mut Vec<u8>, text: &[u8]) {
    for &byte in text {
        match byte {
            b'<' => html.extend_from_slice(b"&lt;"),
            b'>' => html.extend_from_slice(b"&gt;"),
            b'&' => html.extend_from_slice(b"&amp;"),
            b'"' => html.extend_from_slice(b"&quot;"),
            _ => html.push(byte),
        }
    }
}

fn bracketed(text: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let inner = text.strip_prefix(b"[")?;
    let label = inner.split(|&byte| byte == b']').next()?;
    let address = inner[label.len()..].strip_prefix(b"](")?;
    let end = address.iter().position(|&byte| byte == b')')?;
    Some((label, &address[..end], &address[end + 1..]))
}

#[derive(Default)]
struct Spans {
    bold: bool,
    italic: bool,
    struck: bool,
}

fn toggle(html: &mut Vec<u8>, is_open: &mut bool, tag: &[u8]) {
    html.extend_from_slice(if *is_open { b"</" } else { b"<" });
    html.extend_from_slice(tag);
    *is_open = !*is_open;
}

fn inline(html: &mut Vec<u8>, text: &[u8]) {
    let mut open = Spans::default();
    let mut rest = text;
    while let Some(&first) = rest.first() {
        let before = text.len().checked_sub(rest.len() + 1).map(|at| text[at]);
        let mut used = 1;
        match first {
            b'\\' if rest.len() > 1 => {
                escape(html, &rest[1..2]);
                used = 2;
            }
            b'`' => {
                let code = rest[1..].split(|&byte| byte == b'`').next().unwrap_or(b"");
                html.extend_from_slice(b"<code>");
                escape(html, code);
                html.extend_from_slice(b"</code>");
                used = (code.len() + 2).min(rest.len());
            }
            b'!' if let Some((label, address, after)) = bracketed(&rest[1..]) => {
                html.extend_from_slice(b"<img src=\"");
                escape(html, address);
                html.extend_from_slice(b"\" alt=\"");
                escape(html, label);
                html.extend_from_slice(b"\">");
                used = rest.len() - after.len();
            }
            b'[' if let Some((label, address, after)) = bracketed(rest) => {
                link(html, address, label);
                used = rest.len() - after.len();
            }
            b'*' if rest.starts_with(b"**") => {
                toggle(html, &mut open.bold, b"b>");
                used = 2;
            }
            b'~' if rest.starts_with(b"~~") => {
                toggle(html, &mut open.struck, b"s>");
                used = 2;
            }
            b'*' => toggle(html, &mut open.italic, b"i>"),
            b'_' if before.is_some_and(|byte| byte.is_ascii_alphanumeric())
                && rest.get(1).is_some_and(u8::is_ascii_alphanumeric) =>
            {
                html.push(first);
            }
            b'_' => toggle(html, &mut open.italic, b"i>"),
            b'h' if rest.starts_with(b"http://") || rest.starts_with(b"https://") => {
                let address = rest.split(|byte| b" \t)<>\"".contains(byte)).next().unwrap_or(rest);
                link(html, address, address);
                used = address.len();
            }
            _ => escape(html, &rest[..1]),
        }
        rest = &rest[used..];
    }
    for (is_open, tag) in [(open.bold, b"</b>"), (open.italic, b"</i>"), (open.struck, b"</s>")] {
        if is_open {
            html.extend_from_slice(tag);
        }
    }
}

fn link(html: &mut Vec<u8>, address: &[u8], label: &[u8]) {
    html.extend_from_slice(b"<a href=\"");
    escape(html, address);
    html.extend_from_slice(b"\">");
    escape(html, label);
    html.extend_from_slice(b"</a>");
}

fn is_rule(line: &[u8]) -> bool {
    let Some(&mark @ (b'-' | b'*' | b'_')) = line.first() else { return false };
    line.iter().all(|&byte| byte == mark || byte == b' ') && line.iter().filter(|&&byte| byte == mark).count() >= 3
}

fn is_table_rule(line: &[u8]) -> bool {
    line.contains(&b'-') && line.iter().all(|byte| b"-:| \t\r".contains(byte))
}

fn numbered_item(line: &[u8]) -> Option<&[u8]> {
    let digits = line.iter().take_while(|byte| byte.is_ascii_digit()).count();
    line[digits..].strip_prefix(b". ").filter(|_| digits > 0)
}

impl Writer {
    fn put(&mut self, text: &[u8]) {
        self.html.extend_from_slice(text);
    }

    fn end_paragraph(&mut self) {
        if core::mem::take(&mut self.is_in_paragraph) {
            self.put(b"</p>");
        }
    }

    fn set_list(&mut self, list: Option<List>) {
        if self.list == list {
            return;
        }
        if let Some(known) = self.list {
            self.put(b"</");
            self.put(known.tag());
        }
        if let Some(list) = list {
            self.put(b"<");
            self.put(list.tag());
        }
        self.list = list;
    }

    fn end_blocks(&mut self) {
        self.end_paragraph();
        self.set_list(None);
    }

    fn item(&mut self, list: List, text: &[u8]) {
        self.end_paragraph();
        self.set_list(Some(list));
        self.put(b"<li>");
        inline(&mut self.html, text);
        self.put(b"</li>");
    }

    fn table_row(&mut self, line: &[u8], tag: &[u8]) {
        self.put(b"<tr>");
        for cell in line.split(|&byte| byte == b'|').filter(|cell| !cell.is_empty()) {
            self.put(&[b"<", tag, b">"].concat());
            let is_text = |byte: &u8| *byte != b' ';
            let start = cell.iter().position(is_text).unwrap_or(cell.len());
            let end = cell.iter().rposition(|byte| !matches!(byte, b' ' | b'\r')).map_or(start, |last| last + 1);
            inline(&mut self.html, &cell[start..end.max(start)]);
            self.put(&[b"</", tag, b">"].concat());
        }
        self.put(b"</tr>");
    }

    fn block(&mut self, line: &[u8]) {
        if is_rule(line) {
            self.end_blocks();
            return self.put(b"<hr>");
        }
        let level = line.iter().take(6).take_while(|&&byte| byte == b'#').count();
        if level > 0
            && let Some(title) = line[level..].strip_prefix(b" ")
        {
            self.end_blocks();
            let tag = [b'h', b'0' + level as u8, b'>'];
            self.put(&[b"<", tag.as_slice()].concat());
            inline(&mut self.html, title);
            return self.put(&[b"</", tag.as_slice()].concat());
        }
        if let Some(quote) = line.strip_prefix(b">") {
            self.end_blocks();
            self.put(b"<blockquote>");
            inline(&mut self.html, quote.strip_prefix(b" ").unwrap_or(quote));
            return self.put(b"</blockquote>");
        }
        if let [b'-' | b'*' | b'+', b' ', item @ ..] = line {
            return self.item(List::Bullets, item);
        }
        if let Some(item) = numbered_item(line) {
            return self.item(List::Numbers, item);
        }
        self.set_list(None);
        if self.is_in_paragraph {
            self.put(b" ");
        } else {
            self.put(b"<p>");
            self.is_in_paragraph = true;
        }
        inline(&mut self.html, line);
    }
}

pub fn from_markdown(text: &[u8]) -> Vec<u8> {
    let mut writer = Writer::default();
    let mut is_in_code = false;
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let mut lines = text.split(|&byte| byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line)).peekable();
    while let Some(line) = lines.next() {
        if line.starts_with(b"```") {
            if !is_in_code {
                writer.end_blocks();
            }
            writer.put(if is_in_code { b"</pre>" } else { b"<pre>" });
            is_in_code = !is_in_code;
            continue;
        }
        if is_in_code {
            escape(&mut writer.html, line);
            writer.put(b"\n");
            continue;
        }
        if line.iter().all(|byte| matches!(byte, b' ' | b'\t')) {
            writer.end_blocks();
            continue;
        }
        let line = &line[line.iter().take_while(|&&byte| byte == b' ').count()..];
        if line.contains(&b'|') && !is_rule(line) && lines.peek().is_some_and(|next| is_table_rule(next)) {
            writer.end_blocks();
            writer.put(b"<table>");
            writer.table_row(line, b"th");
            lines.next();
            while let Some(row) = lines.next_if(|row| row.contains(&b'|')) {
                writer.table_row(row, b"td");
            }
            writer.put(b"</table>");
            continue;
        }
        writer.block(line);
    }
    if is_in_code {
        writer.put(b"</pre>");
    }
    writer.end_blocks();
    writer.html
}

pub fn from_csv(text: &[u8]) -> Vec<u8> {
    let mut html = b"<table>".to_vec();
    let mut rest = text;
    let mut tag = b"th>";
    while !rest.is_empty() {
        html.extend_from_slice(b"<tr>");
        loop {
            html.push(b'<');
            html.extend_from_slice(tag);
            rest = csv_field(rest, &mut html);
            html.extend_from_slice(b"</");
            html.extend_from_slice(tag);
            match rest.strip_prefix(b",") {
                Some(after) => rest = after,
                None => break,
            }
        }
        html.extend_from_slice(b"</tr>");
        let end = rest.iter().position(|&byte| byte == b'\n').map_or(rest.len(), |end| end + 1);
        rest = &rest[end..];
        tag = b"td>";
    }
    html.extend_from_slice(b"</table>");
    html
}

fn csv_field<'a>(text: &'a [u8], html: &mut Vec<u8>) -> &'a [u8] {
    let Some(mut rest) = text.strip_prefix(b"\"") else {
        let len = text.iter().take_while(|byte| !b",\n\r".contains(byte)).count();
        escape(html, &text[..len]);
        return &text[len..];
    };
    while let Some(&byte) = rest.first() {
        if rest.starts_with(b"\"\"") {
            escape(html, b"\"");
            rest = &rest[2..];
        } else if byte == b'"' {
            return &rest[1..];
        } else {
            escape(html, &[byte]);
            rest = &rest[1..];
        }
    }
    rest
}

pub fn has_extension(name: &[u8], extension: &[u8]) -> bool {
    name.len() >= extension.len() && starts(&name[name.len() - extension.len()..], extension)
}
