use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::CStr;
use core::fmt;
use core::ops::Deref;

use super::{Error, Result};

const MOST_INSIDE: usize = 126;

/// Each step of a system call makes a path, so the usual ones need no memory of the heap.
#[derive(Clone)]
enum Bytes {
    Inside { len: u8, bytes: [u8; MOST_INSIDE] },
    Shared(Arc<Vec<u8>>),
}

#[derive(Clone)]
pub struct Path(Bytes);

impl PartialEq for Path {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Path {}

impl Deref for Path {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.bytes()
    }
}

impl fmt::Display for Path {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.utf8_chunks().try_for_each(|part| out.write_str(part.valid()))
    }
}

impl Path {
    /// With the zero, as in Linux.
    pub const MOST: usize = 4096;
    pub const EMPTY: Self = Self(Bytes::Inside { len: 0, bytes: [0; MOST_INSIDE] });
    const LONGEST_NAME: usize = 255;

    pub fn new(parts: &[&[u8]]) -> Result<Self> {
        let len: usize = parts.iter().map(|part| part.len()).sum();
        if len >= Self::MOST || parts.iter().any(|part| part.contains(&0)) {
            return Err(Error::Failed);
        }
        if len < MOST_INSIDE {
            let mut bytes = [0; MOST_INSIDE];
            let mut rest = &mut bytes[..];
            for part in parts {
                rest.split_off_mut(..part.len()).ok_or(Error::Failed)?.copy_from_slice(part);
            }
            return Ok(Self(Bytes::Inside { len: len as u8, bytes }));
        }
        let mut path = Vec::new();
        path.try_reserve_exact(len + 1).map_err(|_| Error::Failed)?;
        parts.iter().for_each(|part| path.extend_from_slice(part));
        if path.split(|&byte| byte == b'/').any(|name| name.len() > Self::LONGEST_NAME) {
            return Err(Error::Failed);
        }
        path.push(0);
        Ok(Self(Bytes::Shared(Arc::new(path))))
    }

    pub fn inside(directory: &[u8], name: &[u8]) -> Result<Self> {
        let slash: &[u8] = if directory.is_empty() || directory.ends_with(b"/") { b"" } else { b"/" };
        Self::new(&[directory, slash, name])
    }

    fn with_zero(&self) -> &[u8] {
        match &self.0 {
            Bytes::Inside { len, bytes } => &bytes[..=usize::from(*len)],
            Bytes::Shared(path) => path,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        let path = self.with_zero();
        &path[..path.len() - 1]
    }

    pub fn as_c(&self) -> &CStr {
        CStr::from_bytes_with_nul(self.with_zero()).unwrap_or_default()
    }

    pub fn normalized(&self, to: &[u8]) -> Result<Self> {
        let mut path = Vec::new();
        path.try_reserve_exact(self.bytes().len() + to.len() + 1).map_err(|_| Error::Failed)?;
        path.extend_from_slice(self.bytes());
        for name in to.split(|&byte| byte == b'/') {
            match name {
                b"" | b"." => {}
                b".." => path.truncate(path.iter().rposition(|&byte| byte == b'/').unwrap_or(0)),
                _ => {
                    if !path.is_empty() && !path.ends_with(b"/") {
                        path.push(b'/');
                    }
                    path.extend_from_slice(name);
                }
            }
        }
        Self::new(&[&path])
    }

    pub fn hash(&self) -> u32 {
        let hash = self
            .bytes()
            .iter()
            .fold(0x811C_9DC5, |hash: u32, &byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
        hash.max(1)
    }
}
