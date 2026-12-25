use alloc::vec::Vec;

use draw::Surface;

use crate::bindings::{SYS_gfx_blit, SYS_gfx_init};
use crate::calls::{ask, call};

#[derive(Debug)]
pub enum Error {
    NoWindow,
    OutOfMemory,
}

pub struct Canvas {
    pixels: Vec<u32>,
    width: usize,
}

impl Canvas {
    pub fn new(width: u16, height: u16) -> Result<Self, Error> {
        if ask(SYS_gfx_init, [width.into(), height.into()]) < 0 {
            return Err(Error::NoWindow);
        }
        let len = usize::from(width) * usize::from(height);
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| Error::OutOfMemory)?;
        pixels.resize(len, 0);
        Ok(Self { pixels, width: width.into() })
    }

    pub fn surface(&mut self) -> Surface<'_> {
        let size = [self.width, self.pixels.len() / self.width];
        Surface::new(&mut self.pixels, size, self.width).expect("a surface of the size of its pixels")
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut [u32]> {
        self.pixels.chunks_exact_mut(self.width)
    }

    pub fn show(&self) {
        // SAFETY: the kernel reads the width times height pixels agreed on in `new`, and `pixels` holds that many.
        unsafe { call(SYS_gfx_blit, [self.pixels.as_ptr().addr() as u64, 0, 0, 0, 0, 0]) };
    }
}
