use alloc::vec::Vec;

use crate::bindings::{sys_gfx_blit, sys_gfx_init};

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
        // SAFETY: takes plain numbers.
        if unsafe { sys_gfx_init(width.into(), height.into()) } < 0 {
            return Err(Error::NoWindow);
        }
        let len = usize::from(width) * usize::from(height);
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| Error::OutOfMemory)?;
        pixels.resize(len, 0);
        Ok(Self { pixels, width: width.into() })
    }

    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut [u32]> {
        self.pixels.chunks_exact_mut(self.width)
    }

    pub fn show(&self) {
        // SAFETY: the kernel reads the width times height pixels agreed on in `new`, and `pixels` holds that many.
        unsafe { sys_gfx_blit(self.pixels.as_ptr().cast()) };
    }
}
