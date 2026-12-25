use capi::export;

use super::commands::{LARGEST_SUBMIT, SUBMIT_ROOM, Transfer};
use super::{Capset, DEVICE, FACTS, Gpu, prepare, test};
use crate::shared::Buffer;

fn run<T>(command: impl FnOnce(&mut Gpu) -> Option<T>) -> Option<T> {
    DEVICE.lock().gpu.as_mut().and_then(command)
}

fn run_3d<T>(command: impl FnOnce(&mut Gpu) -> Option<T>) -> Option<T> {
    has_3d().then(|| run(command)).flatten()
}

pub fn capset() -> Capset {
    FACTS.done().map_or(Capset::NONE, |facts| facts.capset)
}

pub fn has_3d() -> bool {
    capset().bytes > 0
}

pub fn read_capset(id: u32, version: u32, out: &mut [u8]) -> Option<usize> {
    run(|gpu| gpu.capset(id, version, out))
}

pub fn create_context(context: u32) -> Option<()> {
    run_3d(|gpu| gpu.create_context(context, b"osdev"))
}

pub fn remove_context(context: u32) -> Option<()> {
    run_3d(|gpu| gpu.remove_context(context))
}

pub fn attach_to_context(context: u32, resource: u32) -> Option<()> {
    run_3d(|gpu| gpu.attach_to_context(context, resource))
}

pub fn create_3d(context: u32, resource: u32, description: [u32; 10]) -> Option<()> {
    run_3d(|gpu| gpu.create_3d(context, resource, description))
}

pub fn attach_memory(resource: u32, pieces: &[(u64, u32)]) -> Option<()> {
    run(|gpu| gpu.attach_memory(resource, pieces))
}

pub fn remove(resource: u32) -> Option<()> {
    run(|gpu| gpu.remove(resource))
}

pub fn transfer_3d(context: u32, resource: u32, transfer: &Transfer) -> Option<()> {
    run_3d(|gpu| gpu.transfer_3d(context, resource, transfer))
}

pub fn submit(context: u32, commands: &[u8]) -> Option<()> {
    if !has_3d() || !(1..=LARGEST_SUBMIT).contains(&commands.len()) {
        return None;
    }
    let device = &mut *DEVICE.lock();
    if device.submit.is_none() {
        device.submit = Buffer::new(SUBMIT_ROOM);
    }
    device.gpu.as_mut()?.submit(context, device.submit.as_ref()?, commands)
}

export! {
    fn virtio_gpu_init() { prepare() }
    fn virtio_gpu_selftest() { test() }
}
