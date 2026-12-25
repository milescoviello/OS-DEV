const SCHEMES: [&[u8]; 2] = [b"http://", b"https://"];
const FILE: &[u8] = b"file:";
const MAX_BASE_HOST: usize = 95;

fn skip_scheme(url: &[u8]) -> usize {
    SCHEMES.iter().find(|scheme| url.starts_with(scheme)).map_or(0, |scheme| scheme.len())
}

fn find(bytes: &[u8], stops: &[u8]) -> usize {
    bytes.iter().position(|byte| stops.contains(byte)).unwrap_or(bytes.len())
}

pub fn split(url: &[u8], max_host: usize) -> (&[u8], Option<&[u8]>) {
    let rest = &url[skip_scheme(url)..];
    let end = find(rest, b"/").min(max_host);
    (&rest[..end], rest[end..].starts_with(b"/").then_some(&rest[end..]))
}

pub fn host_port(authority: &[u8], max_host: usize, default: i32) -> (&[u8], i32) {
    let end = find(authority, b":").min(max_host);
    let port = authority[end..].strip_prefix(b":").and_then(parse_port);
    (&authority[..end], port.map_or(default, i32::from))
}

fn parse_port(digits: &[u8]) -> Option<u16> {
    let mut port = 0u16;
    for digit in digits {
        port = port.checked_mul(10)?.checked_add(char::from(*digit).to_digit(10)? as u16)?;
    }
    (port != 0).then_some(port)
}

pub fn request_path(path: &[u8]) -> &[u8] {
    &path[..find(path, b"#")]
}

struct Output<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

impl Output<'_> {
    fn push(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(self.bytes.len() - self.len);
        self.bytes[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
    }

    /// The result is a C string, so it ends at the first zero byte the page put into it.
    fn finish(self) -> usize {
        let text = &mut self.bytes[..self.len];
        let len = find(text, b"\0");
        let is_file = has_prefix(&text[..len], FILE);
        let start = if is_file { FILE.len() } else { skip_scheme(&text[..len]) };
        let to_path = find(&text[start..len], b"/");
        if is_file && to_path > 0 {
            return len;
        }
        start + to_path + remove_dot_segments(&mut text[start + to_path..len])
    }
}

fn remove_dot_segments(path: &mut [u8]) -> usize {
    if path.is_empty() {
        return 0;
    }
    let end = find(path, b"?#");
    let (mut read, mut write) = (1, 1);
    while read < end {
        let segment = find(&path[read..end], b"/");
        let next = (read + segment + 1).min(end);
        match &path[read..read + segment] {
            b"." => {}
            b".." => write = path[..write - 1].iter().rposition(|&byte| byte == b'/').unwrap_or(0) + 1,
            _ => {
                path.copy_within(read..next, write);
                write += next - read;
            }
        }
        read = next;
    }
    path.copy_within(end.., write);
    write + path.len() - end
}

fn has_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

pub fn resolve(base: &[u8], reference: &[u8], out: &mut [u8]) -> Option<usize> {
    if reference.is_empty() || out.is_empty() || has_prefix(reference, FILE) || has_prefix(reference, b"data:") {
        return None;
    }
    let mut out = Output { bytes: out, len: 0 };
    if SCHEMES.iter().any(|scheme| has_prefix(reference, scheme)) {
        if reference.len() > out.bytes.len() {
            return None;
        }
        out.push(reference);
        return Some(out.finish());
    }
    let is_file = has_prefix(base, FILE);
    let rest = &base[if is_file { FILE.len() } else { skip_scheme(base) }..];
    let (host, path) = rest.split_at(if is_file { 0 } else { find(rest, b"/").min(MAX_BASE_HOST) });
    let path = &path[..find(path, b"?#")];
    out.push(match base {
        _ if is_file && !reference.starts_with(b"//") => FILE,
        _ if base.starts_with(b"https://") => b"https://",
        _ => b"http://",
    });
    match reference {
        [b'/', b'/', authority @ ..] => out.push(authority),
        [b'/', ..] => {
            out.push(host);
            out.push(reference);
        }
        [b'?', ..] => {
            out.push(host);
            out.push(if rest.len() == host.len() { b"/" } else { path });
            out.push(reference);
        }
        _ => {
            let directory = path.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1);
            out.push(host);
            if !is_file && !path[..directory].starts_with(b"/") {
                out.push(b"/");
            }
            out.push(&path[..directory]);
            out.push(reference);
        }
    }
    Some(out.finish())
}
