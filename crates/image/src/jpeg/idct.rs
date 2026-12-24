const W1: i64 = 2841;
const W2: i64 = 2676;
const W3: i64 = 2408;
const W5: i64 = 1609;
const W6: i64 = 1108;
const W7: i64 = 565;

fn butterfly(b: [i64; 8], scale: u32, round: i64, shift: u32) -> [i64; 8] {
    let half = if shift == 0 { 0 } else { 1 << (shift - 1) };
    let zero = (b[0] << scale) + round;
    let (four, six, two) = (b[4] << scale, b[6], b[2]);
    let (one, seven, five, three) = (b[1], b[7], b[5], b[3]);

    let sum = W7 * (one + seven) + half;
    let (one, seven) = ((sum + (W1 - W7) * one) >> shift, (sum - (W1 + W7) * seven) >> shift);
    let sum = W3 * (five + three) + half;
    let (five, three) = ((sum - (W3 - W5) * five) >> shift, (sum - (W3 + W5) * three) >> shift);
    let (high, low) = (zero + four, zero - four);
    let sum = W6 * (two + six) + half;
    let (six, two) = ((sum - (W2 + W6) * six) >> shift, (sum + (W2 - W6) * two) >> shift);

    let (outer, one) = (one + five, one - five);
    let (inner, seven) = (seven + three, seven - three);
    let (first, last) = (high + two, high - two);
    let (second, third) = (low + six, low - six);
    let (sum, difference) = ((181 * (one + seven) + 128) >> 8, (181 * (one - seven) + 128) >> 8);
    [
        first + outer,
        second + sum,
        third + difference,
        last + inner,
        last - inner,
        third - difference,
        second - sum,
        first - outer,
    ]
}

pub fn block(block: &mut [i64; 64], out: &mut [u8], stride: usize) {
    for row in block.as_chunks_mut::<8>().0 {
        *row = if row[1..].iter().all(|&value| value == 0) {
            [row[0] << 3; 8]
        } else {
            butterfly(*row, 11, 128, 0).map(|value| value >> 8)
        };
    }
    for x in 0..8 {
        let column: [i64; 8] = core::array::from_fn(|y| block[y * 8 + x]);
        let column = if column[1..].iter().all(|&value| value == 0) {
            [(column[0] + 32) >> 6; 8]
        } else {
            butterfly(column, 8, 8192, 3).map(|value| value >> 14)
        };
        for (y, value) in column.into_iter().enumerate() {
            out[y * stride + x] = (value + 128).clamp(0, 255) as u8;
        }
    }
}
