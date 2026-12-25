mod requests;

use alloc::vec::Vec;

use crate::display::virtio_gpu;
use crate::lock::{Lock, TaskLock};
use crate::memory::PAGE;
use crate::memory::frames::Frame;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub use requests::control;

pub const PATH: &[u8] = b"/dev/dri/renderD128";
const MOST_NODES: usize = 16;
const MOST_BUFFERS: usize = 512;
const MOST_PAGES: usize = 4096;
const PLACE_BYTES: u64 = 16 << 20;

static USED: Lock<[bool; MOST_NODES]> = Lock::new([false; MOST_NODES]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Card {
    Virtio,
    Nvidia,
}

/// Programs name a buffer by its place in this list. The list belongs to one opening of the node, so no other program
/// can name it.
struct Objects {
    has_context: bool,
    buffers: Vec<Option<Buffer>>,
}

pub struct Node {
    number: usize,
    card: Card,
    objects: TaskLock<Objects>,
}

/// The graphics card stops using the pages when its resource is removed, which happens before they are freed.
struct Buffer {
    resource: u32,
    pages: Vec<Frame>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        virtio_gpu::remove(self.resource);
    }
}

impl Buffer {
    fn new(context: u32, description: [u32; 10]) -> Option<Self> {
        const FIRST: u32 = 64;
        static NEXT: AtomicU32 = AtomicU32::new(FIRST);
        let resource = NEXT.fetch_add(1, Relaxed);
        virtio_gpu::create_3d(context, resource, description)?;
        Some(Self { resource, pages: Vec::new() })
    }

    fn add_pages(&mut self, bytes: u32) -> Option<()> {
        let count = (bytes as usize).div_ceil(PAGE as usize);
        if count > MOST_PAGES {
            return None;
        }
        self.pages.try_reserve_exact(count).ok()?;
        for _ in 0..count {
            self.pages.push(Frame::zeroed()?);
        }
        let mut pieces: Vec<(u64, u32)> = Vec::new();
        pieces.try_reserve_exact(count).ok()?;
        for address in self.pages.iter().map(Frame::address) {
            match pieces.last_mut() {
                Some((start, len)) if *start + u64::from(*len) == address => *len += PAGE as u32,
                _ => pieces.push((address, PAGE as u32)),
            }
        }
        virtio_gpu::attach_memory(self.resource, &pieces)
    }

    fn bytes(&self) -> u64 {
        self.pages.len() as u64 * PAGE
    }
}

impl Objects {
    fn get(&self, handle: u32) -> Option<&Buffer> {
        self.buffers.get((handle as usize).checked_sub(1)?)?.as_ref()
    }

    fn add(&mut self, buffer: Buffer) -> Option<u32> {
        let free = self.buffers.iter().position(Option::is_none);
        let index = free.unwrap_or(self.buffers.len());
        if free.is_none() {
            (index < MOST_BUFFERS && self.buffers.try_reserve(1).is_ok()).then_some(())?;
            self.buffers.push(None);
        }
        self.buffers[index] = Some(buffer);
        Some(index as u32 + 1)
    }

    fn remove(&mut self, handle: u32) -> Option<()> {
        self.buffers.get_mut((handle as usize).checked_sub(1)?)?.take().map(drop)
    }

    fn handle_of(&self, resource: u32) -> Option<u32> {
        let is_it = |buffer: &Option<Buffer>| buffer.as_ref().is_some_and(|buffer| buffer.resource == resource);
        self.buffers.iter().position(is_it).map(|index| index as u32 + 1)
    }
}

fn has_nvidia_card() -> bool {
    // SAFETY: only looks whether the driver has started the card.
    unsafe { crate::bindings::nvgpu_drm_ok() != 0 }
}

impl Node {
    pub fn open() -> Option<Self> {
        let card = if virtio_gpu::has_3d() { Card::Virtio } else { Card::Nvidia };
        if card == Card::Nvidia && !has_nvidia_card() {
            return None;
        }
        let mut used = USED.lock();
        let number = used.iter().position(|is_used| !is_used)?;
        used[number] = true;
        let objects = TaskLock::new(Objects { has_context: false, buffers: Vec::new() });
        Some(Self { number, card, objects })
    }

    pub fn number(&self) -> usize {
        self.number
    }

    fn context(&self, objects: &mut Objects) -> Option<u32> {
        let context = self.number as u32 + 1;
        if !objects.has_context {
            virtio_gpu::create_context(context)?;
            objects.has_context = true;
        }
        Some(context)
    }

    pub fn bytes_at(&self, offset: u64) -> u64 {
        let objects = self.objects.lock();
        objects.get((offset / PLACE_BYTES) as u32).map_or(0, Buffer::bytes)
    }

    pub fn page_at(&self, offset: u64, page: u64) -> Option<Frame> {
        let objects = self.objects.lock();
        let page = objects.get((offset / PLACE_BYTES) as u32)?.pages.get(page as usize)?;
        Frame::shared(page.address())
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let mut objects = self.objects.lock();
        objects.buffers.clear();
        if objects.has_context {
            virtio_gpu::remove_context(self.number as u32 + 1);
        }
        USED.lock()[self.number] = false;
    }
}
