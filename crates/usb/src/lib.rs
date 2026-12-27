#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod descriptor;
pub mod handover;
pub mod hid;
pub mod hub;
pub mod mass_storage;
pub mod request;
pub mod video;

pub enum Data<'a> {
    None,
    FromDevice(&'a mut [u8]),
    ToDevice(&'a [u8]),
}

impl Data<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::None => 0,
            Self::FromDevice(out) => out.len(),
            Self::ToDevice(data) => data.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_from_device(&self) -> bool {
        matches!(self, Self::FromDevice(_))
    }
}
