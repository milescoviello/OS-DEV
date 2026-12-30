use super::errors::{EBADF, Errno};
use crate::descriptors::programs::{self as open_files, Sort};
use crate::descriptors::socket_programs;
use crate::files::volumes::{self, device_number, major_and_minor};
use crate::files::{self, Time, Times};
use crate::ipc::terminal;
use crate::native_calls::Plain;
use crate::processes::capabilities::Capability::IgnorePermissions;
use crate::processes::identity::Identity;

const KIND: u32 = 0o170_000;
const DIRECTORY: u32 = 0o040_000;
const LINK: u32 = 0o120_000;
const REGULAR: u32 = 0o100_000;
const CHARACTERS: u32 = 0o020_000;
const DISK_NODE: u32 = 0o060_000;
const PIPE: u32 = 0o010_000;
const SOCKET: u32 = 0o140_000;
const PERMISSIONS: u32 = 0o7777;

const NO_DISK: [u32; 2] = [0, 14];
const BLOCK: u64 = 4096;
const SECTOR: u64 = 512;

#[derive(Clone, Copy)]
pub struct Status {
    mode: u32,
    links: u64,
    pub size: u64,
    inode: u64,
    times: Times,
    device: u64,
    disk: [u32; 2],
    block: u64,
    owners: [u32; 2],
    sectors: Option<u32>,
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

fn shown(time: Time) -> [u64; 2] {
    [time.seconds.cast_unsigned(), time.ns.into()]
}

impl Status {
    const fn made_up(mode: u32, inode: u64) -> Self {
        Self {
            mode,
            links: 1,
            size: 0,
            inode,
            times: Times::NONE,
            device: 0,
            disk: NO_DISK,
            block: BLOCK,
            owners: [0; 2],
            sectors: None,
        }
    }

    pub fn allows(&self, who: &Identity, wanted: u32) -> bool {
        self.is_directory() && who.can(IgnorePermissions) || who.may(self.owners, self.mode, wanted)
    }

    pub fn disk(&self) -> [u32; 2] {
        self.disk
    }

    pub fn owners(&self) -> [u32; 2] {
        self.owners
    }

    pub fn permissions(&self) -> u32 {
        self.mode & PERMISSIONS
    }

    pub fn keeps_files(&self) -> bool {
        const ONLY_OWNERS_REMOVE: u32 = 0o1000;
        self.mode & ONLY_OWNERS_REMOVE != 0
    }

    pub fn group_for_new(&self) -> Option<u32> {
        const HANDS_ON_GROUP: u32 = 0o2000;
        (self.mode & HANDS_ON_GROUP != 0).then_some(self.owners[1])
    }

    pub fn of_link(target: &[u8]) -> Self {
        Self { size: target.len() as u64, ..Self::made_up(LINK | 0o777, 0x4000) }
    }

    pub fn of_path(path: &[u8], follows: bool) -> Result<Self, Errno> {
        if let Some(index) = open_files::terminal_in_path(path) {
            return Ok(Self::of_terminal(index.cast_unsigned()));
        }
        let path = if follows && path == b"/dev/fd" { b"/proc/self/fd" } else { path };
        let (found, name) = files::status(path, follows)?;
        let is_directory = found.is_directory();
        Ok(Self {
            mode: found.mode,
            links: u64::from(found.links).max(if is_directory { 2 } else { 0 }),
            size: if found.mode & KIND == DISK_NODE { 0 } else { found.size },
            inode: files::inode_of(&found, &name).into(),
            times: found.times,
            device: found.device,
            disk: volumes::number_of(name.bytes()),
            block: BLOCK,
            owners: [found.user, found.group],
            sectors: found.sectors,
        })
    }

    /// The same through its path and through an open descriptor, because programs compare the two to find its name.
    fn of_terminal(index: u32) -> Self {
        const PROGRAM_SIDE: u32 = 136;
        const INODE: u64 = 0x5000;
        let numbers = device_number([PROGRAM_SIDE, index]);
        let owner = terminal::owner_of(index as usize);
        let made_up = Self::made_up(CHARACTERS | u32::from(owner.permissions), INODE + u64::from(index));
        Self { device: numbers, block: TERMINAL_BLOCK, owners: [owner.user, owner.group].map(u32::from), ..made_up }
    }

    pub fn of_open(number: i32) -> Result<Self, Errno> {
        const GRAPHICS: [u32; 2] = [226, 128];
        const CAMERA: [u32; 2] = [81, 0];
        const MIXER: [u32; 2] = [116, 0];
        const SPEAKER: [u32; 2] = [116, 16];
        const MICROPHONE: [u32; 2] = [116, 24];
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
                return Self::of_path(path.bytes(), !open_files::is_link_itself(number)).map_err(|_| EBADF);
            }
            Sort::Memory => {
                let size = open_files::memory_size(number).ok_or(EBADF)?;
                Self { size, ..Self::made_up(REGULAR | 0o600, 0x2000 + own) }
            }
            Sort::Console => terminal(CONSOLE, 0),
            Sort::Mixer => device(MIXER, 0o660, 0x3100),
            Sort::Camera => device(CAMERA, 0o660, 0x3110),
            Sort::Usb => {
                let path = open_files::target_of_own(number).ok_or(EBADF)?;
                return Self::of_path(path.bytes(), true).map_err(|_| EBADF);
            }
            Sort::Pcm { records } => {
                device(if records { MICROPHONE } else { SPEAKER }, 0o660, 0x3101 + u64::from(records))
            }
            Sort::Node => device(GRAPHICS, 0o666, 0x3000),
            Sort::Terminal => match open_files::number_on_program_side(number) {
                Some(index) => Self::of_terminal(index.cast_unsigned()),
                None => terminal(NEW_TERMINALS, 0x3000 + own),
            },
            sort => {
                let kind = match sort {
                    Sort::Socket(_) => SOCKET | socket_programs::permissions(number).ok_or(EBADF)?,
                    _ if open_files::is_pipe(number) => PIPE | 0o600,
                    _ => 0o600,
                };
                Self::made_up(kind, open_files::inode(number).ok_or(EBADF)?)
            }
        })
    }

    pub fn is_directory(&self) -> bool {
        self.mode & KIND == DIRECTORY
    }

    pub fn can_be_written(&self) -> bool {
        const BY_ANYBODY: u32 = 0o222;
        self.mode & BY_ANYBODY != 0
    }

    pub fn is_regular(&self) -> bool {
        self.mode & KIND == REGULAR
    }

    pub fn kind_and_number_of_device(&self) -> Option<(bool, u64)> {
        let is_disk = self.mode & KIND == DISK_NODE;
        (is_disk || self.mode & KIND == CHARACTERS).then_some((is_disk, self.device))
    }

    pub fn is_pipe(&self) -> bool {
        self.mode & KIND == PIPE
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn inode(&self) -> u64 {
        self.inode
    }

    fn sectors(&self) -> u64 {
        self.sectors.map_or_else(|| self.size.div_ceil(SECTOR), u64::from)
    }

    pub fn is_link(&self) -> bool {
        self.mode & KIND == LINK
    }

    pub fn stat(&self) -> Stat {
        Stat {
            disk: device_number(self.disk),
            inode: self.inode,
            links: self.links,
            mode: self.mode,
            user: self.owners[0],
            group: self.owners[1],
            unused: 0,
            device: self.device,
            size: self.size,
            block: self.block,
            sectors: self.sectors(),
            read_modified_changed: [self.times.read, self.times.modified, self.times.changed].map(shown),
            unused_at_the_end: [0; 3],
        }
    }

    pub fn statx(&self) -> Statx {
        const EVERYTHING_USUAL: u32 = 0x7FF;
        const TIME_MADE: u32 = 0x800;
        Statx {
            known: EVERYTHING_USUAL | if self.times.made.is_some() { TIME_MADE } else { 0 },
            block: BLOCK as u32,
            attributes: 0,
            links: self.links as u32,
            user: self.owners[0],
            group: self.owners[1],
            mode: self.mode as u16,
            unused: 0,
            inode: self.inode,
            size: self.size,
            sectors: self.sectors(),
            known_attributes: 0,
            read_created_changed_modified: [
                self.times.read,
                self.times.made.unwrap_or_default(),
                self.times.changed,
                self.times.modified,
            ]
            .map(shown),
            device: major_and_minor(self.device),
            disk: self.disk,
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
            times: Times {
                read: Time { seconds: 1, ns: 2 },
                changed: Time { seconds: 3, ns: 4 },
                modified: Time { seconds: -77, ns: 78 },
                made: Some(Time { seconds: 5, ns: 6 }),
            },
            device: device_number([226, 128]),
            ..Status::made_up(REGULAR | 0o644, 9)
        };
        let (stat, statx) = (status.stat(), status.statx());
        // SAFETY: both are numbers without gaps.
        let (stat, statx) =
            unsafe { (core::mem::transmute::<Stat, [u64; 18]>(stat), core::mem::transmute::<Statx, [u64; 32]>(statx)) };
        let modified = [(-77_i64).cast_unsigned(), 78];
        assert_eq!(stat[..11], [14, 9, 1, 0o100_644, 0, 226 << 8 | 128, 1000, 4096, 2, 1, 2]);
        assert_eq!((&stat[11..13], &stat[13..15]), (&modified[..], &[3, 4][..]));
        assert_eq!((statx[2], statx[3]), (1, 0o100_644 << 32));
        assert_eq!((statx[4], statx[5], statx[6]), (9, 1000, 2));
        assert_eq!((&statx[8..14], &statx[14..16]), (&[1, 2, 5, 6, 3, 4][..], &modified[..]));
        assert_eq!((statx[16], statx[17]), (128 << 32 | 226, 14 << 32));
    }
}
