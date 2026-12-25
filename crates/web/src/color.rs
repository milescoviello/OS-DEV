const NAMED: [(&[u8], u32); 93] = [
    (b"red", 0xCC0000),
    (b"green", 0x008000),
    (b"blue", 0x0000CC),
    (b"black", 0x000000),
    (b"gray", 0x808080),
    (b"grey", 0x808080),
    (b"silver", 0xC0C0C0),
    (b"orange", 0xE07000),
    (b"yellow", 0xB8A000),
    (b"purple", 0x800080),
    (b"navy", 0x000080),
    (b"teal", 0x008080),
    (b"maroon", 0x800000),
    (b"olive", 0x808000),
    (b"lime", 0x00A000),
    (b"cyan", 0x008B8B),
    (b"magenta", 0xB000B0),
    (b"brown", 0x8B4513),
    (b"pink", 0xD06080),
    (b"crimson", 0xC0143C),
    (b"gold", 0xB8860B),
    (b"indigo", 0x4B0082),
    (b"violet", 0x8A2BE2),
    (b"coral", 0xD0522D),
    (b"salmon", 0xC0593B),
    (b"turquoise", 0x209888),
    (b"tan", 0x8B7355),
    (b"darkred", 0x8B0000),
    (b"darkblue", 0x00008B),
    (b"darkgreen", 0x006400),
    (b"darkgray", 0x595959),
    (b"darkgrey", 0x595959),
    (b"slategray", 0x5A6A78),
    (b"slategrey", 0x5A6A78),
    (b"steelblue", 0x3672A0),
    (b"white", 0xFFFFFF),
    (b"whitesmoke", 0xF5F5F5),
    (b"aqua", 0x008B8B),
    (b"fuchsia", 0xB000B0),
    (b"lightgray", 0xD3D3D3),
    (b"lightgrey", 0xD3D3D3),
    (b"lightblue", 0xADD8E6),
    (b"lightgreen", 0x90C878),
    (b"lightyellow", 0xF8F8C0),
    (b"skyblue", 0x6CA6CD),
    (b"hotpink", 0xD0508A),
    (b"khaki", 0xBDB76B),
    (b"beige", 0xD8D0B8),
    (b"chocolate", 0xA0522D),
    (b"firebrick", 0xB02020),
    (b"forestgreen", 0x228B22),
    (b"royalblue", 0x4060D0),
    (b"orchid", 0xB060B0),
    (b"sienna", 0xA0522D),
    (b"plum", 0xC080C0),
    (b"tomato", 0xE0503C),
    (b"orangered", 0xE03000),
    (b"darkorange", 0xD07000),
    (b"dodgerblue", 0x2C7BE0),
    (b"deepskyblue", 0x10A0D0),
    (b"cornflowerblue", 0x5080D0),
    (b"mediumblue", 0x0000C8),
    (b"midnightblue", 0x101060),
    (b"limegreen", 0x40B040),
    (b"seagreen", 0x2E8B57),
    (b"mediumseagreen", 0x40B070),
    (b"darkcyan", 0x008080),
    (b"springgreen", 0x20C070),
    (b"yellowgreen", 0x90B020),
    (b"olivedrab", 0x708020),
    (b"deeppink", 0xD03080),
    (b"palevioletred", 0xC07090),
    (b"mediumpurple", 0x9070C0),
    (b"darkviolet", 0x9000C0),
    (b"gainsboro", 0xDCDCDC),
    (b"lightcoral", 0xE08080),
    (b"rosybrown", 0xB08888),
    (b"peru", 0xC0853F),
    (b"saddlebrown", 0x8B4513),
    (b"goldenrod", 0xC0900C),
    (b"darkslategray", 0x2F4F4F),
    (b"darkslategrey", 0x2F4F4F),
    (b"dimgray", 0x696969),
    (b"dimgrey", 0x696969),
    (b"lightslategray", 0x778899),
    (b"ivory", 0xF8F8E8),
    (b"azure", 0xE8F8F8),
    (b"lavender", 0xE6E6FA),
    (b"aliceblue", 0xF0F8FF),
    (b"ghostwhite", 0xF8F8FF),
    (b"cornsilk", 0xF8F4DC),
    (b"seashell", 0xF8F0EC),
    (b"mintcream", 0xF0FAF4),
];
const HUE: i32 = 360;

fn hex(digits: &[u8]) -> Option<u32> {
    let mut values = digits.iter().map_while(|&byte| char::from(byte).to_digit(16));
    let mut next = || values.next();
    let [a, b, c] = [next()?, next()?, next()?];
    let Some([d, e, f]) = next().and_then(|d| Some([d, next()?, next()?])) else {
        return Some(a * 0x11_0000 + b * 0x1100 + c * 0x11);
    };
    Some([a, b, c, d, e, f].iter().fold(0, |rgb, digit| rgb << 4 | digit))
}

struct Number {
    value: i32,
    percent: bool,
}

fn number(text: &mut &[u8], limit: i32, signed: bool) -> Option<Number> {
    let count = |text: &[u8], wanted: fn(&u8) -> bool| text.iter().take_while(|&byte| wanted(byte)).count();
    let start = &text[count(text, |byte| b" ,".contains(byte))..];
    let (sign, digits) = match start.strip_prefix(b"-") {
        Some(digits) if signed => (-1, digits),
        _ => (1, start),
    };
    let (digits, rest) = digits.split_at(count(digits, u8::is_ascii_digit));
    if digits.is_empty() {
        return None;
    }
    let value = digits.iter().fold(0, |value, digit| limit.min(value * 10 + i32::from(digit - b'0')));
    *text = &rest[count(rest, |byte| !b",)".contains(byte))..];
    Some(Number { value: value * sign, percent: rest.starts_with(b"%") })
}

fn arguments<'a>(text: &'a [u8], name: &[u8]) -> Option<Option<&'a [u8]>> {
    let is_call = text.len() > name.len() && text[..name.len()].eq_ignore_ascii_case(name);
    is_call.then(|| Some(&text[text.iter().position(|&byte| byte == b'(')? + 1..]))
}

fn rgb(mut text: &[u8]) -> Option<u32> {
    let mut colour = 0;
    for _ in 0..3 {
        let Number { value, percent } = number(&mut text, 1000, false)?;
        let value = if percent { value * 255 / 100 } else { value };
        colour = colour << 8 | value.min(255).cast_unsigned();
    }
    Some(colour)
}

fn hsl(mut text: &[u8]) -> Option<u32> {
    let mut next = || Some(number(&mut text, 100_000, true)?.value);
    let hue = next()?.rem_euclid(HUE);
    let saturation = next()?.clamp(0, 100);
    let lightness = next()?.clamp(0, 100) * 255 / 100;

    let strong = (255 - (2 * lightness - 255).abs()) * saturation / 100;
    let weak = strong * (100 - (hue * 100 / 60 % 200 - 100).abs()) / 100;
    let channels = match hue / 60 {
        0 => [strong, weak, 0],
        1 => [weak, strong, 0],
        2 => [0, strong, weak],
        3 => [0, weak, strong],
        4 => [weak, 0, strong],
        _ => [strong, 0, weak],
    };
    let lift = lightness - strong / 2;
    Some(channels.iter().fold(0, |rgb, channel| rgb << 8 | (channel + lift).clamp(0, 255).cast_unsigned()))
}

pub fn parse(text: &[u8]) -> Option<u32> {
    if let Some(digits) = text.strip_prefix(b"#") {
        return hex(digits);
    }
    if let Some(arguments) = arguments(text, b"rgb") {
        return rgb(arguments?);
    }
    if let Some(arguments) = arguments(text, b"hsl") {
        return hsl(arguments?);
    }
    let name = &text[..text.iter().take_while(|byte| byte.is_ascii_alphabetic()).count()];
    NAMED.iter().find(|(known, _)| name.eq_ignore_ascii_case(known)).map(|&(_, rgb)| rgb)
}
