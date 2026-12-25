use alloc::format;
use alloc::string::String;

const PLACES: usize = 4;
pub const ONE: i64 = 10_i64.pow(PLACES as u32);

pub fn parse(text: &str) -> i64 {
    let (is_negative, text) = text.strip_prefix('-').map_or((false, text), |text| (true, text));
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = whole.bytes().chain(part.bytes().chain([b'0'; PLACES]).take(PLACES));
    let number = digits.fold(0, |number, digit| number * 10 + i64::from(digit - b'0'));
    if is_negative { -number } else { number }
}

pub fn to_text(number: i64) -> String {
    let (sign, number) = (if number < 0 { "-" } else { "" }, number.unsigned_abs());
    let one = ONE.unsigned_abs();
    let text = format!("{sign}{}.{:0PLACES$}", number / one, number % one);
    text.trim_end_matches('0').trim_end_matches('.').into()
}
