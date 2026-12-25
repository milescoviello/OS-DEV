use alloc::vec::Vec;

use crate::host::{Host, Memory};
use crate::objects::Format;
use crate::{Layer, Server};

const SAMPLES: u32 = 32;
const RGB: u32 = 0xFF_FFFF;

pub struct Page {
    pub client: usize,
    pub size: [u32; 2],
    pub layers: usize,
    pub percent: u32,
}

fn color_at<M: Memory>(layers: &[Layer<M>], x: i32, y: i32) -> Option<u32> {
    layers.iter().rev().find_map(|layer| {
        let [right, down] = [x - layer.x, y - layer.y].map(|at| u32::try_from(at).ok());
        let layout = layer.layout;
        let (right, down) = (right.filter(|&at| at < layout.width)?, down.filter(|&at| at < layout.height)?);
        let color = layer.memory.word(layout.start + down as usize * layout.row_bytes as usize + right as usize * 4);
        (layout.format == Format::Xrgb || color >> 24 != 0).then_some(color & RGB)
    })
}

impl<H: Host> Server<H> {
    /// How much of the largest window has the color of a page. The browser's own bars above the page do not count.
    pub fn page_with(&self, color: u32) -> Option<Page> {
        const BARS: u32 = 92;
        const LEAST_WITH_BARS: u32 = 200;
        let client = self.largest()?;
        let size = self.size(client).map(i32::cast_unsigned);
        let mut layers = Vec::new();
        self.visit_layers(client, |layer| layers.push(layer));
        let top = if size[1] > LEAST_WITH_BARS { BARS } else { 0 };
        let places = (0..SAMPLES * SAMPLES).map(|index| {
            let x = index % SAMPLES * size[0] / SAMPLES;
            let y = top + index / SAMPLES * (size[1] - top) / SAMPLES;
            (x as i32, y as i32)
        });
        let hits = places.filter(|&(x, y)| color_at(&layers, x, y) == Some(color & RGB)).count() as u32;
        Some(Page { client, size, layers: layers.len(), percent: hits * 100 / (SAMPLES * SAMPLES) })
    }
}
