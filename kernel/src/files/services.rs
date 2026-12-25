use super::{Error, FileSystem, Path, Result};
use crate::bindings::{netfs_read, netfs_write};
use crate::ipc::board::{self, COUNTERS, FLAGS, MAILBOXES};
use crate::{bpf, pci, user_files};

const SMALLEST_NUMBER: usize = 2;

type Read = fn(&Path, u64, &mut [u8]) -> Option<usize>;
type Write = fn(&Path, &[u8]) -> Option<usize>;

pub struct Service {
    prefix: &'static [u8],
    has_names: bool,
    read: Read,
    write: Write,
    is_ready: fn(&Path) -> bool,
}

impl Service {
    const fn new(prefix: &'static [u8]) -> Self {
        Self { prefix, has_names: true, read: |_, _, _| None, write: |_, _| None, is_ready: |_| true }
    }
}

fn read_connection(name: &Path, out: &mut [u8]) -> Option<usize> {
    // SAFETY: the path is a C string, and `out` is as large as the size passed with it.
    let len = unsafe { netfs_read(name.as_c().as_ptr(), out.as_mut_ptr().cast(), out.len() as u64) };
    usize::try_from(len).ok()
}

fn write_connection(name: &Path, data: &[u8]) -> Option<usize> {
    // SAFETY: the path is a C string, and the data is as long as the size passed with it.
    let len = unsafe { netfs_write(name.as_c().as_ptr(), data.as_ptr().cast(), data.len() as u64) };
    usize::try_from(len).ok()
}

static SERVICES: [Service; 8] = [
    Service {
        read: |name, _, out| board::read(&MAILBOXES, name.bytes(), out),
        write: |name, data| board::write(&MAILBOXES, name.bytes(), data),
        is_ready: |name| board::is_ready(&MAILBOXES, name.bytes()),
        ..Service::new(b"/ipc")
    },
    Service {
        read: |name, _, out| (out.len() >= SMALLEST_NUMBER).then(|| board::read(&FLAGS, name.bytes(), out))?,
        write: |name, data| board::write(&FLAGS, name.bytes(), data),
        is_ready: |name| board::is_ready(&FLAGS, name.bytes()),
        ..Service::new(b"/notify")
    },
    Service {
        read: |name, _, out| (out.len() >= SMALLEST_NUMBER).then(|| board::read(&COUNTERS, name.bytes(), out))?,
        write: |name, data| board::write(&COUNTERS, name.bytes(), data),
        is_ready: |name| board::is_ready(&COUNTERS, name.bytes()),
        ..Service::new(b"/event")
    },
    Service { read: |name, _, out| read_connection(name, out), write: write_connection, ..Service::new(b"/net/tcp") },
    Service { read: |name, _, out| board::sleep_and_tick(name.bytes(), out), ..Service::new(b"/timer") },
    Service { read: |name, _, out| user_files::read(name.bytes(), out), ..Service::new(b"/fan") },
    Service {
        has_names: false,
        read: |name, offset, out| pci::files::read(name.bytes(), offset, out),
        ..Service::new(b"/pci")
    },
    Service {
        has_names: false,
        write: |name, data| (name.bytes().is_empty() && bpf::load(data)).then_some(data.len()),
        ..Service::new(b"/bpf")
    },
];

pub fn find(path: &[u8]) -> Option<(&'static Service, &[u8])> {
    SERVICES.iter().find_map(|service| {
        let rest = match path.strip_prefix(service.prefix)? {
            [b'/', rest @ ..] => rest,
            rest => Some(rest).filter(|rest| rest.is_empty())?,
        };
        (!service.has_names || !rest.is_empty()).then_some((service, rest))
    })
}

impl FileSystem for Service {
    fn read(&self, name: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        (self.read)(name, offset, out).ok_or(Error::Failed)
    }

    fn write(&self, name: &Path, data: &[u8]) -> Result<usize> {
        (self.write)(name, data).ok_or(Error::Failed)
    }

    fn is_ready(&self, name: &Path) -> bool {
        (self.is_ready)(name)
    }
}
