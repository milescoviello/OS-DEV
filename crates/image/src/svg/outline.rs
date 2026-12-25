use super::fixed::{
    Fixed, ONE, SHIFT, add, mul_unlimited, number, reflect, sine_and_cosine, skip_separators, whole_number,
};
use super::markup::Tag;
use super::raster::{Shape, View};
use super::transform::Matrix;

const MAX_POINTS: usize = 8192;
const MAX_COMMANDS: usize = 16384;
const CURVE_STEPS: Fixed = 16;
const ELLIPSE_STEPS: i32 = 48;

type Point = [Fixed; 2];

pub struct Outline<'a> {
    pub shape: &'a mut Shape,
    pub matrix: Matrix,
    pub view: View,
}

fn weighted(points: &[(Fixed, Point)]) -> Point {
    [0, 1].map(|i| points.iter().map(|&(weight, point)| mul_unlimited(weight, point[i])).sum())
}

fn coordinate(tag: &Tag, name: &[u8]) -> Option<Fixed> {
    tag.attribute(name, 47).map(whole_number)
}

impl Outline<'_> {
    fn push(&mut self, [x, y]: Point) {
        let (x, y) = self.matrix.apply(x, y);
        self.shape.push(self.view.place([x, y]));
    }

    fn cubic(&mut self, points: [Point; 4]) {
        let [start, near, far, end] = points;
        for step in 1..=CURVE_STEPS {
            let t = (step << SHIFT) / CURVE_STEPS;
            let rest = ONE - t;
            let (t2, rest2) = (mul_unlimited(t, t), mul_unlimited(rest, rest));
            self.push(weighted(&[
                (mul_unlimited(rest2, rest), start),
                (3 * mul_unlimited(rest2, t), near),
                (3 * mul_unlimited(rest, t2), far),
                (mul_unlimited(t2, t), end),
            ]));
        }
    }

    fn quadratic(&mut self, [start, control, end]: [Point; 3]) {
        for step in 1..=CURVE_STEPS {
            let t = (step << SHIFT) / CURVE_STEPS;
            let rest = ONE - t;
            self.push(weighted(&[
                (mul_unlimited(rest, rest), start),
                (2 * mul_unlimited(rest, t), control),
                (mul_unlimited(t, t), end),
            ]));
        }
    }

    pub fn trace(&mut self, tag: &Tag) -> Option<bool> {
        self.shape.clear();
        let at = |name| coordinate(tag, name).unwrap_or(0);
        if tag.is(b"rect") {
            self.rectangle(tag);
        } else if tag.is(b"circle") {
            self.ellipse([at(b"cx"), at(b"cy")], [at(b"r"); 2]);
        } else if tag.is(b"ellipse") {
            self.ellipse([at(b"cx"), at(b"cy")], [at(b"rx"), at(b"ry")]);
        } else if tag.is(b"line") {
            self.push([at(b"x1"), at(b"y1")]);
            self.push([at(b"x2"), at(b"y2")]);
            return Some(false);
        } else if tag.is(b"polyline") || tag.is(b"polygon") {
            self.points(tag.attribute(b"points", 1023).unwrap_or_default());
            return Some(tag.is(b"polygon"));
        } else if tag.is(b"path") {
            self.path(tag.attribute(b"d", 8191).unwrap_or_default());
        } else {
            return None;
        }
        Some(true)
    }

    fn rectangle(&mut self, tag: &Tag) {
        let at = |name| coordinate(tag, name).unwrap_or(0);
        let [x, y, width, height] = [at(b"x"), at(b"y"), at(b"width"), at(b"height")];
        if width <= 0 || height <= 0 {
            return;
        }
        let radii = [coordinate(tag, b"rx"), coordinate(tag, b"ry")];
        let round_x = radii[0].or(radii[1]).unwrap_or(0).min(width / 2);
        let round_y = radii[1].or(radii[0]).unwrap_or(0).min(height / 2);
        let (left, top, right, bottom) = (x, y, add(x, width), add(y, height));
        if round_x <= 0 || round_y <= 0 {
            for corner in [[left, top], [right, top], [right, bottom], [left, bottom]] {
                self.push(corner);
            }
            return;
        }
        let (inner_left, inner_right) = (add(left, round_x), add(right, -round_x));
        let (inner_top, inner_bottom) = (add(top, round_y), add(bottom, -round_y));
        self.quadratic([[inner_left, top], [left, top], [left, inner_top]]);
        self.push([left, inner_bottom]);
        self.quadratic([[left, bottom], [left, bottom], [inner_left, bottom]]);
        self.push([inner_right, bottom]);
        self.quadratic([[right, bottom], [right, bottom], [right, inner_bottom]]);
        self.push([right, inner_top]);
        self.quadratic([[right, top], [right, top], [inner_right, top]]);
        self.push([inner_left, top]);
    }

    fn ellipse(&mut self, centre: Point, radii: Point) {
        if radii[0] <= 0 || radii[1] <= 0 {
            return;
        }
        for step in 0..=ELLIPSE_STEPS {
            let (sine, cosine) = sine_and_cosine(step * 256 / ELLIPSE_STEPS);
            self.push([add(centre[0], mul_unlimited(radii[0], cosine)), add(centre[1], mul_unlimited(radii[1], sine))]);
        }
    }

    fn points(&mut self, mut text: &[u8]) {
        for _ in 0..MAX_POINTS {
            skip_separators(&mut text);
            let before = text.len();
            let point = [number(&mut text), number(&mut text)];
            if text.len() == before {
                break;
            }
            self.push(point);
        }
    }

    fn path(&mut self, mut text: &[u8]) {
        let (mut at, mut start, mut control) = ([0; 2], [0; 2], [0; 2]);
        let mut command = 0;
        let mut moved = false;
        let mut commands = 0;
        while commands < MAX_COMMANDS {
            skip_separators(&mut text);
            let Some(&first) = text.first() else { break };
            if first.is_ascii_alphabetic() {
                command = first;
                text = &text[1..];
            } else if command == 0 {
                text = &text[1..];
                continue;
            }
            commands += 1;
            let before = text.len();
            let origin = if command.is_ascii_lowercase() { at } else { [0; 2] };
            let relative = |text: &mut &[u8], axis: usize| add(number(text), origin[axis]);
            let point = |text: &mut &[u8]| [relative(text, 0), relative(text, 1)];
            let mut next_control = None;
            match command.to_ascii_uppercase() {
                b'M' => {
                    at = point(&mut text);
                    start = at;
                    if moved {
                        self.shape.begin()
                    } else {
                        self.shape.clear()
                    }
                    moved = true;
                    self.push(at);
                    command = if command == b'm' { b'l' } else { b'L' };
                }
                b'L' => {
                    at = point(&mut text);
                    self.push(at);
                }
                b'H' => {
                    at[0] = relative(&mut text, 0);
                    self.push(at);
                }
                b'V' => {
                    at[1] = relative(&mut text, 1);
                    self.push(at);
                }
                b'C' | b'S' => {
                    let near =
                        if command.eq_ignore_ascii_case(&b'C') { point(&mut text) } else { mirrored(at, control) };
                    let far = point(&mut text);
                    let end = point(&mut text);
                    self.cubic([at, near, far, end]);
                    next_control = Some(far);
                    at = end;
                }
                b'Q' | b'T' => {
                    let near =
                        if command.eq_ignore_ascii_case(&b'Q') { point(&mut text) } else { mirrored(at, control) };
                    let end = point(&mut text);
                    self.quadratic([at, near, end]);
                    next_control = Some(near);
                    at = end;
                }
                b'A' => {
                    for _ in 0..5 {
                        number(&mut text);
                    }
                    at = point(&mut text);
                    self.push(at);
                }
                b'Z' => {
                    at = start;
                    self.shape.begin();
                    self.push(at);
                    continue;
                }
                _ => break,
            }
            control = next_control.unwrap_or(at);
            if text.len() == before {
                break;
            }
        }
    }
}

fn mirrored(centre: Point, control: Point) -> Point {
    [0, 1].map(|i| reflect(centre[i], control[i]))
}
