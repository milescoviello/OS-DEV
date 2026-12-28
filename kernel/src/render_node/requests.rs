use alloc::sync::Arc;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use nvidia::nouveau::{self, Refusal};

use super::{Buffer, Card, Node, PLACE_BYTES, i915};
use crate::descriptors;
use crate::display::virtio_gpu::{self, Transfer};
use crate::linux_calls::errors::*;
use crate::log;
use crate::native_calls::{Plain, read_plain, write_plain};
use crate::nvidia::Started;
use crate::user;

const DRIVER: [&[u8]; 3] = [b"virtio_gpu", b"0", b"virtio GPU (OS-DEV)"];

macro_rules! structures {
    ($($name:ident { $($field:ident: $kind:ty),* $(,)? })*) => {$(
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct $name {
            $($field: $kind),*
        }

        // SAFETY: it holds only numbers.
        unsafe impl Plain for $name {}
    )*};
}

pub(super) use structures;

structures! {
    Version { numbers: [c_int; 4], texts: [Text; 3] }
    Text { room: u64, address: u64 }
    Capability { number: u64, value: u64 }
    Parameter { number: u64, address: u64 }
    Capset { id: u32, version: u32, address: u64, size: u32, unused: u32 }
    Create { description: [u32; 10], handle: u32, resource: u32, size: u32, row_bytes: u32 }
    Information { handle: u32, resource: u32, size: u32, blob: u32 }
    Place { offset: u64, handle: u32, unused: u32 }
    Close { handle: u32, unused: u32 }
    Shared { handle: u32, flags: u32, descriptor: c_int }
    Commands {
        flags: u32,
        size: u32,
        address: u64,
        handles: u64,
        handle_count: u32,
        fence: c_int,
        ring: [u32; 4],
        waits: [u64; 2],
    }
    Copy3d { handle: u32, corner_and_size: [u32; 6], level: u32, offset: u32, row_bytes: u32, layer_bytes: u32 }
    Wait { handle: u32, flags: u32 }
}

const fn request<T>(number: u64, directions: u64) -> u64 {
    directions << 30 | (size_of::<T>() as u64) << 16 | (b'd' as u64) << 8 | number
}

const IN: u64 = 1;
const IN_AND_OUT: u64 = 3;
const VERSION: u64 = request::<Version>(0x00, IN_AND_OUT);
const CLOSE: u64 = request::<Close>(0x09, IN);
const GET_CAPABILITY: u64 = request::<Capability>(0x0C, IN_AND_OUT);
const HANDLE_TO_DESCRIPTOR: u64 = request::<Shared>(0x2D, IN_AND_OUT);
const DESCRIPTOR_TO_HANDLE: u64 = request::<Shared>(0x2E, IN_AND_OUT);
const MAP: u64 = request::<Place>(0x41, IN_AND_OUT);
const RUN: u64 = request::<Commands>(0x42, IN_AND_OUT);
const GET_PARAMETER: u64 = request::<Parameter>(0x43, IN_AND_OUT);
const CREATE: u64 = request::<Create>(0x44, IN_AND_OUT);
const DESCRIBE: u64 = request::<Information>(0x45, IN_AND_OUT);
const COPY_FROM_HOST: u64 = request::<Copy3d>(0x46, IN_AND_OUT);
const COPY_TO_HOST: u64 = request::<Copy3d>(0x47, IN_AND_OUT);
const WAIT: u64 = request::<Wait>(0x48, IN_AND_OUT);
const GET_CAPSET: u64 = request::<Capset>(0x49, IN_AND_OUT);
const START_CONTEXT: u64 = request::<[u64; 2]>(0x4B, IN_AND_OUT);

pub struct Argument(u64);

impl Argument {
    pub fn read<T: Plain>(&self) -> Result<T, Errno> {
        read_plain(self.0).ok_or(EFAULT)
    }

    pub fn write<T: Plain>(&self, value: T) -> Result<(), Errno> {
        write_plain(self.0, value).ok_or(EFAULT)
    }
}

pub fn control(node: &Node, request: u64, argument: u64) -> Result<c_int, Errno> {
    let argument = Argument(argument);
    let result = match node.card {
        Card::Virtio => answer(node, request, &argument),
        Card::Nvidia(card) => answer_as_nouveau(card, request, &argument),
        Card::Intel(card) => i915::answer(node, card, request, &argument),
    };
    report_first(request, result);
    result.map(|()| 0)
}

fn report_first(request: u64, result: Result<(), Errno>) {
    static REPORTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    let number = (request & 0xFF) as usize;
    let bit = 1 << (number % 64);
    if REPORTED[number / 64].fetch_or(bit, Relaxed) & bit == 0 {
        log!("[drm] first request {number:#04x}: {result:?}");
    }
}

fn answer(node: &Node, request: u64, argument: &Argument) -> Result<(), Errno> {
    match request {
        VERSION => tell_version(argument, DRIVER, [0; 3]),
        GET_CAPABILITY => tell_capability(argument),
        GET_PARAMETER => tell_parameter(argument),
        GET_CAPSET => copy_capset(argument),
        CREATE => create(node, argument),
        DESCRIBE => describe(node, argument),
        MAP => place(node, argument),
        CLOSE => close(node, argument),
        HANDLE_TO_DESCRIPTOR => share(node, argument),
        DESCRIPTOR_TO_HANDLE => find_shared(node, argument),
        RUN => run(node, argument),
        COPY_TO_HOST | COPY_FROM_HOST => copy(node, argument, request == COPY_TO_HOST),
        WAIT => wait(node, argument),
        START_CONTEXT => Err(EINVAL),
        _ => Err(ENOTTY),
    }
}

/// Nouveau's requests are known by their numbers alone, because the size of an object's request varies.
fn answer_as_nouveau(card: &Started, request: u64, argument: &Argument) -> Result<(), Errno> {
    const PARAMETER: u64 = 0x40;
    const CREATE_CHANNEL: u64 = 0x42;
    const USE_OBJECT: u64 = 0x47;
    match request & 0xFF {
        0x00 => tell_version(argument, nouveau::DRIVER, nouveau::VERSION),
        PARAMETER => {
            let [number, _]: [u64; 2] = argument.read()?;
            let value = nouveau::parameter(&card.description, card.ids, number).ok_or(EINVAL)?;
            argument.write([number, value])
        }
        USE_OBJECT => use_object(card, (request >> 16 & 0x3FFF) as usize, argument),
        CREATE_CHANNEL => {
            log!("[drm] no channel: the driver does not set up the graphics engine");
            Err(ENODEV)
        }
        _ => Err(ENOSYS),
    }
}

fn use_object(card: &Started, size: usize, argument: &Argument) -> Result<(), Errno> {
    const LEAST: usize = 24;
    let mut room = [0; 512];
    let data = room.get_mut(..size).filter(|data| data.len() >= LEAST).ok_or(EFAULT)?;
    user::read(argument.0, data).then_some(()).ok_or(EFAULT)?;
    nouveau::use_object(&card.description, data).map_err(|refusal| match refusal {
        Refusal::Invalid => EINVAL,
        Refusal::Unknown => ENOSYS,
    })?;
    user::write(argument.0, data).then_some(()).ok_or(EFAULT)
}

pub fn tell_version(argument: &Argument, driver: [&[u8]; 3], numbers: [c_int; 3]) -> Result<(), Errno> {
    let mut version: Version = argument.read()?;
    version.numbers[..3].copy_from_slice(&numbers);
    for (text, bytes) in version.texts.iter_mut().zip(driver) {
        let len = if text.address == 0 || text.room == 0 {
            bytes.len()
        } else {
            let len = bytes.len().min(text.room as usize);
            user::write(text.address, &bytes[..len]).then_some(len).ok_or(EFAULT)?
        };
        text.room = len as u64;
    }
    argument.write(version)
}

pub fn tell_capability(argument: &Argument) -> Result<(), Errno> {
    const SHARES_BUFFERS: u64 = 5;
    const IMPORT_AND_EXPORT: u64 = 3;
    let capability: Capability = argument.read()?;
    let value = if capability.number == SHARES_BUFFERS { IMPORT_AND_EXPORT } else { 0 };
    argument.write(Capability { value, ..capability })
}

fn tell_parameter(argument: &Argument) -> Result<(), Errno> {
    let parameter: Parameter = argument.read()?;
    let value: u64 = match parameter.number {
        1 | 2 => 1,
        3..=6 => 0,
        7 => 1 << virtio_gpu::capset().id,
        _ => return Err(EINVAL),
    };
    write_plain(parameter.address, value).ok_or(EFAULT)
}

fn copy_capset(argument: &Argument) -> Result<(), Errno> {
    const LARGEST: usize = 4096;
    let wanted: Capset = argument.read()?;
    let known = virtio_gpu::capset();
    if wanted.address == 0 || wanted.size == 0 || wanted.id != known.id {
        return Err(EINVAL);
    }
    let size = wanted.size.min(known.bytes) as usize;
    if !user::prepare_write(wanted.address, size as u64) {
        return Err(EFAULT);
    }
    let mut capset = [0; LARGEST];
    let len = virtio_gpu::read_capset(wanted.id, wanted.version, &mut capset[..size.min(LARGEST)]).ok_or(EINVAL)?;
    user::write(wanted.address, &capset[..len]).then_some(()).ok_or(EFAULT)
}

fn create(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let mut wanted: Create = argument.read()?;
    let mut objects = node.objects.lock();
    let context = node.context(&mut objects).ok_or(ENODEV)?;
    let mut buffer = Buffer::new(context, wanted.description).ok_or(EINVAL)?;
    if wanted.size > 0 {
        buffer.add_pages(wanted.size).ok_or(ENOSPC)?;
    }
    let resource = buffer.resource.ok_or(EINVAL)?;
    virtio_gpu::attach_to_context(context, resource).ok_or(EINVAL)?;
    wanted.resource = resource;
    wanted.handle = objects.add(Arc::new(buffer)).ok_or(ENOSPC)?;
    argument.write(wanted)
}

fn describe(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let mut information: Information = argument.read()?;
    let objects = node.objects.lock();
    let buffer = objects.get(information.handle).ok_or(EINVAL)?;
    (information.resource, information.size, information.blob) =
        (buffer.resource.ok_or(EINVAL)?, buffer.bytes() as u32, 0);
    argument.write(information)
}

fn place(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let place: Place = argument.read()?;
    node.objects.lock().get(place.handle).filter(|buffer| buffer.bytes() > 0).ok_or(EINVAL)?;
    argument.write(Place { offset: u64::from(place.handle) * PLACE_BYTES, ..place })
}

pub fn close(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let Close { handle, .. } = argument.read()?;
    node.objects.lock().remove(handle).ok_or(EINVAL)
}

/// Commands are finished before `run` returns, so only the handle is checked.
fn wait(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let Wait { handle, .. } = argument.read()?;
    node.objects.lock().get(handle).map(|_| ()).ok_or(EINVAL)
}

pub fn share(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let shared: Shared = argument.read()?;
    let buffer = node.objects.lock().get(shared.handle).ok_or(EINVAL)?.clone();
    let descriptor = descriptors::programs::add_graphics_buffer(buffer).ok_or(EMFILE)?;
    argument.write(Shared { descriptor, ..shared })
}

pub fn find_shared(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let shared: Shared = argument.read()?;
    let buffer = descriptors::programs::graphics_buffer(shared.descriptor).ok_or(EINVAL)?;
    let mut objects = node.objects.lock();
    let handle = match objects.handle_of(&buffer) {
        Some(handle) => handle,
        None => {
            if let Some(resource) = buffer.resource {
                let context = node.context(&mut objects).ok_or(ENODEV)?;
                virtio_gpu::attach_to_context(context, resource).ok_or(EINVAL)?;
            }
            objects.add(buffer).ok_or(ENOSPC)?
        }
    };
    argument.write(Shared { handle, ..shared })
}

fn run(node: &Node, argument: &Argument) -> Result<(), Errno> {
    const NO_FENCE: c_int = -1;
    let commands: Commands = argument.read()?;
    let context = node.context(&mut node.objects.lock()).ok_or(ENODEV)?;
    if commands.address == 0 || commands.size == 0 {
        return Err(EINVAL);
    }
    let bytes = user::input(commands.address, commands.size as usize).ok_or(EFAULT)?;
    virtio_gpu::submit(context, &bytes).ok_or(EINVAL)?;
    if commands.fence >= 0 { argument.write(Commands { fence: NO_FENCE, ..commands }) } else { Ok(()) }
}

fn copy(node: &Node, argument: &Argument, is_to_host: bool) -> Result<(), Errno> {
    let Copy3d { handle, corner_and_size, level, offset, row_bytes, layer_bytes } = argument.read()?;
    let mut objects = node.objects.lock();
    let resource = objects.get(handle).and_then(|buffer| buffer.resource).ok_or(EINVAL)?;
    let context = node.context(&mut objects).ok_or(ENODEV)?;
    let transfer = Transfer { is_to_host, corner_and_size, offset: offset.into(), level, row_bytes, layer_bytes };
    virtio_gpu::transfer_3d(context, resource, &transfer).ok_or(EINVAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_have_linuxs_numbers() {
        assert_eq!([VERSION, CLOSE, GET_CAPABILITY], [0xC040_6400, 0x4008_6409, 0xC010_640C]);
        assert_eq!([HANDLE_TO_DESCRIPTOR, DESCRIPTOR_TO_HANDLE], [0xC00C_642D, 0xC00C_642E]);
        assert_eq!([MAP, RUN, GET_PARAMETER, CREATE], [0xC010_6441, 0xC040_6442, 0xC010_6443, 0xC038_6444]);
        assert_eq!([DESCRIBE, COPY_FROM_HOST, COPY_TO_HOST], [0xC010_6445, 0xC02C_6446, 0xC02C_6447]);
        assert_eq!([WAIT, GET_CAPSET, START_CONTEXT], [0xC008_6448, 0xC018_6449, 0xC010_644B]);
    }
}
