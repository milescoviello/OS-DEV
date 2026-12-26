mod requests;

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::display::virtio_gpu::{self, Transfer};
use crate::lock::{Lock, TaskLock};
use crate::memory::frames::Frame;
use crate::memory::{PAGE, window};
use crate::memory_files;
use crate::nvidia;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub use requests::control;

pub const PATH: &[u8] = b"/dev/dri/renderD128";
const MOST_NODES: usize = 16;
const MOST_BUFFERS: usize = 8192;
const MOST_PAGES: usize = 1 << 16;
/// The card gets a list of the pieces, and a picture in one piece comes back from the host without another copy.
const PAGES_IN_A_ROW: [usize; 3] = [MOST_PAGES, 512, 32];
const PLACE_BYTES: u64 = MOST_PAGES as u64 * PAGE;

static USED: Lock<[bool; MOST_NODES]> = Lock::new([false; MOST_NODES]);

#[derive(Clone, Copy)]
enum Card {
    Virtio,
    Nvidia(&'static nvidia::Started),
}

/// Programs name a buffer by its place in this list. The list belongs to one opening of the node, so no other program
/// can name it.
struct Objects {
    has_context: bool,
    buffers: Vec<Option<Arc<Buffer>>>,
}

pub struct Node {
    number: usize,
    card: Card,
    objects: TaskLock<Objects>,
}

/// Programs pass it to each other and to the compositor, and the last one that has it removes it. The graphics card stops
/// using the pages when its resource is removed, which happens before they are freed.
pub struct Buffer {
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
        while self.pages.len() < count {
            let left = count - self.pages.len();
            let least = PAGES_IN_A_ROW[PAGES_IN_A_ROW.len() - 1];
            let mut sizes = PAGES_IN_A_ROW.iter().map(|&most| most.min(left)).filter(|&size| size >= least);
            match sizes.find_map(|size| Frame::zeroed_run(size as u64)) {
                Some(run) => self.pages.extend(run),
                None => self.pages.push(Frame::zeroed()?),
            }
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

    pub fn resource(&self) -> u32 {
        self.resource
    }

    pub fn bytes(&self) -> u64 {
        self.pages.len() as u64 * PAGE
    }

    /// The card writes into the buffer's own pages, which the program draws over while the picture is on the screen.
    pub fn fetch_into(&self, file: memory_files::File, size: [u32; 2], row_bytes: u32) -> Option<()> {
        const NO_CONTEXT: u32 = 0;
        const ONE_LAYER: u32 = 1;
        let [width, height] = size;
        let corner_and_size = [0, 0, 0, width, height, ONE_LAYER];
        let transfer = Transfer { is_to_host: false, corner_and_size, offset: 0, level: 0, row_bytes, layer_bytes: 0 };
        virtio_gpu::transfer_3d(NO_CONTEXT, self.resource, &transfer)?;
        let bytes = (u64::from(row_bytes) * u64::from(height)).min(self.bytes());
        for (page, offset) in self.pages.iter().zip((0..bytes).step_by(PAGE as usize)) {
            let len = (bytes - offset).min(PAGE) as usize;
            // SAFETY: the page belongs to this buffer, and other users change it only byte by byte.
            file.write(offset, unsafe { core::slice::from_raw_parts(window(page.address()), len) })?;
        }
        Some(())
    }
}

impl Objects {
    fn get(&self, handle: u32) -> Option<&Arc<Buffer>> {
        self.buffers.get((handle as usize).checked_sub(1)?)?.as_ref()
    }

    fn add(&mut self, buffer: Arc<Buffer>) -> Option<u32> {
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
        let is_it = |buffer: &Option<Arc<Buffer>>| buffer.as_ref().is_some_and(|buffer| buffer.resource == resource);
        self.buffers.iter().position(is_it).map(|index| index as u32 + 1)
    }
}

impl Node {
    pub fn open() -> Option<Self> {
        let card = if virtio_gpu::has_3d() { Card::Virtio } else { Card::Nvidia(nvidia::started()?) };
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
        objects.get((offset / PLACE_BYTES) as u32).map_or(0, |buffer| buffer.bytes())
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
