mod fixed;
mod markup;
mod outline;
mod paint;
mod raster;
mod transform;

use alloc::vec::Vec;
use core::ops::Range;

use crate::Image;
use fixed::{Fixed, ONE, SHIFT, is_space, mul_unlimited, number, whole_number};
use markup::{Tag, Tags, find_definition};
use paint::{Gradients, Paint, Style, opacity};
use raster::{Canvas, Shape, View};
use transform::Matrix;

const MAX_SIDE: i32 = 512;
const MAX_GROUPS: usize = 16;
const MAX_REUSE: usize = 4;
const MAX_TEXT: usize = 511;
const HEAD: usize = 512;

fn starts_with(text: &[u8], word: &[u8]) -> bool {
    text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
}

pub fn looks_like_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(HEAD)];
    let is_padding = |byte: &&u8| b" \t\r\n\xEF\xBB\xBF".contains(byte);
    let text = &head[head.iter().take_while(is_padding).count()..];
    let is_html = starts_with(text, b"<html")
        || text.strip_prefix(b"<!").is_some_and(|text| {
            starts_with(&text[text.iter().take_while(|byte| b" \t".contains(byte)).count()..], b"doctype")
        });
    !is_html && head.windows(4).any(|word| word.eq_ignore_ascii_case(b"<svg"))
}

fn root(text: &[u8]) -> Option<Tag<'_>> {
    let is_root = |start: &usize| {
        starts_with(&text[*start..], b"<svg")
            && text.get(start + 4).is_none_or(|&byte| is_space(byte) || b">/".contains(&byte))
    };
    let start = (0..text.len()).find(is_root)?;
    let body = &text[start + 4..];
    let len = body.iter().position(|&byte| byte == b'>').unwrap_or(body.len());
    let end = text.len().min(start + 4 + len + 1);
    Some(Tag { name: b"svg", closes: false, body: &body[..len], start, end })
}

fn view(root: &Tag) -> Option<View> {
    let side = |name| root.attribute(name, 127).map(whole_number).filter(|&side| side > 0);
    let given = [side(b"width"), side(b"height")];
    let mut text = root.attribute(b"viewBox", 127).unwrap_or_default();
    let [left, top, width, height] = [(); 4].map(|()| number(&mut text));
    let view_box = (width > 0 && height > 0).then_some([width, height]);

    let mut size = [0; 2];
    for i in 0..2 {
        size[i] = given[i].or_else(|| Some(view_box?[i]))? >> SHIFT;
        if size[i] <= 0 {
            return None;
        }
        size[i] = size[i].min(MAX_SIDE);
    }
    Some(match view_box {
        Some(view_box) => View {
            size,
            origin: [left, top],
            scale: [0, 1].map(|i| ((i64::from(size[i]) << (2 * SHIFT)) / i64::from(view_box[i])) as Fixed),
        },
        None => View { size, origin: [0; 2], scale: [ONE; 2] },
    })
}

#[derive(Clone, Copy)]
struct State {
    matrix: Matrix,
    style: Style,
}

struct Renderer<'a> {
    text: &'a [u8],
    gradients: Gradients<'a>,
    canvas: Canvas,
    shape: Shape,
    state: State,
    groups: Vec<State>,
    depth: usize,
}

impl<'a> Renderer<'a> {
    fn open_group(&mut self, tag: &Tag) {
        if self.groups.len() < MAX_GROUPS {
            self.groups.push(self.state);
            if let Some(transform) = tag.attribute(b"transform", 255) {
                self.state.matrix = self.state.matrix.then(Matrix::parse(transform));
            }
            self.state.style = self.state.style.inherited_by(tag, &self.gradients);
            self.state.style.alpha = self.state.style.alpha * opacity(tag, b"opacity") / 255;
        }
        self.depth += 1;
    }

    fn close_group(&mut self) {
        let Some(depth) = self.depth.checked_sub(1) else { return };
        self.depth = depth;
        if depth < MAX_GROUPS
            && let Some(state) = self.groups.pop()
        {
            self.state = state;
        }
    }

    fn reuse(&mut self, tag: &Tag, nesting: usize) {
        let link = tag.attribute(b"href", 127).or_else(|| tag.attribute(b"xlink:href", 127));
        let id = link.map(|link| link.strip_prefix(b"#").unwrap_or(link)).filter(|id| !id.is_empty());
        let Some(region) = id.and_then(|id| find_definition(self.text, id)) else { return };
        let matrix = self.state.matrix;
        self.state.matrix = matrix.then(Matrix::translation(length(tag, b"x"), length(tag, b"y")));
        self.render(region, nesting + 1);
        self.state.matrix = matrix;
    }

    fn render(&mut self, region: Range<usize>, nesting: usize) {
        let mut in_definitions = false;
        for tag in Tags::new(&self.text[..region.end], region.start) {
            let is_symbol = tag.is(b"symbol");
            if tag.is(b"defs") || is_symbol && nesting == 0 {
                in_definitions = !tag.closes;
            } else if tag.is(b"svg") && tag.closes {
                break;
            } else if in_definitions {
            } else if tag.is(b"g") || is_symbol {
                if tag.closes {
                    self.close_group();
                } else if !tag.is_empty() {
                    self.open_group(&tag);
                }
            } else if tag.closes {
            } else if tag.is(b"use") {
                if nesting < MAX_REUSE {
                    self.reuse(&tag, nesting);
                }
            } else {
                let matrix = self.state.matrix;
                if let Some(transform) = tag.attribute(b"transform", 255) {
                    self.state.matrix = matrix.then(Matrix::parse(transform));
                }
                self.draw(&tag, region.end);
                self.state.matrix = matrix;
            }
        }
    }

    fn draw(&mut self, tag: &Tag, end: usize) {
        let mut style = self.state.style.of_shape(tag, &self.gradients);
        if tag.is(b"text") {
            return self.draw_text(tag, end, style.fill);
        }
        let mut outline =
            outline::Outline { shape: &mut self.shape, matrix: self.state.matrix, view: self.canvas.view };
        let Some(kind) = outline.trace(tag) else { return };
        if tag.is(b"line") && !style.stroke.visible {
            style.stroke = Paint::BLACK;
        }
        if kind.is_filled {
            let (low, high) = self.shape.bounds();
            let ramp = self.gradients.ramp(style.fill, low, high, &self.canvas.view);
            self.canvas.fill(&self.shape, style.fill, ramp.as_ref());
        }
        let width = mul_unlimited(style.stroke_width, self.canvas.view.scale[0]);
        self.canvas.stroke(&self.shape, style.stroke, width, kind.is_closed);
    }

    fn draw_text(&mut self, tag: &Tag, end: usize, paint: Paint) {
        let style = tag.attribute(b"style", 255).unwrap_or_default();
        let size = tag.attribute(b"font-size", 63).or_else(|| markup::style(style, b"font-size", 31));
        let (x, y) = self.state.matrix.apply(length(tag, b"x"), length(tag, b"y"));
        let text = self.text[tag.end..end].iter().take_while(|&&byte| byte != b'<').take(MAX_TEXT);
        let text = text.map(|&byte| if b"\n\t\r".contains(&byte) { b' ' } else { byte });
        self.canvas.text(text, [x, y], size.map_or(16 * ONE, whole_number), paint);
    }
}

fn length(tag: &Tag, name: &[u8]) -> Fixed {
    tag.attribute(name, 47).map_or(0, whole_number)
}

pub fn decode(data: &[u8]) -> Option<Image> {
    let root = root(data)?;
    let view = view(&root)?;
    let gradients = Gradients::read(data)?;
    let no_gradients = Gradients::none();
    let mut style = Style::DEFAULT.inherited_by(&root, &no_gradients);
    style.alpha = opacity(&root, b"opacity");
    let mut groups = Vec::new();
    groups.try_reserve_exact(MAX_GROUPS).ok()?;
    let mut renderer = Renderer {
        text: data,
        gradients,
        canvas: Canvas::new(view)?,
        shape: Shape::new()?,
        state: State { matrix: Matrix::IDENTITY, style },
        groups,
        depth: 0,
    };
    renderer.render(root.end..data.len(), 0);
    let mut image = Image::new(view.size[0] as usize, view.size[1] as usize)?;
    image.rgba.copy_from_slice(renderer.canvas.pixels.as_flattened());
    Some(image)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    const SIDE: usize = 80;

    fn covered(content: &str) -> Vec<bool> {
        let text = std::format!("<svg width=\"{SIDE}\" height=\"{SIDE}\">{content}</svg>");
        let image = decode(text.as_bytes()).unwrap();
        image.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[3] > 0).collect()
    }

    fn different(a: &[bool], b: &[bool]) -> usize {
        a.iter().zip(b).filter(|(a, b)| a != b).count()
    }

    #[test]
    fn arcs_make_a_circle() {
        let circle = covered("<circle cx=\"40\" cy=\"40\" r=\"30\"/>");
        for path in [
            "M10 40A30 30 0 0 1 70 40A30 30 0 0 1 10 40z",
            "M10 40a30 30 0 0060 0a30 30 0 00-60 0z",
            "M40 10A30 30 0 1 1 10 40A30 30 0 0 1 40 10z",
            "M10 40A3 3 0 0 1 70 40A3 3 0 0 1 10 40z",
        ] {
            let drawn = covered(&std::format!("<path d=\"{path}\"/>"));
            assert!(different(&circle, &drawn) < 60, "{path}: {} pixels", different(&circle, &drawn));
        }
        let ellipse = covered("<ellipse cx=\"40\" cy=\"40\" rx=\"10\" ry=\"30\"/>");
        let turned = covered("<path d=\"M40 10A30 10 90 0 1 40 70A30 10 90 0 1 40 10z\"/>");
        assert!(different(&ellipse, &turned) < 60, "{} pixels", different(&ellipse, &turned));
    }

    #[test]
    fn all_corners_are_round() {
        let drawn = covered("<rect x=\"10\" y=\"10\" width=\"60\" height=\"60\" rx=\"20\"/>");
        let at = |x: usize, y: usize| drawn[y * SIDE + x];
        assert_eq!([at(12, 12), at(67, 12), at(12, 67), at(67, 67)], [false; 4]);
        assert_eq!([at(17, 17), at(62, 17), at(17, 62), at(62, 62)], [true; 4]);
    }

    #[test]
    fn only_a_closed_path_has_a_line_back() {
        let line =
            |path| covered(&std::format!("<path d=\"{path}\" fill=\"none\" stroke=\"red\" stroke-width=\"4\"/>"));
        let (open, closed) = (line("M10 10L70 40L10 70"), line("M10 10L70 40L10 70z"));
        let beside = 40 * SIDE + 10;
        assert_eq!((open[beside], closed[beside]), (false, true));
    }
}
