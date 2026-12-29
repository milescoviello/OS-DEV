use alloc::vec::Vec;

use draw::{Layer, Surface};

use crate::text::Text;

pub const LARGE: usize = 44;
pub const MIDDLE: usize = 24;
pub const SMALL: usize = 18;
const SIZES: [usize; 3] = [LARGE, MIDDLE, SMALL];

macro_rules! icons {
    ($($name:ident $tile:literal $symbol:literal)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name),* }

        const DRAWINGS: &[(&str, &str)] = &[$(($tile, $symbol)),*];
    };
}

icons! {
    Apps "" r##"<rect x="2" y="2" width="8.6" height="8.6" rx="2.4" fill="#f0eef6"/><rect x="13.4" y="2" width="8.6" height="8.6" rx="2.4" fill="#f0eef6"/><rect x="2" y="13.4" width="8.6" height="8.6" rx="2.4" fill="#f0eef6"/><rect x="13.4" y="13.4" width="8.6" height="8.6" rx="2.4" fill="#f0eef6"/>"##
    Terminal "#30353d" r##"<path d="M4 6l6 6-6 6M12 19h8" stroke="#e8ecf2" stroke-width="2.4" fill="none"/>"##
    Folder "#e9b44c" r##"<path d="M2 5h8l2 2.500h10v12H2z" fill="#fff"/>"##
    Editor "#4f8ff0" r##"<path d="M5 2h10l5 5v15H5z" fill="#fff"/><path d="M8.500 11h8M8.500 14.500h8M8.500 18h5" stroke="#4f8ff0" stroke-width="1.8" fill="none"/>"##
    Monitor "#3fae7c" r##"<path d="M1 14h5l3-9 5 14 3-8h6" stroke="#fff" stroke-width="2.4" fill="none"/>"##
    Browser "#3a9bd8" r##"<circle cx="12" cy="12" r="9.500" stroke="#fff" stroke-width="1.9" fill="none"/><path d="M2.500 12h19M12 2.500c-6 6-6 13 0 19c6-6 6-13 0-19" stroke="#fff" stroke-width="1.7" fill="none"/>"##
    Calculator "#7d63d8" r##"<path d="M4 7h7M7.500 3.500v7M14 7h7M4.500 14.500l6 6M10.500 14.500l-6 6M14 15.500h7M14 19.500h7" stroke="#fff" stroke-width="2.2" fill="none"/>"##
    Table "#2f9e6e" r##"<path d="M2.500 4h19v16h-19zM2.500 9.500h19M2.500 14.800h19M9 4v16M15.500 4v16" stroke="#fff" stroke-width="1.8" fill="none"/>"##
    Clock "#5a6ee0" r##"<circle cx="12" cy="12" r="9.500" stroke="#fff" stroke-width="2" fill="none"/><path d="M12 6v6.500l4.500 2.500" stroke="#fff" stroke-width="2.200" fill="none"/>"##
    Calendar "#d9566f" r##"<path d="M3 5h18v16H3z" fill="#fff"/><path d="M3 10h18" stroke="#d9566f" stroke-width="1.8"/><path d="M8 2.500v5M16 2.500v5" stroke="#fff" stroke-width="2.200"/><rect x="7" y="13" width="4" height="4" fill="#d9566f"/>"##
    Picture "#c76bb4" r##"<path d="M1 20l7-10 5 7 3-4 7 7z" fill="#fff"/><circle cx="17" cy="6" r="2.800" fill="#fff"/>"##
    Brush "#e07b4a" r##"<path d="M20 2l2 2-10 11-3-3z" fill="#fff"/><path d="M8 13l3 3c0 4-4 6-9 5c2-1 2-2 2-4c0-3 2-4 4-4z" fill="#fff"/>"##
    Music "#b0569e" r##"<path d="M9 18V5l11-2v13" stroke="#fff" stroke-width="2.200" fill="none"/><circle cx="6.500" cy="18.500" r="3" fill="#fff"/><circle cx="17.500" cy="16.500" r="3" fill="#fff"/>"##
    Game "#cf4f62" r##"<rect x="1" y="6" width="22" height="13" rx="6.500" fill="#fff"/><path d="M5 12.500h5M7.500 10v5" stroke="#cf4f62" stroke-width="2"/><circle cx="15.500" cy="14" r="1.500" fill="#cf4f62"/><circle cx="18.500" cy="11" r="1.500" fill="#cf4f62"/>"##
    Demo "#6b55c9" r##"<path d="M12 1l2.600 7.400 7.900.2-6.200 4.800 2.200 7.600L12 16.500 5.500 21l2.200-7.600L1.500 8.600l7.900-.2z" fill="#fff"/>"##
    Tool "#5d7285" r##"<path d="M21 6.500a5.500 5.500 0 0 1-7.500 5.200L6 19.500a2.200 2.200 0 0 1-3.200-3.200l7.800-7.500A5.500 5.500 0 0 1 17.500 3l-3.200 3.400 3.100 3.100z" fill="#fff"/>"##
    Code "#39424e" r##"<path d="M8 5L2 12l6 7M16 5l6 7-6 7" stroke="#7fd1ff" stroke-width="2.400" fill="none"/>"##
    Information "#4b84d8" r##"<circle cx="12" cy="5.500" r="2" fill="#fff"/><path d="M12 10.500V20" stroke="#fff" stroke-width="3.400"/>"##
    Program "#4a4a55" r##"<rect x="3" y="4" width="18" height="16" rx="2.500" stroke="#fff" stroke-width="1.900" fill="none"/><path d="M3 9h18" stroke="#fff" stroke-width="1.900"/>"##
    Restart "" r##"<path d="M19 7.500A8.500 8.500 0 1 0 20.500 13" stroke="#f0eef6" stroke-width="2.200" fill="none"/><path d="M20.500 2v7h-7z" fill="#f0eef6"/>"##
    PowerOff "" r##"<path d="M12 2v10" stroke="#f0eef6" stroke-width="2.300"/><path d="M7 5.200a8.500 8.500 0 1 0 10 0" stroke="#f0eef6" stroke-width="2.200" fill="none"/>"##
    Search "" r##"<circle cx="10" cy="10" r="6.500" stroke="#9b98a8" stroke-width="2.200" fill="none"/><path d="M15 15l6.500 6.500" stroke="#9b98a8" stroke-width="2.400"/>"##
    Wifi "" r##"<path d="M1.500 9a15 15 0 0 1 21 0M5.500 13.200a9.300 9.300 0 0 1 13 0" stroke="#f0eef6" stroke-width="2.200" fill="none"/><circle cx="12" cy="18.500" r="2.300" fill="#f0eef6"/>"##
    NoWifi "" r##"<path d="M1.500 9a15 15 0 0 1 21 0M5.500 13.200a9.300 9.300 0 0 1 13 0" stroke="#6b6877" stroke-width="2.200" fill="none"/><circle cx="12" cy="18.500" r="2.300" fill="#6b6877"/>"##
    Volume "" r##"<path d="M2 9v6h4l6 5V4L6 9z" fill="#f0eef6"/><path d="M15.500 8.500a5 5 0 0 1 0 7M18.500 5.500a9.200 9.200 0 0 1 0 13" stroke="#f0eef6" stroke-width="2" fill="none"/>"##
    Muted "" r##"<path d="M2 9v6h4l6 5V4L6 9z" fill="#9b98a8"/><path d="M15.500 9l6 6M21.500 9l-6 6" stroke="#9b98a8" stroke-width="2" fill="none"/>"##
    Battery "" r##"<rect x="1.500" y="6.500" width="18" height="11" rx="2.500" stroke="#f0eef6" stroke-width="1.900" fill="none"/><rect x="4" y="9" width="11" height="6" fill="#f0eef6"/><rect x="21" y="10" width="2" height="4" fill="#f0eef6"/>"##
}

pub struct Sized {
    side: usize,
    pixels: Vec<u32>,
}

pub struct Picture([Sized; SIZES.len()]);

fn with_alpha(sums: [u32; 4], count: u32) -> u32 {
    let [red, green, blue, alpha] = sums.map(|sum| sum / count.max(1));
    alpha << 24 | red << 16 | green << 8 | blue
}

impl Sized {
    /// The colors of several pixels are only right together when each counts as much as it covers.
    fn new(rgba: &[u8], [width, height]: [usize; 2], side: usize) -> Option<Self> {
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(side * side).ok()?;
        let rows = rgba.as_chunks::<4>().0;
        let part = |index: usize, whole: usize| {
            let start = index * whole / side;
            start..((index + 1) * whole / side).max(start + 1).min(whole)
        };
        for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
            let (mut sums, mut count) = ([0; 4], 0);
            for row in part(y, height) {
                for [red, green, blue, alpha] in &rows[row * width..][part(x, width)] {
                    let alpha = u32::from(*alpha);
                    let colors = [red, green, blue].map(|&color| u32::from(color) * alpha / 255);
                    sums = [sums[0] + colors[0], sums[1] + colors[1], sums[2] + colors[2], sums[3] + alpha];
                    count += 1;
                }
            }
            pixels.push(with_alpha(sums, count));
        }
        Some(Self { side, pixels })
    }

    fn draw(&self, surface: &mut Surface, x: i32, y: i32) {
        let size = [self.side; 2];
        surface.draw_layer(x, y, &Layer { pixels: &self.pixels, size, row: self.side, has_alpha: true });
    }
}

impl Picture {
    pub fn new(rgba: &[u8], size: [usize; 2]) -> Option<Self> {
        (size[0] > 0 && size[1] > 0 && rgba.len() >= size[0] * size[1] * 4).then_some(())?;
        let [large, middle, small] = SIZES.map(|side| Sized::new(rgba, size, side));
        Some(Self([large?, middle?, small?]))
    }

    fn drawn(tile: &str, symbol: &str) -> Option<Self> {
        const SIDE: usize = 176;
        let mut text = Text::<1400>::EMPTY;
        let (tile, start) =
            if tile.is_empty() { ("none", "scale(1)") } else { (tile, "translate(5.300 5.300) scale(.56)") };
        text.add_formatted(format_args!(
            "<svg viewBox=\"0 0 24 24\" width=\"{SIDE}\" height=\"{SIDE}\"><rect width=\"24\" height=\"24\" rx=\"6.2\" \
             fill=\"{tile}\"/><g transform=\"{start}\">{symbol}</g></svg>"
        ));
        let image = image::decode(text.get())?;
        Self::new(&image.rgba, [image.width, image.height])
    }

    pub fn draw(&self, surface: &mut Surface, x: i32, y: i32, side: usize) {
        self.0.iter().filter(|sized| sized.side == side).for_each(|sized| sized.draw(surface, x, y));
    }
}

/// An icon that there was no memory for is left out.
pub struct Icons(Vec<Option<Picture>>);

impl Icons {
    pub fn new() -> Self {
        let mut icons = Vec::new();
        if icons.try_reserve_exact(DRAWINGS.len()).is_ok() {
            icons.extend(DRAWINGS.iter().map(|(tile, symbol)| Picture::drawn(tile, symbol)));
        }
        Self(icons)
    }

    pub fn draw(&self, surface: &mut Surface, icon: Icon, x: i32, y: i32, side: usize) {
        if let Some(Some(picture)) = self.0.get(icon as usize) {
            picture.draw(surface, x, y, side);
        }
    }
}

pub fn ending(name: &[u8]) -> Option<&[u8]> {
    name.iter().rposition(|&byte| byte == b'.').map(|dot| &name[dot + 1..])
}

pub fn of_file(name: &[u8]) -> Icon {
    let mut kind = [0; 4];
    let ending = ending(name).unwrap_or_default();
    let kind = kind.get_mut(..ending.len()).map_or(&[][..], |kind| {
        kind.copy_from_slice(ending);
        kind.make_ascii_uppercase();
        kind
    });
    match kind {
        _ if name.ends_with(b"/") => Icon::Folder,
        b"SVG" | b"PNG" | b"BMP" | b"GIF" | b"JPG" | b"JPE" | b"JPEG" | b"WEBP" => Icon::Picture,
        b"C" | b"H" | b"JS" | b"RS" | b"PY" => Icon::Code,
        b"GZ" | b"TAR" | b"TGZ" | b"ZIP" | b"XZ" => Icon::Tool,
        b"WAV" | b"MP3" | b"OGG" | b"FLAC" => Icon::Music,
        b"ELF" | b"SH" => Icon::Terminal,
        b"NES" | b"GB" => Icon::Game,
        b"HTM" | b"HTML" => Icon::Browser,
        _ => Icon::Editor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn() {
        let icons = Icons::new();
        for (index, picture) in icons.0.iter().enumerate() {
            let covered = |sized: &Sized| sized.pixels.iter().filter(|&&pixel| pixel >> 24 > 128).count();
            let share = picture.as_ref().map(|picture| covered(&picture.0[0]) * 100 / LARGE.pow(2));
            assert!(share.is_some_and(|share| share > 8), "icon {index} covers {share:?} percent");
        }
    }

    #[test]
    fn a_clear_pixel_does_not_change_the_color_next_to_it() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 0].repeat(LARGE / 2).repeat(LARGE);
        let picture = Picture::new(&rgba, [LARGE; 2]).unwrap();
        assert!(picture.0[1].pixels.iter().all(|pixel| pixel >> 8 & 0xFF == 0));
    }

    #[test]
    fn a_file_shows_what_it_is() {
        let icons = [&b"DIR/"[..], b"a.jpeg", b"b.Rs", b"README", b"x.markdown"].map(of_file);
        assert_eq!(icons, [Icon::Folder, Icon::Picture, Icon::Code, Icon::Editor, Icon::Editor]);
    }
}
