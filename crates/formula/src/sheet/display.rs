use alloc::format;
use alloc::string::String;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    General,
    Places(u8),
    Percent,
    Dollars,
}

impl Format {
    pub fn from_letter(letter: u8) -> Option<Self> {
        Some(match letter {
            b'G' | b'g' | b'-' => Self::General,
            b'0'..=b'6' => Self::Places(letter - b'0'),
            b'%' => Self::Percent,
            b'$' => Self::Dollars,
            _ => return None,
        })
    }

    pub fn letter(self) -> u8 {
        match self {
            Self::General => b'G',
            Self::Places(places) => b'0' + places,
            Self::Percent => b'%',
            Self::Dollars => b'$',
        }
    }

    pub fn shown(self, number: f64, width: usize) -> String {
        let text = match self {
            _ if !number.is_finite() => return shown(number, width),
            Self::General => return shown(number, width),
            Self::Places(places) => fixed(number, places.into()),
            Self::Percent => fixed(number * 100.0, 1) + "%",
            Self::Dollars if number < 0.0 => format!("-${}", fixed(-number, 2)),
            Self::Dollars => format!("${}", fixed(number, 2)),
        };
        if text.len() <= width { text } else { "#".repeat(width) }
    }
}

pub(super) fn text_of(number: f64) -> String {
    if number.is_infinite() {
        return if number < 0.0 { "-inf" } else { "inf" }.into();
    }
    number::to_text(number).iter().copied().map(char::from).collect()
}

fn fixed(number: f64, places: usize) -> String {
    const TOO_LARGE: f64 = 9.2e18;
    let (sign, size) = if number < 0.0 { ("-", -number) } else { ("", number) };
    if size >= TOO_LARGE {
        return format!("{sign}{}", text_of(size));
    }
    let whole = size as u64;
    let scale = (0..places).fold(1.0, |scale, _| scale * 10.0);
    let fraction = ((size - whole as f64) * scale + 0.5) as u64;
    let (whole, fraction) = if fraction >= scale as u64 { (whole + 1, 0) } else { (whole, fraction) };
    if places == 0 { format!("{sign}{whole}") } else { format!("{sign}{whole}.{fraction:0places$}") }
}

pub fn shown(number: f64, width: usize) -> String {
    let text = text_of(number);
    if text.len() <= width || !number.is_finite() {
        return text;
    }
    let shorter = (0..width.saturating_sub(1)).rev().map(|places| fixed(number, places));
    shorter.into_iter().find(|text| text.len() <= width).unwrap_or_else(|| "#".repeat(width))
}
