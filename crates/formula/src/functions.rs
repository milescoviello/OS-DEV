use number::{ceil, exp, floor, ln, pow, round, sqrt, trunc};

/// Rounded to the 15 digits that a result shows, so that `pi` is exactly the number on the screen.
#[expect(clippy::approx_constant)]
pub(crate) const PI: f64 = 3.141_592_653_589_79;
#[expect(clippy::approx_constant)]
pub(crate) const E: f64 = 2.718_281_828_459_05;

pub(crate) fn size(x: f64) -> f64 {
    if x < 0.0 { -x } else { x }
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

pub(crate) fn common(name: &[u8], x: f64) -> Option<f64> {
    Some(match name {
        b"sqrt" => sqrt(x),
        b"abs" => size(x),
        b"ln" => ln(x),
        b"log" | b"log10" => ln(x) / ln(10.0),
        b"log2" => ln(x) / ln(2.0),
        b"exp" => exp(x),
        b"floor" => floor(x),
        b"ceil" => ceil(x),
        b"sign" => sign(x),
        _ => return None,
    })
}

pub(crate) fn of_angle(name: &[u8], x: f64) -> Option<f64> {
    Some(match name {
        b"sin" => number::sin(x),
        b"cos" => number::cos(x),
        b"tan" => number::tan(x),
        _ => return None,
    })
}

pub(crate) fn to_angle(name: &[u8], x: f64) -> Option<f64> {
    Some(match name {
        b"asin" => number::asin(x),
        b"acos" => number::acos(x),
        b"atan" => number::atan(x),
        _ => return None,
    })
}

pub(crate) fn angle_of(y: f64, x: f64) -> f64 {
    if x > 0.0 {
        number::atan(y / x)
    } else if x < 0.0 {
        number::atan(y / x) + if y >= 0.0 { PI } else { -PI }
    } else if y > 0.0 {
        PI / 2.0
    } else if y < 0.0 {
        -PI / 2.0
    } else {
        0.0
    }
}

fn odd(x: f64, function: impl Fn(f64) -> f64) -> f64 {
    let value = function(size(x));
    if x < 0.0 { -value } else { value }
}

fn scientific(name: &[u8], x: f64) -> Option<f64> {
    Some(match name {
        b"round" => round(x),
        b"trunc" => trunc(x),
        b"sinh" => (exp(x) - exp(-x)) * 0.5,
        b"cosh" => (exp(x) + exp(-x)) * 0.5,
        b"tanh" => odd(x, |x| {
            let falling = exp(-2.0 * x);
            (1.0 - falling) / (1.0 + falling)
        }),
        b"cbrt" => odd(x, |x| pow(x, 1.0 / 3.0)),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Angles {
    #[default]
    Radians,
    Degrees,
}

impl Angles {
    fn radians(self, angle: f64) -> f64 {
        if self == Self::Degrees { angle * PI / 180.0 } else { angle }
    }

    pub(crate) fn angle(self, radians: f64) -> f64 {
        if self == Self::Degrees { radians * 180.0 / PI } else { radians }
    }

    pub(crate) fn call(self, name: &[u8], x: f64) -> Option<f64> {
        of_angle(name, self.radians(x))
            .or_else(|| to_angle(name, x).map(|angle| self.angle(angle)))
            .or_else(|| common(name, x))
            .or_else(|| scientific(name, x))
    }
}

/// Never panics, unlike the library's sort, when an order makes no sense, as with NaN.
pub(crate) fn sort_by<T>(items: &mut [T], is_after: impl Fn(&T, &T) -> bool) {
    for end in 1..items.len() {
        let mut at = end;
        while at > 0 && is_after(&items[at - 1], &items[at]) {
            items.swap(at - 1, at);
            at -= 1;
        }
    }
}

pub(crate) fn median(values: &mut [f64]) -> Option<f64> {
    sort_by(values, |a, b| a > b);
    let middle = values.len() / 2;
    let value = *values.get(middle)?;
    Some(if values.len().is_multiple_of(2) { (values[middle - 1] + value) / 2.0 } else { value })
}

pub(crate) fn sum(values: &[f64]) -> f64 {
    values.iter().fold(0.0, |sum, value| sum + value)
}

pub(crate) fn least(values: &[f64]) -> Option<f64> {
    values.iter().copied().reduce(|least, value| if value < least { value } else { least })
}

pub(crate) fn most(values: &[f64]) -> Option<f64> {
    values.iter().copied().reduce(|most, value| if value > most { value } else { most })
}
