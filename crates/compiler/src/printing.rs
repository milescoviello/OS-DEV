use alloc::vec::Vec;

fn add_number(out: &mut Vec<u8>, value: u64, radix: u64) {
    if value >= radix {
        add_number(out, value / radix, radix);
    }
    out.push(b"0123456789abcdef"[(value % radix) as usize]);
}

/// Every argument has the size of an int, so the letters for shorter and longer ones mean nothing.
pub fn print<E>(
    format: &[u8],
    mut arguments: impl Iterator<Item = i64>,
    text_at: impl Fn(i64) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, E> {
    let mut out = Vec::new();
    let mut rest = format.iter().copied().peekable();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        while rest.next_if(u8::is_ascii_digit).is_some() {}
        let mut longest = None;
        if rest.next_if_eq(&b'.').is_some() {
            let mut digits = 0_usize;
            while let Some(digit) = rest.next_if(u8::is_ascii_digit) {
                digits = digits.saturating_mul(10).saturating_add((digit - b'0').into());
            }
            longest = Some(digits);
        }
        while rest.next_if_eq(&b'l').is_some() {}
        let mut argument = || arguments.next().unwrap_or(0);
        match rest.next() {
            Some(b'd' | b'i') => {
                let value = argument();
                out.extend((value < 0).then_some(b'-'));
                add_number(&mut out, value.unsigned_abs(), 10);
            }
            Some(b'u') => add_number(&mut out, argument().cast_unsigned(), 10),
            Some(b'x') => add_number(&mut out, argument().cast_unsigned(), 16),
            Some(b'c') => out.push(argument() as u8),
            Some(b's') => {
                let text = text_at(argument())?;
                out.extend(text.iter().take(longest.unwrap_or(usize::MAX)));
            }
            Some(b'%') => out.push(b'%'),
            Some(other) => out.extend([b'%', other]),
            None => out.push(b'%'),
        }
    }
    Ok(out)
}
