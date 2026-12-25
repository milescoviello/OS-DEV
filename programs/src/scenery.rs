pub struct Glow {
    pub place: [i32; 2],
    pub square: i32,
    pub strength: i32,
    pub blue: i32,
}

pub fn draw_sky(
    pixels: &mut [u32],
    width: usize,
    shades: [[i32; 2]; 3],
    glow: &Glow,
    star: impl Fn(i32, i32) -> Option<i32>,
) {
    let height = (pixels.len() / width) as i32;
    for (y, row) in (0..).zip(pixels.chunks_exact_mut(width)) {
        let part = y * 256 / height;
        let sky = shades.map(|[top, change]| top + part * change / 256);
        for (x, pixel) in (0..).zip(row) {
            let square = (x - glow.place[0]).pow(2) + (y - glow.place[1]).pow(2);
            let mut color = sky;
            if square < glow.square {
                let light = (glow.square - square) * glow.strength / glow.square;
                color = [color[0] + light, color[1] + light * 9 / 10, color[2] + light * glow.blue / 10];
            }
            if let Some(brightness) = star(x, y) {
                color = [brightness; 3];
            }
            let [red, green, blue] = color.map(|part| part.min(255) as u32);
            *pixel = red << 16 | green << 8 | blue;
        }
    }
}
