const USUAL: u8 = 0;
const WHITE: u8 = 1;
const GREY: u8 = 8;
const GREEN: u8 = 9;
const PLAIN: [u8; 8] = [GREY, 2, GREEN, 3, 6, 5, 4, WHITE];
const BRIGHT: [u8; 8] = [GREY, 13, GREEN, 12, 14, 11, 10, WHITE];

pub fn plain(number: u8) -> u8 {
    PLAIN[usize::from(number) % 8]
}

pub fn bright(number: u8) -> u8 {
    BRIGHT[usize::from(number) % 8]
}

pub fn brighter(color: u8) -> u8 {
    PLAIN.iter().position(|&plain| plain == color).map_or(color, |at| BRIGHT[at])
}

pub fn of_256(number: i32) -> u8 {
    match number.max(0) {
        number @ 0..8 => plain(number as u8),
        number @ 8..16 => bright(number as u8 - 8),
        number @ 16..232 => {
            let cube = number - 16;
            nearest(cube / 36 * 51, cube / 6 % 6 * 51, cube % 6 * 51)
        }
        number => {
            let level = number.wrapping_sub(232).wrapping_mul(10).wrapping_add(8);
            nearest(level, level, level)
        }
    }
}

pub fn nearest(red: i32, green: i32, blue: i32) -> u8 {
    const CLEARLY: i32 = 40;
    let (most, least) = (red.max(green).max(blue), red.min(green).min(blue));
    let above = |color: i32, other: i32| color > other.wrapping_add(CLEARLY);
    let pick = |dark, light| if most > 160 { light } else { dark };
    if most.wrapping_sub(least) < CLEARLY {
        match most {
            ..64 => GREY,
            64..170 => USUAL,
            _ => WHITE,
        }
    } else if red == most && above(green, blue) {
        pick(3, 12)
    } else if red == most {
        if above(blue, green) { pick(5, 11) } else { pick(2, 13) }
    } else if green == most {
        if above(blue, red) { pick(4, 10) } else { GREEN }
    } else {
        pick(6, 14)
    }
}
