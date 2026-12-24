use crate::text::{count, is_blank, starts_with, trim, until};

fn value<'a>(line: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    starts_with(line, name).then(|| &line[name.len()..])
}

pub fn is_chunked(headers: &[u8]) -> bool {
    let encoding = headers.split(|&byte| byte == b'\n').find_map(|line| value(line, b"transfer-encoding:"));
    encoding.is_some_and(|value| value.windows(7).any(|word| word.eq_ignore_ascii_case(b"chunked")))
}

pub fn location(response: &[u8], max: usize) -> Option<&[u8]> {
    let end = response.windows(4).position(|four| four == b"\r\n\r\n").map_or(response.len(), |at| at + 1);
    let last = end.min(response.len().saturating_sub(b"location:".len()));
    let starts = (0..last).filter(|&at| at == 0 || response[at - 1] == b'\n');
    let value = starts.filter_map(|at| value(&response[at..], b"location:")).next()?;
    let value = until(&value[count(value, is_blank)..], |byte| b"\r\n".contains(&byte));
    Some(trim(&value[..value.len().min(max)]))
}

pub fn dechunk(body: &mut [u8], limit: usize) -> usize {
    let (mut from, mut to) = (0, 0);
    while from < body.len() {
        let digits = count(&body[from..], |byte| byte.is_ascii_hexdigit());
        let size = body[from..from + digits].iter().fold(0, |size, &digit| {
            if size > limit { limit } else { size * 16 + char::from(digit).to_digit(16).unwrap_or(0) as usize }
        });
        from += digits;
        from = (from + count(&body[from..], |byte| byte != b'\n') + 1).min(body.len());
        let size = size.min(body.len() - from);
        if digits == 0 || size == 0 {
            break;
        }
        body.copy_within(from..from + size, to);
        from += size;
        to += size;
        from += count(&body[from..], |byte| b"\r\n".contains(&byte));
    }
    to
}
