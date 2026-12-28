use core::fmt;

use crate::objects::Layout;

pub type End = i32;

pub enum Received {
    Nothing,
    Bytes(usize),
    Closed,
}

/// The client's memory stays for as long as there is a copy of this.
pub trait Memory: Clone {
    fn bytes(&self) -> usize;
    fn room(&self) -> usize;
    fn word(&self, start: usize) -> u32;

    /// A picture that a graphics card drew is only in the card's memory until somebody fetches it.
    fn fetch(&self, _: &Layout) {}

    fn is_a_copy(&self) -> bool {
        false
    }
}

pub trait Host {
    type Memory: Memory;

    fn accept(&mut self) -> Option<End>;
    fn receive(&mut self, end: End, out: &mut [u8]) -> Received;
    fn send(&mut self, end: End, bytes: &[u8]) -> usize;
    fn close(&mut self, end: End);
    fn process(&self, end: End) -> i32;
    fn take_memory(&mut self, end: End) -> Option<Self::Memory>;
    fn take_graphics_buffer(&mut self, end: End) -> Option<Self::Memory>;
    fn give_memory(&mut self, end: End, name: &str, bytes: &[u8]) -> bool;

    fn ms(&self) -> u64;
    fn cycles(&self) -> u64;
    fn screen_size(&self) -> [u32; 2];
    /// How the pixels of a graphics buffer lie, as `drm_fourcc.h` numbers it. None without a graphics card.
    fn buffer_layout(&self) -> Option<[u32; 2]>;
    fn log(&self, line: fmt::Arguments);
}
