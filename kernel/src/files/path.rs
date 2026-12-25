use core::ffi::CStr;

use super::{Error, Result};

const SIZE: usize = 256;

/// Always ends with a zero, because the C reads it too.
#[derive(Clone, Copy)]
pub struct Path {
    bytes: [u8; SIZE],
    len: usize,
}

impl Path {
    pub const MOST: usize = SIZE;
    pub const EMPTY: Self = Self { bytes: [0; SIZE], len: 0 };

    pub fn new(parts: &[&[u8]]) -> Result<Self> {
        let mut path = Self::EMPTY;
        parts.iter().try_for_each(|part| path.add(part))?;
        Ok(path)
    }

    fn add(&mut self, part: &[u8]) -> Result<()> {
        let end = self.len + part.len();
        if end >= SIZE || part.contains(&0) {
            return Err(Error::Failed);
        }
        self.bytes[self.len..end].copy_from_slice(part);
        self.len = end;
        Ok(())
    }

    pub fn inside(directory: &[u8], name: &[u8]) -> Result<Self> {
        let slash: &[u8] = if directory.is_empty() || directory.ends_with(b"/") { b"" } else { b"/" };
        Self::new(&[directory, slash, name])
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn as_c(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.bytes).unwrap_or_default()
    }

    pub fn normalized(mut self, to: &[u8]) -> Result<Self> {
        for name in to.split(|&byte| byte == b'/') {
            match name {
                b"" | b"." => {}
                b".." => {
                    let parent = self.bytes().iter().rposition(|&byte| byte == b'/').unwrap_or(0);
                    self.bytes[parent..self.len].fill(0);
                    self.len = parent;
                }
                _ => self = Self::inside(self.bytes(), name)?,
            }
        }
        Ok(self)
    }

    pub fn hash(&self) -> u32 {
        let hash = self
            .bytes()
            .iter()
            .fold(0x811C_9DC5, |hash: u32, &byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
        hash.max(1)
    }
}
