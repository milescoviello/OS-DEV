use core::ffi::{CStr, VaList, c_char, c_int, c_long, c_uint, c_ulong};

const MOST_DIGITS: usize = 20;
const POINTER_DIGITS: usize = 16;

struct Number {
    width: usize,
    padding: u8,
}

impl Number {
    fn put(&self, mut value: u64, base: u64, digits: &[u8; 16], put: &mut impl FnMut(u8)) {
        let mut text = [0; MOST_DIGITS];
        let mut start = MOST_DIGITS;
        loop {
            start -= 1;
            text[start] = digits[(value % base) as usize];
            value /= base;
            if value == 0 {
                break;
            }
        }
        (MOST_DIGITS - start..self.width).for_each(|_| put(self.padding));
        text[start..].iter().copied().for_each(put);
    }
}

/// # Safety
/// `arguments` holds what `format` names, and each `%s` a C string or null.
pub unsafe fn format(format: &[u8], arguments: &mut VaList, put: &mut impl FnMut(u8)) {
    const LOWER: &[u8; 16] = b"0123456789abcdef";
    const UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let mut rest = format;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'%' {
            put(byte);
            continue;
        }
        let padding = if let [b'0', after @ ..] = rest {
            rest = after;
            b'0'
        } else {
            b' '
        };
        let mut width = 0usize;
        while let [digit @ b'0'..=b'9', after @ ..] = rest {
            width = width.wrapping_mul(10).wrapping_add(usize::from(digit - b'0'));
            rest = after;
        }
        let number = Number { width, padding };
        let is_long = matches!(rest, [b'l' | b'z', ..]);
        rest = match rest {
            [b'l', b'l', after @ ..] | [b'l' | b'z', after @ ..] => after,
            _ => rest,
        };
        let Some((&conversion, after)) = rest.split_first() else { return put(b'%') };
        rest = after;
        // SAFETY: the caller passed the argument that this conversion names.
        unsafe {
            match conversion {
                b's' => {
                    let text = arguments.next_arg::<*const c_char>();
                    let text = if text.is_null() { c"(null)" } else { CStr::from_ptr(text) };
                    text.to_bytes().iter().copied().for_each(&mut *put);
                }
                b'c' => put(arguments.next_arg::<c_int>() as u8),
                b'd' | b'i' => {
                    let value =
                        if is_long { arguments.next_arg::<c_long>() } else { arguments.next_arg::<c_int>().into() };
                    if value < 0 {
                        put(b'-');
                    }
                    number.put(value.unsigned_abs(), 10, LOWER, put);
                }
                b'u' | b'x' | b'X' => {
                    let value =
                        if is_long { arguments.next_arg::<c_ulong>() } else { arguments.next_arg::<c_uint>().into() };
                    let base = if conversion == b'u' { 10 } else { 16 };
                    number.put(value, base, if conversion == b'X' { UPPER } else { LOWER }, put);
                }
                b'p' => {
                    let address = arguments.next_arg::<*const c_char>().addr() as u64;
                    b"0x".iter().copied().for_each(&mut *put);
                    Number { width: POINTER_DIGITS, padding: b'0' }.put(address, 16, LOWER, put);
                }
                b'%' => put(b'%'),
                other => {
                    put(b'%');
                    put(other);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    const PIECES: [&str; 26] = [
        "%d", "%i", "%u", "%x", "%X", "%p", "%s", "%c", "%%", "%ld", "%lu", "%lx", "%zu", "%llx", "%lld", "%08x",
        "%5d", "%05d", "%-4d", "%016lx", "%3lu", "%012ld", "%6s", "%q", " and ", "\n",
    ];
    const ARGUMENTS: usize = 8;

    unsafe extern "C" fn formatted(out: &mut Vec<u8>, text: *const c_char, mut arguments: ...) {
        // SAFETY: passed on to the caller.
        unsafe { format(CStr::from_ptr(text).to_bytes(), &mut arguments, &mut |byte| out.push(byte)) }
    }

    #[test]
    fn every_conversion_prints_what_the_c_printed() {
        let mut recording = Recording::open("printf");
        let mut rng = Rng::new(3);
        let texts = [c"".as_ptr(), c"kernel".as_ptr(), c"100%d".as_ptr(), core::ptr::null()];
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..500 {
                let mut text = String::new();
                let mut arguments = [0; ARGUMENTS];
                let mut used = 0;
                for _ in 0..ARGUMENTS {
                    let piece = PIECES[rng.below(PIECES.len() as u32)];
                    text.push_str(piece);
                    if !piece.starts_with('%') || ["%%", "%q", "%-4d"].contains(&piece) {
                        continue;
                    }
                    let bits = rng.next_u64() >> rng.below(64);
                    let bits = if rng.below(4) == 0 { bits.wrapping_neg() } else { bits };
                    arguments[used] = if piece.ends_with('s') { texts[rng.below(4)].addr() as u64 } else { bits };
                    used += 1;
                }
                text.push('\0');
                let [a, b, c, d, e, f, g, h] = arguments;
                let mut out = Vec::new();
                // SAFETY: the text ends in a zero, and each `%s` has a C string or null in its place.
                unsafe { formatted(&mut out, text.as_ptr().cast(), a, b, c, d, e, f, g, h) };
                fold.bytes(&out);
            }
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }

    #[test]
    fn a_percent_sign_at_the_end_is_printed() {
        let mut out = Vec::new();
        // SAFETY: the text names no argument.
        unsafe { formatted(&mut out, c"50%".as_ptr()) };
        assert_eq!(out, b"50%");
    }
}
