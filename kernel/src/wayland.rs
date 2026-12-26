use alloc::sync::Arc;
use core::ffi::c_void;
use core::fmt;
use core::ptr::null_mut;

use wayland::{Counts, End, Host, Layer, Layout, Memory, Received, Server};

use crate::descriptors::Step;
use crate::descriptors::socket_programs::{receive_graphics_buffer, receive_shared_memory_file, send_memory_file};
use crate::display::virtio_gpu;
use crate::ipc::socket;
use crate::lock::TaskLock;
use crate::memory_files::{self, Shared};
use crate::render_node::Buffer;
use crate::task::new::{Plan, create};
use crate::wait::Wait;
use crate::{cpu, desktop, display, log, task, timer};

const SOCKET: &[u8] = b"/disk2/run/wayland-0";
const STACK_BYTES: u64 = 64 << 10;
const PIXEL: usize = size_of::<u32>();

pub struct Kernel {
    listener: Option<usize>,
}

static SERVER: TaskLock<Server<Kernel>> = TaskLock::new(Server::new(Kernel { listener: None }));

/// The compositor keeps a copy of its own of what the graphics card drew.
#[derive(Clone)]
pub struct Pixels {
    file: Shared,
    drawn_by_card: Option<Arc<Buffer>>,
}

impl Memory for Pixels {
    fn fetch(&self, layout: &Layout) {
        let Some(buffer) = &self.drawn_by_card else { return };
        if buffer.fetch_into(self.file.file(), [layout.width, layout.height], layout.row_bytes).is_none() {
            log!("[wl] the graphics card did not hand over a picture");
        }
    }

    fn is_a_copy(&self) -> bool {
        self.drawn_by_card.is_some()
    }

    fn bytes(&self) -> usize {
        let info = self.file.file().info();
        (if info.size > 0 { info.size } else { info.room }) as usize
    }

    fn room(&self) -> usize {
        self.file.file().info().room as usize
    }

    fn word(&self, start: usize) -> u32 {
        let info = self.file.file().info();
        if start + PIXEL > info.room as usize {
            return 0;
        }
        // SAFETY: the file has room for this word and never gets less, and it stays while there is a copy of `self`.
        unsafe { info.start.add(start).cast::<u32>().read_unaligned() }
    }
}

/// The compositor checked that the layer is inside of the client's file, which never gets smaller. A client that draws
/// meanwhile shows a picture that is half old and half new.
pub fn pixels<'a>(layer: &Layer<'a, Pixels>) -> Option<(&'a [u32], usize)> {
    let layout = layer.layout;
    let row = layout.row_bytes as usize;
    if !row.is_multiple_of(PIXEL) || !layout.start.is_multiple_of(PIXEL) {
        return None;
    }
    let start = layer.memory.file.file().info().start;
    // SAFETY: as above, and both numbers are whole pixels.
    let pixels =
        unsafe { core::slice::from_raw_parts(start.add(layout.start).cast(), row / PIXEL * layout.height as usize) };
    Some((pixels, row / PIXEL))
}

impl Host for Kernel {
    type Memory = Pixels;

    fn accept(&mut self) -> Option<End> {
        socket::accept_pending(self.listener?)
    }

    fn receive(&mut self, end: End, out: &mut [u8]) -> Received {
        if !socket::can_read(end) {
            return Received::Nothing;
        }
        match socket::receive(end, out, Wait::GiveUp) {
            Step::Done(Ok(len)) if len > 0 => Received::Bytes(len),
            Step::Done(_) => Received::Closed,
            _ => Received::Nothing,
        }
    }

    fn send(&mut self, end: End, bytes: &[u8]) -> usize {
        match socket::send(end, bytes, Wait::GiveUp) {
            Step::Done(Ok(sent)) => sent,
            _ => 0,
        }
    }

    fn close(&mut self, end: End) {
        socket::close(end);
    }

    fn process(&self, end: End) -> i32 {
        socket::program_of_peer(end).unwrap_or(-1)
    }

    fn take_memory(&mut self, end: End) -> Option<Pixels> {
        match receive_shared_memory_file(end) {
            Ok(file) => Some(Pixels { file: Shared::from_owned(file), drawn_by_card: None }),
            Err(why) => {
                log!("[scm] no shared memory for end {end}: {why}");
                None
            }
        }
    }

    fn take_graphics_buffer(&mut self, end: End) -> Option<Pixels> {
        let buffer = receive_graphics_buffer(end)?;
        let file = Shared::from_owned(memory_files::File::new(b"graphics")?);
        file.file().resize(buffer.bytes())?;
        Some(Pixels { file, drawn_by_card: Some(buffer) })
    }

    fn give_memory(&mut self, end: End, name: &str, bytes: &[u8]) -> bool {
        send_memory_file(end, name.as_bytes(), bytes).is_some()
    }

    fn ms(&self) -> u64 {
        timer::ms()
    }

    fn cycles(&self) -> u64 {
        cpu::time_stamp()
    }

    fn screen_size(&self) -> [u32; 2] {
        display::size().map(|size| size as u32)
    }

    fn has_render_node(&self) -> bool {
        virtio_gpu::has_3d()
    }

    fn log(&self, line: fmt::Arguments) {
        log!("{line}");
    }
}

pub fn with_server<T>(run: impl FnOnce(&mut Server<Kernel>) -> T) -> T {
    run(&mut SERVER.lock())
}

unsafe extern "C" fn serve(_: *mut c_void) {
    const POLL_MS: u64 = 5;
    const POLLS_PER_FRAME: u32 = 3;
    let mut polls = 0;
    let mut commits = 0;
    loop {
        polls = (polls + 1) % POLLS_PER_FRAME;
        let commits_now = with_server(|server| {
            server.poll();
            if polls == 0 {
                server.tick();
            }
            server.counts().commits
        });
        if commits_now != commits {
            commits = commits_now;
            desktop::wake();
        }
        task::sleep_ms(POLL_MS);
    }
}

pub fn start() -> Option<()> {
    let Some(listener) = socket::listen(SOCKET) else {
        log!("[wl] could not bind {}", SOCKET.escape_ascii());
        return None;
    };
    with_server(|server| server.host_mut().listener = Some(listener));
    // SAFETY: the task takes no argument.
    unsafe { create(serve, null_mut(), Plan { stack_size: STACK_BYTES, ..Plan::KERNEL }) };
    log!("[ ok ] wayland: display up at {}", SOCKET.escape_ascii());
    Some(())
}

const MOST_OF_A_PAGE: u32 = 50;

pub fn shows_page(color: u32) -> bool {
    with_server(|server| server.page_with(color).is_some_and(|page| page.percent >= MOST_OF_A_PAGE))
}

pub fn report_page(color: u32) -> bool {
    with_server(|server| {
        let Some(page) = server.page_with(color) else {
            log!("[page] no client has a window");
            return false;
        };
        let [width, height] = page.size;
        let title = server.title(page.client).escape_ascii();
        log!("[page] client {} ('{title}') {width}x{height}, {} layer(s)", page.client, page.layers);
        let is_shown = page.percent >= MOST_OF_A_PAGE;
        let verdict = if is_shown { "the PAGE is on screen" } else { "only the CHROME" };
        log!("[page] VERDICT: {verdict} -- {}% of the content area is {color:06x}", page.percent);
        is_shown
    })
}

pub fn counts() -> Counts {
    with_server(|server| server.counts())
}

pub fn largest_window() -> [i32; 2] {
    with_server(|server| server.largest().map(|client| server.size(client))).unwrap_or([0, 0])
}
