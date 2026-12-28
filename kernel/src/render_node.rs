mod i915;
mod requests;

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::display::virtio_gpu::{self, Transfer};
use crate::intel;
use crate::lock::{Lock, TaskLock};
use crate::memory::frames::Frame;
use crate::memory::{PAGE, window};
use crate::memory_files;
use crate::nvidia;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use i915::Client;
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
    Intel(&'static intel::Started),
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
    client: TaskLock<Client>,
}

/// Programs pass it to each other and to the compositor, and the last one that has it removes it. The graphics card stops
/// using the pages when its resource is removed, which happens before they are freed.
pub struct Buffer {
    resource: Option<u32>,
    pages: Vec<Frame>,
    tiling: AtomicU32,
}

/// What `eglCreateWindowSurface` may use for the pictures of a window. The compositor reads them row by row, so a card
/// that does not hand them over that way itself has to draw them like that.
pub fn buffer_layout() -> Option<[u32; 2]> {
    const ANY_OF_THE_DRIVER: [u32; 2] = [0x00FF_FFFF, 0xFFFF_FFFF];
    const ROW_BY_ROW: [u32; 2] = [0; 2];
    if virtio_gpu::has_3d() { Some(ANY_OF_THE_DRIVER) } else { intel::started().map(|_| ROW_BY_ROW) }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Some(resource) = self.resource {
            virtio_gpu::remove(resource);
        }
    }
}

impl Buffer {
    fn new(context: u32, description: [u32; 10]) -> Option<Self> {
        const FIRST: u32 = 64;
        static NEXT: AtomicU32 = AtomicU32::new(FIRST);
        let resource = NEXT.fetch_add(1, Relaxed);
        virtio_gpu::create_3d(context, resource, description)?;
        Some(Self { resource: Some(resource), pages: Vec::new(), tiling: AtomicU32::new(0) })
    }

    fn in_memory(bytes: u32) -> Option<Self> {
        let mut buffer = Self { resource: None, pages: Vec::new(), tiling: AtomicU32::new(0) };
        buffer.fill_up(bytes)?;
        Some(buffer)
    }

    pub fn tiling(&self) -> u32 {
        self.tiling.load(Relaxed)
    }

    pub fn set_tiling(&self, mode: u32) {
        self.tiling.store(mode, Relaxed);
    }

    fn pieces(&self, offset: u64, len: usize) -> impl Iterator<Item = (*mut u8, core::ops::Range<usize>)> {
        let mut done = 0;
        core::iter::from_fn(move || {
            let at = offset + done as u64;
            let within = (at % PAGE) as usize;
            let part = (len - done).min(PAGE as usize - within);
            let page = self.pages.get((at / PAGE) as usize).filter(|_| part > 0)?;
            done += part;
            Some((window::<u8>(page.address()).wrapping_add(within), done - part..done))
        })
    }

    pub fn write(&self, offset: u64, data: &[u8]) {
        for (place, part) in self.pieces(offset, data.len()) {
            // SAFETY: the piece ends with its page, which belongs to this buffer. Other users see each byte before or after.
            unsafe { place.copy_from_nonoverlapping(data[part.clone()].as_ptr(), part.len()) };
        }
    }

    pub fn read(&self, offset: u64, out: &mut [u8]) {
        for (place, part) in self.pieces(offset, out.len()) {
            // SAFETY: as in `write`.
            unsafe { place.copy_to_nonoverlapping(out[part.clone()].as_mut_ptr(), part.len()) };
        }
    }

    fn fill_up(&mut self, bytes: u32) -> Option<()> {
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
        Some(())
    }

    fn add_pages(&mut self, bytes: u32) -> Option<()> {
        self.fill_up(bytes)?;
        let count = self.pages.len();
        let mut pieces: Vec<(u64, u32)> = Vec::new();
        pieces.try_reserve_exact(count).ok()?;
        for address in self.pages.iter().map(Frame::address) {
            match pieces.last_mut() {
                Some((start, len)) if *start + u64::from(*len) == address => *len += PAGE as u32,
                _ => pieces.push((address, PAGE as u32)),
            }
        }
        virtio_gpu::attach_memory(self.resource?, &pieces)
    }

    pub fn pages(&self) -> &[Frame] {
        &self.pages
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
        if let Some(resource) = self.resource {
            virtio_gpu::transfer_3d(NO_CONTEXT, resource, &transfer)?;
        }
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

    fn handle_of(&self, wanted: &Arc<Buffer>) -> Option<u32> {
        let is_it = |buffer: &Option<Arc<Buffer>>| buffer.as_ref().is_some_and(|buffer| Arc::ptr_eq(buffer, wanted));
        self.buffers.iter().position(is_it).map(|index| index as u32 + 1)
    }
}

impl Node {
    pub fn open() -> Option<Self> {
        let card = match (nvidia::started(), virtio_gpu::has_3d()) {
            (_, true) => Card::Virtio,
            (Some(card), _) => Card::Nvidia(card),
            _ => Card::Intel(intel::started()?),
        };
        let mut used = USED.lock();
        let number = used.iter().position(|is_used| !is_used)?;
        used[number] = true;
        let objects = TaskLock::new(Objects { has_context: false, buffers: Vec::new() });
        Some(Self { number, card, objects, client: TaskLock::new(Client::default()) })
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
        if let Card::Intel(card) = self.card {
            i915::end(&mut self.client.lock(), card);
        }
        objects.buffers.clear();
        if objects.has_context {
            virtio_gpu::remove_context(self.number as u32 + 1);
        }
        USED.lock()[self.number] = false;
    }
}
