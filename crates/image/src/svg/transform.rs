use super::fixed::{Fixed, ONE, SHIFT, add, is_space, limited, mul, number, sine_and_cosine_of_degrees, skip_separators};

const MAX_STEPS: usize = 64;

#[derive(Clone, Copy)]
pub struct Matrix([Fixed; 6]);

impl Matrix {
    pub const IDENTITY: Self = Self([ONE, 0, 0, ONE, 0, 0]);

    pub fn translation(x: Fixed, y: Fixed) -> Self {
        Self([ONE, 0, 0, ONE, x, y])
    }

    pub fn then(self, inner: Self) -> Self {
        let Self([a, b, c, d, e, f]) = self;
        let sum = |x, y, by_x, by_y| add(mul(x, by_x), mul(y, by_y));
        let [p, q, r, s, t, u] = inner.0;
        Self([
            sum(a, c, p, q),
            sum(b, d, p, q),
            sum(a, c, r, s),
            sum(b, d, r, s),
            add(sum(a, c, t, u), e),
            add(sum(b, d, t, u), f),
        ])
    }

    pub fn apply(self, x: Fixed, y: Fixed) -> (Fixed, Fixed) {
        let Self([a, b, c, d, e, f]) = self;
        let sum = |by_x, by_y, offset| {
            limited(i64::from(mul(by_x, x)) + i64::from(mul(by_y, y)) + i64::from(offset))
        };
        (sum(a, c, e), sum(b, d, f))
    }

    pub fn parse(mut text: &[u8]) -> Self {
        let mut all = Self::IDENTITY;
        for _ in 0..MAX_STEPS {
            skip_separators(&mut text);
            if text.is_empty() {
                break;
            }
            let (name, rest) = text.split_at(text.iter().take_while(|byte| byte.is_ascii_alphabetic()).count());
            let rest = &rest[rest.iter().take_while(|&&byte| is_space(byte)).count()..];
            let Some(mut arguments) = rest.strip_prefix(b"(") else {
                text = rest.get(1..).unwrap_or_default();
                continue;
            };
            let mut values = [0; 6];
            let mut count = 0;
            while count < values.len() {
                skip_separators(&mut arguments);
                if matches!(arguments.first(), None | Some(b')')) {
                    break;
                }
                let before = arguments.len();
                values[count] = number(&mut arguments);
                if arguments.len() == before {
                    arguments = &arguments[1..];
                } else {
                    count += 1;
                }
            }
            let end = arguments.iter().position(|&byte| byte == b')').map_or(arguments.len(), |at| at + 1);
            text = &arguments[end..];
            if let Some(step) = Self::step(name, &values[..count]) {
                all = all.then(step);
            }
        }
        all
    }

    fn step(name: &[u8], values: &[Fixed]) -> Option<Self> {
        let is = |known: &[u8]| name.eq_ignore_ascii_case(known);
        let first = *values.first()?;
        let second = values.get(1).copied();
        Some(match values {
            _ if is(b"translate") => Self::translation(first, second.unwrap_or(0)),
            _ if is(b"scale") => Self([first, 0, 0, second.unwrap_or(first), 0, 0]),
            &[a, b, c, d, e, f] if is(b"matrix") => Self([a, b, c, d, e, f]),
            _ if is(b"rotate") => {
                let (sine, cosine) = sine_and_cosine_of_degrees(first);
                let turn = Self([cosine, sine, -sine, cosine, 0, 0]);
                match *values {
                    [_, x, y, ..] => Self::translation(x, y).then(turn).then(Self::translation(-x, -y)),
                    _ => turn,
                }
            }
            _ if is(b"skewx") => Self([ONE, 0, tangent(first), ONE, 0, 0]),
            _ if is(b"skewy") => Self([ONE, tangent(first), 0, ONE, 0, 0]),
            _ => return None,
        })
    }
}

fn tangent(degrees: Fixed) -> Fixed {
    let (sine, cosine) = sine_and_cosine_of_degrees(degrees);
    if cosine == 0 { 0 } else { limited((i64::from(sine) << SHIFT) / i64::from(cosine)) }
}
