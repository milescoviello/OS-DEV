use super::errors::{EBADF, ENOENT, Errno};
use crate::descriptors::programs::{self as open_files, Sort};
use crate::files;
use crate::native_calls::Plain;

const KIND: u32 = 0o170_000;
const DIRECTORY: u32 = 0o040_000;
const LINK: u32 = 0o120_000;
const REGULAR: u32 = 0o100_000;
const CHARACTERS: u32 = 0o020_000;
const PIPE: u32 = 0o010_000;
const PERMISSIONS: u32 = 0o7777;

const DISK: [u32; 2] = [8, 1];
const BLOCK: u64 = 4096;
const SECTOR: u64 = 512;

#[derive(Clone, Copy)]
pub struct Status {
    mode: u32,
    links: u64,
    pub size: u64,
    inode: u64,
    modified: u64,
    device: u64,
    block: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stat {
    disk: u64,
    inode: u64,
    links: u64,
    mode: u32,
    user: u32,
    group: u32,
    unused: u32,
    device: u64,
    size: u64,
    block: u64,
    sectors: u64,
    read_modified_changed: [[u64; 2]; 3],
    unused_at_the_end: [u64; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Statx {
    known: u32,
    block: u32,
    attributes: u64,
    links: u32,
    user: u32,
    group: u32,
    mode: u16,
    unused: u16,
    inode: u64,
    size: u64,
    sectors: u64,
    known_attributes: u64,
    read_created_changed_modified: [[u64; 2]; 4],
    device: [u32; 2],
    disk: [u32; 2],
    unused_at_the_end: [u64; 14],
}

const _: () = assert!(size_of::<Stat>() == 144 && size_of::<Statx>() == 256);

// SAFETY: a structure of numbers without gaps.
unsafe impl Plain for Stat {}
// SAFETY: as above.
unsafe impl Plain for Statx {}

const TERMINAL_BLOCK: u64 = 1024;

const fn device_number([major, minor]: [u32; 2]) -> u64 {
    (major as u64) << 8 | minor as u64
}

impl Status {
    const fn made_up(mode: u32, inode: u64) -> Self {
        Self { mode, links: 1, size: 0, inode, modified: 0, device: 0, block: BLOCK }
    }

    pub fn of_link(target: &[u8]) -> Self {
        Self { size: target.len() as u64, ..Self::made_up(LINK | 0o777, 0x4000) }
    }

    pub fn of_path(path: &[u8], follows: bool) -> Result<Self, Errno> {
        if let Some(index) = open_files::terminal_in_path(path) {
            return Ok(Self::of_terminal(index.cast_unsigned()));
        }
        let found = files::shown_status(path, follows).ok_or(ENOENT)?;
        let is_directory = found.stx_mode & KIND == DIRECTORY;
        let usual = if is_directory { DIRECTORY | 0o755 } else { REGULAR | 0o644 };
        Ok(Self {
            mode: if found.stx_mode & PERMISSIONS == 0 { usual } else { found.stx_mode },
            links: u64::from(found.stx_nlink).max(if is_directory { 2 } else { 1 }),
            size: found.stx_size,
            inode: found.stx_ino.into(),
            modified: found.stx_mtime,
            device: found.stx_rdev,
            block: BLOCK,
        })
    }

    /// The same through its path and through an open descriptor, because programs compare the two to find its name.
    fn of_terminal(index: u32) -> Self {
        const PROGRAM_SIDE: u32 = 136;
        const INODE: u64 = 0x5000;
        let numbers = device_number([PROGRAM_SIDE, index]);
        let made_up = Self::made_up(CHARACTERS | 0o620, INODE + u64::from(index));
        Self { device: numbers, block: TERMINAL_BLOCK, ..made_up }
    }

    pub fn of_open(number: i32) -> Result<Self, Errno> {
        const GRAPHICS: [u32; 2] = [226, 128];
        const CONSOLE: [u32; 2] = [5, 1];
        const NEW_TERMINALS: [u32; 2] = [5, 2];
        let device = |numbers, permissions, inode| Self {
            device: device_number(numbers),
            ..Self::made_up(CHARACTERS | permissions, inode)
        };
        let terminal = |numbers, inode| Self { block: TERMINAL_BLOCK, ..device(numbers, 0o620, inode) };
        let own = u64::from(number.unsigned_abs());
        Ok(match open_files::sort(number).ok_or(EBADF)? {
            Sort::File => {
                let path = open_files::path_of(number).ok_or(EBADF)?;
                return Self::of_path(path.bytes(), true).map_err(|_| EBADF);
            }
            Sort::Memory => {
                let size = open_files::memory_size(number).ok_or(EBADF)?;
                Self { size, ..Self::made_up(REGULAR | 0o600, 0x2000 + own) }
            }
            Sort::Console => terminal(CONSOLE, 0),
            Sort::Node => device(GRAPHICS, 0o666, 0x3000),
            Sort::Terminal => match open_files::number_on_program_side(number) {
                Some(index) => Self::of_terminal(index.cast_unsigned()),
                None => terminal(NEW_TERMINALS, 0x3000 + own),
            },
            _ => Self::made_up(PIPE | 0o600, 0x1000 + own),
        })
    }

    pub fn is_directory(&self) -> bool {
        self.mode & KIND == DIRECTORY
    }

    pub fn is_link(&self) -> bool {
        self.mode & KIND == LINK
    }

    pub fn stat(&self) -> Stat {
        Stat {
            disk: device_number(DISK),
            inode: self.inode,
            links: self.links,
            mode: self.mode,
            user: 0,
            group: 0,
            unused: 0,
            device: self.device,
            size: self.size,
            block: self.block,
            sectors: self.size.div_ceil(SECTOR),
            read_modified_changed: [[self.modified, 0]; 3],
            unused_at_the_end: [0; 3],
        }
    }

    pub fn statx(&self) -> Statx {
        const EVERYTHING_USUAL: u32 = 0x7FF;
        Statx {
            known: EVERYTHING_USUAL,
            block: BLOCK as u32,
            attributes: 0,
            links: self.links as u32,
            user: 0,
            group: 0,
            mode: self.mode as u16,
            unused: 0,
            inode: self.inode,
            size: self.size,
            sectors: self.size.div_ceil(SECTOR),
            known_attributes: 0,
            read_created_changed_modified: [[self.modified, 0]; 4],
            device: [(self.device >> 8) as u32, (self.device & 0xFF) as u32],
            disk: DISK,
            unused_at_the_end: [0; 14],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_are_where_linux_has_them() {
        let status = Status {
            size: 1000,
            modified: 77,
            device: device_number([226, 128]),
            ..Status::made_up(REGULAR | 0o644, 9)
        };
        let (stat, statx) = (status.stat(), status.statx());
        // SAFETY: both are numbers without gaps.
        let (stat, statx) =
            unsafe { (core::mem::transmute::<Stat, [u64; 18]>(stat), core::mem::transmute::<Statx, [u64; 32]>(statx)) };
        assert_eq!(stat[..11], [0x801, 9, 1, 0o100_644, 0, 226 << 8 | 128, 1000, 4096, 2, 77, 0]);
        assert_eq!((stat[11], stat[13]), (77, 77));
        assert_eq!((statx[2], statx[3]), (1, 0o100_644 << 32));
        assert_eq!((statx[4], statx[5], statx[6]), (9, 1000, 2));
        assert_eq!([statx[8], statx[10], statx[12], statx[14]], [77; 4]);
        assert_eq!((statx[16], statx[17]), (128 << 32 | 226, 1 << 32 | 8));
    }
}
