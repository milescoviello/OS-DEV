use core::f32::consts::PI;

pub fn sine(degrees: i32) -> i32 {
    let degrees = i64::from(degrees.rem_euclid(360));
    let (part, sign) = if degrees > 180 { (degrees - 180, -1) } else { (degrees, 1) };
    let product = part * (180 - part);
    sign * (4 * product * 1024 / (40_500 - product)) as i32
}

pub fn cosine(degrees: i32) -> i32 {
    sine(degrees + 90)
}

/// The first four terms of the series are enough for pictures.
pub fn sin(mut x: f32) -> f32 {
    while x > PI {
        x -= 2.0 * PI;
    }
    while x < -PI {
        x += 2.0 * PI;
    }
    let square = x * x;
    let third = x * square;
    let fifth = third * square;
    let seventh = fifth * square;
    x - third / 6.0 + fifth / 120.0 - seventh / 5040.0
}

pub fn cos(x: f32) -> f32 {
    sin(x + PI / 2.0)
}

pub fn sqrt(x: f32, rounds: u32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    (0..rounds).fold(if x > 1.0 { x * 0.5 } else { 1.0 }, |root, _| 0.5 * (root + x / root))
}
