use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;

use super::requests::{Argument, close, find_shared, share, structures, tell_capability, tell_version};
use super::{Buffer, Node, PLACE_BYTES};
use crate::intel::{Context, Started};
use crate::linux_calls::errors::*;
use crate::lock::with_interrupts;
use crate::mappings::programs::ANYWHERE;
use crate::mappings::{self, READ, WRITE};
use crate::native_calls::{Plain, read_plain, write_plain};
use crate::processes::Process;
use crate::user;

const DRIVER: [&[u8]; 3] = [b"i915", b"20201103", b"Intel Graphics (OS-DEV)"];
const VERSION: [c_int; 3] = [1, 6, 0];
const SPACE: u64 = 2 << 30;
const MOST_OBJECTS: usize = 8192;
const MOST_RELOCATIONS: usize = 1 << 16;

#[derive(Default)]
pub struct Client {
    contexts: Vec<Option<Context>>,
    fences: Vec<Option<bool>>,
    stops: u32,
}

structures! {
    Parameter { number: c_int, unused: u32, address: u64 }
    Create { size: u64, handle: u32, unused: u32 }
    Move { handle: u32, unused: u32, offset: u64, size: u64, address: u64 }
    Map { handle: u32, unused: u32, offset: u64, size: u64, address: u64, flags: u64 }
    Place { handle: u32, unused: u32, offset: u64 }
    Pair { first: u32, second: u32 }
    Triple { first: u32, second: u32, third: u32 }
    SetTiling { handle: u32, mode: u32, row_bytes: u32, swizzle: u32 }
    ContextParameter { context: u32, size: u32, number: u64, value: u64 }
    Stops { context: u32, flags: u32, all: u32, active: u32, waiting: u32, unused: u32 }
    Register { offset: u64, value: u64 }
    Wait { handles: u64, until_ns: i64, count: u32, flags: u32, first: u32, unused: u32 }
    Batch {
        objects: u64,
        object_count: u32,
        start: u32,
        len: u32,
        unused: [u32; 2],
        fence_count: u32,
        fences: u64,
        flags: u64,
        context: u64,
        descriptors: u64,
    }
    Object { handle: u32, relocation_count: u32, relocations: u64, align: u64, offset: u64, flags: u64, more: [u64; 2] }
    Relocation { target: u32, delta: u32, offset: u64, presumed: u64, domains: [u32; 2] }
}

fn add<T>(list: &mut Vec<Option<T>>, new: T) -> Result<u32, Errno> {
    const MOST: usize = 4096;
    let index = list.iter().position(Option::is_none).unwrap_or(list.len());
    if index == list.len() {
        (index < MOST && list.try_reserve(1).is_ok()).then_some(()).ok_or(ENOSPC)?;
        list.push(None);
    }
    list[index] = Some(new);
    Ok(index as u32 + 1)
}

fn place<T>(list: &mut [Option<T>], number: u32) -> Result<&mut Option<T>, Errno> {
    let index = (number as usize).checked_sub(1).ok_or(ENOENT)?;
    list.get_mut(index).filter(|place| place.is_some()).ok_or(ENOENT)
}

pub fn answer(node: &Node, card: &'static Started, request: u64, argument: &Argument) -> Result<(), Errno> {
    match request & 0xFF {
        0x00 => tell_version(argument, DRIVER, VERSION),
        0x09 => {
            let handle = argument.read::<Pair>()?.first;
            forget(node, &buffer(node, handle)?);
            close(node, argument)
        }
        0x0C => tell_capability(argument),
        0x2D => share(node, argument),
        0x2E => find_shared(node, argument),
        0x46 => tell_parameter(card, argument),
        0x57 => argument.write(Pair { second: 0, ..checked::<Pair>(node, argument, |pair| pair.first)? }),
        // Every batch is over when its request returns.
        0x58 => Ok(()),
        0x5B => create(node, argument),
        0x5C | 0x5D => copy(node, argument, request & 0xFF == 0x5D),
        0x5E => map(node, argument),
        0x5F => checked::<Triple>(node, argument, |domain| domain.first).map(|_| ()),
        0x60 => argument.read::<c_int>().and_then(|handle| buffer(node, handle.cast_unsigned())).map(|_| ()),
        0x61 => set_tiling(node, card, argument),
        0x62 => tell_tiling(node, card, argument),
        0x63 => argument.write([SPACE; 2]),
        0x64 => find_place(node, argument),
        0x66 => argument.write(Triple { third: 1, ..checked::<Triple>(node, argument, |advice| advice.first)? }),
        0x69 => run(node, card, argument),
        0x6C => checked::<Create>(node, argument, |wait| wait.size as u32).map(|_| ()),
        0x6D => {
            let context = Context::new(card.card).ok_or(ENOMEM)?;
            let number = add(&mut node.client.lock().contexts, context)?;
            argument.write(Pair { first: number, second: 0 })
        }
        0x6E => {
            let number = argument.read::<Pair>()?.first;
            let context = place(&mut node.client.lock().contexts, number)?.take();
            card.end(context.ok_or(ENOENT)?);
            Ok(())
        }
        0x6F => checked::<Pair>(node, argument, |caching| caching.first).map(|_| ()),
        0x70 => argument.write(Pair { second: 1, ..checked::<Pair>(node, argument, |caching| caching.first)? }),
        0x71 => read_register(card, argument),
        0x72 => {
            let stops = argument.read::<Stops>()?;
            let count = node.client.lock().stops;
            argument.write(Stops { all: count, active: count, waiting: 0, ..stops })
        }
        0x74 => tell_context_parameter(argument),
        0x75 => set_context_parameter(argument),
        0xBF => {
            const IS_DONE: u32 = 1;
            let wanted = argument.read::<Pair>()?;
            let first = add(&mut node.client.lock().fences, wanted.second & IS_DONE != 0)?;
            argument.write(Pair { first, ..wanted })
        }
        0xC0 => {
            let number = argument.read::<Pair>()?.first;
            place(&mut node.client.lock().fences, number).map(|place| *place = None)
        }
        0xC3 => wait_for_fences(node, argument),
        0xC4 | 0xC5 => {
            let list = argument.read::<Create>()?;
            change_fences(node, list.size, list.handle, |fence| *fence = request & 0xFF == 0xC5)
        }
        _ => Err(EINVAL),
    }
}

fn buffer(node: &Node, handle: u32) -> Result<Arc<Buffer>, Errno> {
    node.objects.lock().get(handle).cloned().ok_or(ENOENT)
}

fn checked<T: Plain>(node: &Node, argument: &Argument, handle: impl Fn(&T) -> u32) -> Result<T, Errno> {
    let value = argument.read()?;
    buffer(node, handle(&value))?;
    Ok(value)
}

fn forget(node: &Node, buffer: &Arc<Buffer>) {
    node.client.lock().contexts.iter_mut().flatten().for_each(|context| context.forget(buffer));
}

fn tell_parameter(card: &Started, argument: &Argument) -> Result<(), Errno> {
    let parameter: Parameter = argument.read()?;
    let value: c_int = match parameter.number {
        4 => (card.card.device.read(0) >> 16) as c_int,
        32 => (card.card.device.read(8) & 0xFF) as c_int,
        6 => 32,
        5 | 9 | 12 | 13 | 15..=17 | 19 | 21 | 25 | 26 | 29 | 30 | 35 | 43 | 46..=49 | 52 => 1,
        10 | 11 | 14 | 20 | 22..=24 | 27 | 28 | 31 | 36..=39 | 41 | 42 | 44 | 45 | 50 => 0,
        18 => 2,
        33 => 1,
        34 => 10,
        40 => 4,
        51 => 12_500_000,
        _ => return Err(EINVAL),
    };
    write_plain(parameter.address, value).ok_or(EFAULT)
}

fn create(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let wanted: Create = argument.read()?;
    if wanted.size == 0 || wanted.size > PLACE_BYTES {
        return Err(if wanted.size == 0 { EINVAL } else { E2BIG });
    }
    let buffer = with_interrupts(|| Buffer::in_memory(wanted.size as u32)).ok_or(ENOMEM)?;
    let size = buffer.bytes();
    let handle = node.objects.lock().add(Arc::new(buffer)).ok_or(ENOSPC)?;
    argument.write(Create { size, handle, unused: 0 })
}

fn copy(node: &Node, argument: &Argument, is_to_buffer: bool) -> Result<(), Errno> {
    let Move { handle, offset, size, address, .. } = argument.read()?;
    let buffer = buffer(node, handle)?;
    offset.checked_add(size).filter(|&end| end <= buffer.bytes()).ok_or(EINVAL)?;
    let mut done = 0;
    while done < size {
        let mut part = [0; 512];
        let part = &mut part[..(size - done).min(512) as usize];
        if is_to_buffer {
            user::read(address + done, part).then_some(()).ok_or(EFAULT)?;
            buffer.write(offset + done, part);
        } else {
            buffer.read(offset + done, part);
            user::write(address + done, part).then_some(()).ok_or(EFAULT)?;
        }
        done += part.len() as u64;
    }
    Ok(())
}

fn map(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let wanted: Map = argument.read()?;
    let buffer = buffer(node, wanted.handle)?;
    let end = wanted.offset.checked_add(wanted.size).ok_or(EINVAL)?;
    if wanted.offset != 0 || end > buffer.bytes() {
        return Err(EINVAL);
    }
    let process = Process::current().ok_or(ESRCH)?;
    let place = u64::from(wanted.handle) * PLACE_BYTES;
    let start = mappings::map_graphics(process, ANYWHERE, node, wanted.size, place, READ | WRITE).ok_or(ENOMEM)?;
    argument.write(Map { address: start, ..wanted })
}

/// The program undoes the tiling itself: a window that does it for the CPU needs the aperture.
fn find_place(node: &Node, argument: &Argument) -> Result<(), Errno> {
    let place: Place = checked(node, argument, |place: &Place| place.handle)?;
    argument.write(Place { offset: u64::from(place.handle) * PLACE_BYTES, ..place })
}

const TILED_IN_ROWS: u32 = 1;
const TILED_IN_COLUMNS: u32 = 2;

fn swizzle(card: &Started, mode: u32) -> u32 {
    const BIT_9: u32 = 1;
    const BITS_9_AND_10: u32 = 2;
    match mode {
        TILED_IN_ROWS if card.swizzles() => BITS_9_AND_10,
        TILED_IN_COLUMNS if card.swizzles() => BIT_9,
        _ => 0,
    }
}

fn set_tiling(node: &Node, card: &Started, argument: &Argument) -> Result<(), Errno> {
    let wanted: SetTiling = argument.read()?;
    if wanted.mode > TILED_IN_COLUMNS {
        return Err(EINVAL);
    }
    buffer(node, wanted.handle)?.set_tiling(wanted.mode);
    argument.write(SetTiling { swizzle: swizzle(card, wanted.mode), ..wanted })
}

fn tell_tiling(node: &Node, card: &Started, argument: &Argument) -> Result<(), Errno> {
    let asked: SetTiling = argument.read()?;
    let mode = buffer(node, asked.handle)?.tiling();
    let swizzle = swizzle(card, mode);
    argument.write(SetTiling { handle: asked.handle, mode, row_bytes: swizzle, swizzle })
}

fn read_register(card: &Started, argument: &Argument) -> Result<(), Errno> {
    const TIME: u64 = 0x2358;
    let wanted: Register = argument.read()?;
    if wanted.offset & !7 != TIME {
        return Err(EINVAL);
    }
    argument.write(Register { value: card.time(), ..wanted })
}

fn tell_context_parameter(argument: &Argument) -> Result<(), Errno> {
    const SPACE_SIZE: u64 = 3;
    let asked: ContextParameter = argument.read()?;
    if asked.number != SPACE_SIZE {
        return Err(EINVAL);
    }
    argument.write(ContextParameter { value: SPACE, size: 0, ..asked })
}

/// A context starts anew after a batch that stopped the engine, whatever a program wants to happen then.
fn set_context_parameter(argument: &Argument) -> Result<(), Errno> {
    const GOES_ON_AFTER_A_STOP: u64 = 8;
    match argument.read::<ContextParameter>()?.number {
        GOES_ON_AFTER_A_STOP => Ok(()),
        _ => Err(EINVAL),
    }
}

fn change_fences(node: &Node, handles: u64, count: u32, change: impl Fn(&mut bool)) -> Result<(), Errno> {
    let mut client = node.client.lock();
    for index in 0..u64::from(count.min(MOST_OBJECTS as u32)) {
        let number = read_plain::<c_int>(handles + index * 4).ok_or(EFAULT)?.cast_unsigned();
        place(&mut client.fences, number)?.as_mut().into_iter().for_each(&change);
    }
    Ok(())
}

fn wait_for_fences(node: &Node, argument: &Argument) -> Result<(), Errno> {
    const FOR_ALL: u32 = 1;
    let wait: Wait = argument.read()?;
    let mut client = node.client.lock();
    let mut first = None;
    let mut count = 0;
    for index in 0..wait.count.min(MOST_OBJECTS as u32) {
        let number = read_plain::<c_int>(wait.handles + u64::from(index) * 4).ok_or(EFAULT)?.cast_unsigned();
        if *place(&mut client.fences, number)? == Some(true) {
            first = first.or(Some(index));
            count += 1;
        }
    }
    drop(client);
    let is_over = if wait.flags & FOR_ALL != 0 { count == wait.count } else { first.is_some() };
    is_over.then_some(()).ok_or(ETIME)?;
    argument.write(Wait { first: first.unwrap_or(0), ..wait })
}

const NEEDS_NO_RELOCATIONS: u64 = 1 << 11;
const TARGETS_ARE_PLACES: u64 = 1 << 12;
const BATCH_IS_FIRST: u64 = 1 << 18;
const HAS_FENCES: u64 = 1 << 19;
const RESETS_STREAMS: u64 = 1 << 8;

struct List {
    start: u64,
    objects: Vec<(Object, Arc<Buffer>, u64)>,
    targets_are_places: bool,
}

impl List {
    fn read(node: &Node, batch: &Batch, context: &mut Context) -> Result<Self, Errno> {
        const FIXED: u64 = 1 << 4;
        let count = batch.object_count as usize;
        if !(1..=MOST_OBJECTS).contains(&count) {
            return Err(EINVAL);
        }
        let mut objects = Vec::new();
        objects.try_reserve_exact(count).map_err(|_| ENOMEM)?;
        for index in 0..count as u64 {
            let object: Object = read_plain(batch.objects + index * size_of::<Object>() as u64).ok_or(EFAULT)?;
            if object.flags & FIXED != 0 {
                return Err(EINVAL);
            }
            let buffer = buffer(node, object.handle)?;
            let address = context.address_of(&buffer, object.align).ok_or(ENOSPC)?;
            objects.push((object, buffer, address));
        }
        Ok(Self { start: batch.objects, objects, targets_are_places: batch.flags & TARGETS_ARE_PLACES != 0 })
    }

    fn address_of(&self, target: u32) -> Option<u64> {
        if self.targets_are_places {
            return self.objects.get(target as usize).map(|(.., address)| *address);
        }
        self.objects.iter().find(|(object, ..)| object.handle == target).map(|(.., address)| *address)
    }

    fn is_where_it_was(&self) -> bool {
        self.objects.iter().all(|(object, _, address)| object.offset == *address)
    }

    fn relocate(&self) -> Result<(), Errno> {
        const PRESUMED_AT: u64 = 16;
        for (object, buffer, _) in &self.objects {
            if object.relocation_count as usize > MOST_RELOCATIONS {
                return Err(EINVAL);
            }
            for index in 0..u64::from(object.relocation_count) {
                let at = object.relocations + index * size_of::<Relocation>() as u64;
                let relocation: Relocation = read_plain(at).ok_or(EFAULT)?;
                let address = self.address_of(relocation.target).ok_or(ENOENT)?;
                if relocation.presumed == address {
                    continue;
                }
                let is_inside = relocation.offset.checked_add(4).is_some_and(|end| end <= buffer.bytes());
                (is_inside && relocation.offset.is_multiple_of(4)).then_some(()).ok_or(EINVAL)?;
                let value = (address as u32).wrapping_add(relocation.delta);
                buffer.write(relocation.offset, &value.to_le_bytes());
                write_plain(at + PRESUMED_AT, address).ok_or(EFAULT)?;
            }
        }
        Ok(())
    }

    fn tell_addresses(&self) -> Result<(), Errno> {
        const OFFSET_AT: u64 = 24;
        for (index, (object, _, address)) in (0..).zip(&self.objects) {
            if object.offset != *address {
                write_plain(self.start + index * size_of::<Object>() as u64 + OFFSET_AT, *address).ok_or(EFAULT)?;
            }
        }
        Ok(())
    }
}

fn run(node: &Node, card: &Started, argument: &Argument) -> Result<(), Errno> {
    const ENGINE: u64 = 0x3F;
    const ALREADY_IN_MEMORY: u64 = 1 << 10;
    const KNOWN: u64 = NEEDS_NO_RELOCATIONS
        | TARGETS_ARE_PLACES
        | BATCH_IS_FIRST
        | HAS_FENCES
        | RESETS_STREAMS
        | ALREADY_IN_MEMORY
        | ENGINE;
    let batch: Batch = argument.read()?;
    if batch.flags & !KNOWN != 0 || batch.flags & ENGINE > 1 || !batch.start.is_multiple_of(8) {
        return Err(EINVAL);
    }
    let mut client = node.client.lock();
    if client.contexts.is_empty() {
        let context = Context::new(card.card).ok_or(ENOMEM)?;
        add(&mut client.contexts, context)?;
    }
    let number = (batch.context as u32).max(1);
    let context = place(&mut client.contexts, number)?.as_mut().ok_or(ENOENT)?;
    let list = List::read(node, &batch, context)?;
    if batch.flags & NEEDS_NO_RELOCATIONS == 0 || !list.is_where_it_was() {
        list.relocate()?;
    }
    let commands = if batch.flags & BATCH_IS_FIRST != 0 { list.objects.first() } else { list.objects.last() };
    let start = commands.ok_or(EINVAL)?.2 + u64::from(batch.start);
    let result = with_interrupts(|| card.run(context, start as u32, batch.flags & RESETS_STREAMS != 0));
    list.tell_addresses()?;
    if result.is_err() {
        client.stops += 1;
        return Err(EIO);
    }
    drop(client);
    if batch.flags & HAS_FENCES != 0 { signal(node, &batch) } else { Ok(()) }
}

fn signal(node: &Node, batch: &Batch) -> Result<(), Errno> {
    const IS_DONE_AFTERWARDS: u32 = 1 << 1;
    let mut client = node.client.lock();
    for index in 0..u64::from(batch.fence_count.min(MOST_OBJECTS as u32)) {
        let fence: Pair = read_plain(batch.fences + index * size_of::<Pair>() as u64).ok_or(EFAULT)?;
        if fence.second & IS_DONE_AFTERWARDS != 0 {
            *place(&mut client.fences, fence.first)? = Some(true);
        }
    }
    Ok(())
}

pub fn end(client: &mut Client, card: &Started) {
    client.contexts.drain(..).flatten().for_each(|context| card.end(context));
}
