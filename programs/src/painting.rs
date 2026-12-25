use alloc::vec::Vec;

pub fn flood(pixels: &mut [u32], width: usize, start: usize, color: u32) {
    let old = pixels[start];
    let mut left = Vec::new();
    if old == color || left.try_reserve_exact(pixels.len()).is_err() {
        return;
    }
    pixels[start] = color;
    left.push(start);
    while let Some(at) = left.pop() {
        let column = at % width;
        let neighbours = [
            (column > 0).then(|| at - 1),
            (column + 1 < width).then_some(at + 1),
            at.checked_sub(width),
            Some(at + width).filter(|&below| below < pixels.len()),
        ];
        for neighbour in neighbours.into_iter().flatten() {
            if pixels[neighbour] == old {
                pixels[neighbour] = color;
                left.push(neighbour);
            }
        }
    }
}
