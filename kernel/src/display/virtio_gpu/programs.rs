use core::ffi::{c_char, c_int, c_void};

use alloc::vec::Vec;

use capi::export;
use capi::memory::{slice, slice_mut, text};

use super::commands::{LARGEST_SUBMIT, MOST_PIECES, SUBMIT_ROOM, Transfer};
use super::{DEVICE, FACTS, Gpu, prepare, test};
use crate::shared::Buffer;

fn run(command: impl FnOnce(&mut Gpu) -> Option<()>) -> c_int {
    let mut device = DEVICE.lock();
    let is_done = device.gpu.as_mut().and_then(command).is_some();
    if is_done { 0 } else { -1 }
}

fn run_3d(command: impl FnOnce(&mut Gpu) -> Option<()>) -> c_int {
    if has_3d() { run(command) } else { -1 }
}

fn capset() -> [u32; 3] {
    FACTS.done().map_or([0; 3], |facts| facts.capset)
}

pub fn has_3d() -> bool {
    capset()[2] > 0
}

export! {
    fn virtio_gpu_init() { prepare() }
    fn virtio_gpu_selftest() { test() }
    fn virtio_gpu_has_3d() -> c_int { has_3d().into() }
    fn virtio_gpu_capset_id() -> u32 { capset()[0] }
    fn virtio_gpu_capset_size() -> u32 { capset()[2] }
    fn virtio_gpu_ctx_destroy(context: u32) -> c_int { run_3d(|gpu| gpu.remove_context(context)) }
    fn virtio_gpu_ctx_attach(context: u32, resource: u32, is_attached: c_int) -> c_int {
        run_3d(|gpu| gpu.attach_to_context(context, resource, is_attached != 0))
    }
    fn virtio_gpu_res_create_3d(
        context: u32, resource: u32, target: u32, format: u32, bind: u32, width: u32, height: u32, depth: u32,
        layers: u32, last_level: u32, samples: u32, flags: u32,
    ) -> c_int {
        let description = [target, format, bind, width, height, depth, layers, last_level, samples, flags];
        run_3d(|gpu| gpu.create_3d(context, resource, description))
    }
    fn virtio_gpu_res_unref(resource: u32) -> c_int { run(|gpu| gpu.remove(resource)) }
    fn virtio_gpu_transfer_3d(
        context: u32, resource: u32, is_to_host: c_int, x: u32, y: u32, z: u32, width: u32, height: u32, depth: u32,
        offset: u64, level: u32, row_bytes: u32, layer_bytes: u32,
    ) -> c_int {
        let corner_and_size = [x, y, z, width, height, depth];
        let transfer =
            Transfer { is_to_host: is_to_host != 0, corner_and_size, offset, level, row_bytes, layer_bytes };
        run_3d(|gpu| gpu.transfer_3d(context, resource, &transfer))
    }
}

export! {
    unsafe fn virtio_gpu_get_capset(id: u32, version: u32, out: *mut c_void, room: u32) -> c_int {
        let out = slice_mut(out.cast(), room as usize);
        let mut len = -1;
        run(|gpu| {
            len = gpu.capset(id, version, out)? as c_int;
            Some(())
        });
        len
    }
    unsafe fn virtio_gpu_ctx_create(context: u32, name: *const c_char) -> c_int {
        run_3d(|gpu| gpu.create_context(context, text(name)))
    }
    unsafe fn virtio_gpu_attach_backing_sg(
        resource: u32, addresses: *const u64, sizes: *const u32, count: u32,
    ) -> c_int {
        let count = count as usize;
        let mut pieces = Vec::new();
        if count > MOST_PIECES || pieces.try_reserve_exact(count).is_err() {
            return -1;
        }
        pieces.extend((0..count).map(|index| (addresses.add(index).read(), sizes.add(index).read())));
        run(|gpu| gpu.attach_memory(resource, &pieces))
    }
    unsafe fn virtio_gpu_submit_3d(context: u32, commands: *const c_void, size: u32) -> c_int {
        let size = size as usize;
        if !has_3d() || !(1..=LARGEST_SUBMIT).contains(&size) {
            return -1;
        }
        let mut device = DEVICE.lock();
        if device.submit.is_none() {
            device.submit = Buffer::new(SUBMIT_ROOM);
        }
        let device = &mut *device;
        let (Some(gpu), Some(request)) = (&mut device.gpu, &device.submit) else { return -1 };
        if gpu.submit(context, request, slice(commands.cast(), size)).is_some() { 0 } else { -1 }
    }
}
