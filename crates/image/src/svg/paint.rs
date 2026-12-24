use super::fixed::{Fixed, ONE, SHIFT, is_space, limited, mul, number, whole_number};
use super::markup::{self, Tag, Tags};
use super::raster::View;

use alloc::vec::Vec;

const MAX_GRADIENTS: usize = 8;
const MAX_STOPS: usize = 8;
const MAX_GRADIENT_POINT: i64 = 1 << 28;
const STYLE: usize = 1023;

const NAMED: [(&[u8], [u8; 3]); 27] = [
    (b"black", [0, 0, 0]),
    (b"white", [255, 255, 255]),
    (b"red", [255, 0, 0]),
    (b"green", [0, 128, 0]),
    (b"lime", [0, 255, 0]),
    (b"blue", [0, 0, 255]),
    (b"yellow", [255, 255, 0]),
    (b"cyan", [0, 255, 255]),
    (b"aqua", [0, 255, 255]),
    (b"magenta", [255, 0, 255]),
    (b"fuchsia", [255, 0, 255]),
    (b"gray", [128, 128, 128]),
    (b"grey", [128, 128, 128]),
    (b"silver", [192, 192, 192]),
    (b"maroon", [128, 0, 0]),
    (b"olive", [128, 128, 0]),
    (b"navy", [0, 0, 128]),
    (b"teal", [0, 128, 128]),
    (b"purple", [128, 0, 128]),
    (b"orange", [255, 165, 0]),
    (b"pink", [255, 192, 203]),
    (b"brown", [165, 42, 42]),
    (b"gold", [255, 215, 0]),
    (b"darkgray", [169, 169, 169]),
    (b"darkgrey", [169, 169, 169]),
    (b"lightgray", [211, 211, 211]),
    (b"lightgrey", [211, 211, 211]),
];

fn starts_with(text: &[u8], word: &[u8]) -> bool {
    text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
}

#[derive(Clone, Copy)]
pub struct Paint {
    pub rgb: [u8; 3],
    pub alpha: u8,
    pub visible: bool,
    pub gradient: Option<usize>,
}

impl Paint {
    pub const BLACK: Self = Self { rgb: [0; 3], alpha: 255, visible: true, gradient: None };
    pub const NONE: Self = Self { visible: false, ..Self::BLACK };

    fn solid(rgb: [u8; 3]) -> Self {
        Self { rgb, ..Self::BLACK }
    }

    fn parse(text: &[u8], unknown: Self) -> Self {
        let text = &text[text.iter().take_while(|&&byte| is_space(byte)).count()..];
        if let Some(digits) = text.strip_prefix(b"#") {
            return hex(digits).map_or(unknown, Self::solid);
        }
        if text.len() > 3 && starts_with(text, b"rgb") {
            let mut arguments = text.iter().position(|&byte| byte == b'(').map_or(&[][..], |at| &text[at + 1..]);
            return Self::solid([(); 3].map(|()| (number(&mut arguments) >> SHIFT).clamp(0, 255) as u8));
        }
        if starts_with(text, b"none") {
            return Self::NONE;
        }
        if starts_with(text, b"cu") {
            return Self::BLACK;
        }
        if text.eq_ignore_ascii_case(b"transparent") {
            return Self { alpha: 0, ..Self::BLACK };
        }
        if let Some((_, rgb)) = NAMED.iter().find(|(name, _)| text.eq_ignore_ascii_case(name)) {
            return Self::solid(*rgb);
        }
        if starts_with(text, b"url") { Self::solid([128; 3]) } else { unknown }
    }

    fn faded(self, by: [i32; 3]) -> Self {
        let alpha = by.iter().fold(i64::from(self.alpha), |alpha, &by| alpha * i64::from(by));
        Self { alpha: (alpha / (255 * 255 * 255)) as u8, ..self }
    }
}

fn hex(digits: &[u8]) -> Option<[u8; 3]> {
    let mut values = digits.iter().map_while(|&digit| char::from(digit).to_digit(16)).map(|digit| digit as u8);
    let mut next = || values.next();
    let [a, b, c] = [next()?, next()?, next()?];
    let long = next().and_then(|d| Some([a << 4 | b, c << 4 | d, next()? << 4 | next()?]));
    Some(long.unwrap_or([a * 17, b * 17, c * 17]))
}

fn property<'a>(tag: &Tag<'a>, name: &[u8], max: usize) -> Option<&'a [u8]> {
    let style = tag.attribute(b"style", STYLE).unwrap_or_default();
    markup::style(style, name, max).or_else(|| tag.attribute(name, max))
}

pub fn opacity(tag: &Tag, name: &[u8]) -> i32 {
    let Some(mut text) = property(tag, name, 63) else { return 255 };
    let value = i64::from(number(&mut text));
    let alpha = if text.starts_with(b"%") { (value >> SHIFT) * 255 / 100 } else { (value * 255) >> SHIFT };
    alpha.clamp(0, 255) as i32
}

#[derive(Clone, Copy)]
pub struct Style {
    pub fill: Paint,
    pub stroke: Paint,
    pub stroke_width: Fixed,
    pub alpha: i32,
}

impl Style {
    pub const DEFAULT: Self = Self { fill: Paint::BLACK, stroke: Paint::NONE, stroke_width: ONE, alpha: 255 };

    pub fn inherited_by(&self, tag: &Tag, gradients: &Gradients) -> Self {
        let mut style = *self;
        let value = |name| property(tag, name, 255).filter(|value| !value.eq_ignore_ascii_case(b"inherit"));
        if let Some(value) = value(b"fill") {
            style.fill = Paint::parse(value, Paint::BLACK);
            if starts_with(value, b"url")
                && let Some(gradient) = gradients.find(value)
            {
                style.fill = Paint { gradient: Some(gradient), visible: true, ..style.fill };
            }
        }
        if let Some(value) = value(b"stroke") {
            style.stroke = Paint::parse(value, Paint::NONE);
        }
        if let Some(value) = value(b"stroke-width") {
            style.stroke_width = whole_number(value);
        }
        style
    }

    pub fn of_shape(&self, tag: &Tag, gradients: &Gradients) -> Self {
        let mut style = self.inherited_by(tag, gradients);
        let whole = opacity(tag, b"opacity");
        style.fill = style.fill.faded([self.alpha, whole, opacity(tag, b"fill-opacity")]);
        style.stroke = style.stroke.faded([self.alpha, whole, opacity(tag, b"stroke-opacity")]);
        style
    }
}

struct Stop {
    offset: Fixed,
    rgba: [u8; 4],
}

struct Gradient<'a> {
    id: &'a [u8],
    radial: bool,
    in_user_space: bool,
    from: [Fixed; 2],
    to: [Fixed; 2],
    stops: Vec<Stop>,
}

pub struct Gradients<'a>(Vec<Gradient<'a>>);

fn coordinate(mut text: &[u8]) -> Fixed {
    let value = number(&mut text);
    if text.starts_with(b"%") { value / 100 } else { value }
}

impl<'a> Gradient<'a> {
    fn read(tag: &Tag<'a>, radial: bool) -> Self {
        let place = |name, default| tag.attribute(name, 63).map_or(default, coordinate);
        let half = ONE / 2;
        let (from, to) = if radial {
            ([place(b"cx", half), place(b"cy", half)], [place(b"r", half), 0])
        } else {
            ([place(b"x1", 0), place(b"y1", 0)], [place(b"x2", ONE), place(b"y2", 0)])
        };
        Self {
            id: tag.attribute(b"id", 39).unwrap_or_default(),
            radial,
            in_user_space: tag
                .attribute(b"gradientUnits", 63)
                .is_some_and(|units| units.eq_ignore_ascii_case(b"userSpaceOnUse")),
            from,
            to,
            stops: Vec::new(),
        }
    }
}

impl Stop {
    fn read(tag: &Tag) -> Self {
        let style = tag.attribute(b"style", 255).unwrap_or_default();
        let value = |name| markup::style(style, name, 63).or_else(|| tag.attribute(name, 63));
        let paint = value(b"stop-color").map_or(Paint::BLACK, |colour| Paint::parse(colour, Paint::BLACK));
        let opacity = value(b"stop-opacity")
            .map_or(255, |text| ((i64::from(whole_number(text)) * 255) >> SHIFT).clamp(0, 255) as i32);
        let [red, green, blue] = paint.rgb;
        Self {
            offset: tag.attribute(b"offset", 63).map_or(0, coordinate).clamp(0, ONE),
            rgba: [red, green, blue, (i32::from(paint.alpha) * opacity / 255) as u8],
        }
    }
}

impl<'a> Gradients<'a> {
    pub fn read(text: &'a [u8]) -> Option<Self> {
        let mut gradients: Vec<Gradient> = Vec::new();
        gradients.try_reserve_exact(MAX_GRADIENTS).ok()?;
        let mut open = false;
        for tag in Tags::new(text, 0) {
            let radial = tag.is(b"radialGradient");
            if radial || tag.is(b"linearGradient") {
                open = !tag.closes && gradients.len() < MAX_GRADIENTS;
                if open {
                    gradients.push(Gradient::read(&tag, radial));
                    open = !tag.is_empty();
                }
            } else if open && !tag.closes && tag.is(b"stop") {
                let stops = &mut gradients.last_mut()?.stops;
                if stops.len() < MAX_STOPS {
                    stops.try_reserve(1).ok()?;
                    stops.push(Stop::read(&tag));
                }
            }
        }
        Some(Self(gradients))
    }

    pub const fn none() -> Self {
        Self(Vec::new())
    }

    fn find(&self, url: &[u8]) -> Option<usize> {
        let id = &url[url.iter().position(|&byte| byte == b'#')? + 1..];
        let id = &id[..id.iter().position(|&byte| byte == b')' || is_space(byte)).unwrap_or(id.len())];
        self.0.iter().position(|gradient| gradient.id == id)
    }

    pub fn ramp(&self, paint: Paint, low: [Fixed; 2], high: [Fixed; 2], view: &View) -> Option<Ramp<'_>> {
        let gradient = &self.0[paint.gradient?];
        let (from, to, radius);
        if gradient.in_user_space {
            from = view.place(gradient.from).map(i64::from);
            to = view.place(gradient.to).map(i64::from);
            radius = mul(gradient.to[0], view.scale[0]);
        } else {
            let size = [0, 1].map(|i| i64::from(high[i]) - i64::from(low[i]));
            let along =
                |point: [Fixed; 2]| [0, 1].map(|i| i64::from(low[i]) + i64::from(mul(point[i], limited(size[i]))));
            from = along(gradient.from);
            to = along(gradient.to);
            radius = mul(gradient.to[0], limited((size[0] + size[1]) / 2));
        }
        let near = |point: [i64; 2]| point.map(|value| value.clamp(-MAX_GRADIENT_POINT, MAX_GRADIENT_POINT));
        let (from, to) = (near(from), near(to));
        Some(Ramp {
            stops: &gradient.stops,
            from,
            step: [to[0] - from[0], to[1] - from[1]],
            radius: gradient.radial.then_some(i64::from(radius)),
        })
    }
}

pub struct Ramp<'a> {
    stops: &'a [Stop],
    from: [i64; 2],
    step: [i64; 2],
    radius: Option<i64>,
}

fn blend(from: u8, to: u8, part: Fixed) -> u8 {
    let change = ((i64::from(to) - i64::from(from)) * i64::from(part)) >> SHIFT;
    (i64::from(from) + change).clamp(0, 255) as u8
}

impl Ramp<'_> {
    fn position(&self, x: i32, y: i32) -> Fixed {
        let one = i64::from(ONE);
        let centre = |pixel: i32| (i64::from(pixel) << SHIFT) + one / 2;
        let [across, down] = [centre(x) - self.from[0], centre(y) - self.from[1]];
        let position = match self.radius {
            Some(..=0) => one,
            Some(radius) => (across * across + down * down).isqrt() * one / radius,
            None => {
                let [dx, dy] = self.step;
                match (dx * dx + dy * dy) >> SHIFT {
                    ..=0 => 0,
                    length => ((across * dx + down * dy) >> SHIFT) * one / length,
                }
            }
        };
        position.clamp(0, one) as Fixed
    }

    pub fn at(&self, x: i32, y: i32) -> [u8; 4] {
        let ([first, ..], [.., last]) = (self.stops, self.stops) else { return [0, 0, 0, 255] };
        let position = self.position(x, y);
        if position <= first.offset {
            return first.rgba;
        }
        if position >= last.offset {
            return last.rgba;
        }
        let around = self.stops.windows(2).find(|pair| (pair[0].offset..=pair[1].offset).contains(&position));
        let Some([low, high]) = around else { return last.rgba };
        let span = i64::from(high.offset - low.offset);
        let part = if span > 0 { ((i64::from(position - low.offset) << SHIFT) / span) as Fixed } else { 0 };
        core::array::from_fn(|i| blend(low.rgba[i], high.rgba[i], part))
    }
}
