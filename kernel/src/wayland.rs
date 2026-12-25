use core::ffi::{c_int, c_uint, c_void};
use core::fmt;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

use capi::export;
use wayland::{Counts, End, Host, Layer, Memory, Received, Server};

use crate::descriptors::Step;
use crate::descriptors::socket_programs::{receive_shared_memory_file, send_memory_file};
use crate::ipc::socket;
use crate::lock::TaskLock;
use crate::memory_files::Shared;
use crate::task::new::{Plan, create};
use crate::wait::Wait;
use crate::{cpu, display, log, task, timer};

const SOCKET: &[u8] = b"/disk2/run/wayland-0";
const STACK_BYTES: u64 = 64 << 10;
const PIXEL: usize = size_of::<u32>();

pub struct Kernel {
    listener: Option<usize>,
}

static SERVER: TaskLock<Server<Kernel>> = TaskLock::new(Server::new(Kernel { listener: None }));

#[unsafe(no_mangle)]
pub static g_wl_drm_enable: AtomicI32 = AtomicI32::new(0);

impl Memory for Shared {
    fn bytes(&self) -> usize {
        let info = self.file().info();
        (if info.size > 0 { info.size } else { info.room }) as usize
    }

    fn room(&self) -> usize {
        self.file().info().room as usize
    }

    fn word(&self, start: usize) -> u32 {
        let info = self.file().info();
        if start + PIXEL > info.room as usize {
            return 0;
        }
        // SAFETY: the file has room for this word and never gets less, and it stays while there is a copy of `self`.
        unsafe { info.start.add(start).cast::<u32>().read_unaligned() }
    }
}

/// The compositor checked that the layer is inside of the client's file, which never gets smaller. A client that draws
/// meanwhile shows a picture that is half old and half new.
pub fn pixels<'a>(layer: &Layer<'a, Shared>) -> Option<(&'a [u32], usize)> {
    let layout = layer.layout;
    let row = layout.row_bytes as usize;
    if !row.is_multiple_of(PIXEL) || !layout.start.is_multiple_of(PIXEL) {
        return None;
    }
    let start = layer.memory.file().info().start;
    // SAFETY: as above, and both numbers are whole pixels.
    let pixels =
        unsafe { core::slice::from_raw_parts(start.add(layout.start).cast(), row / PIXEL * layout.height as usize) };
    Some((pixels, row / PIXEL))
}

impl Host for Kernel {
    type Memory = Shared;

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

    fn take_memory(&mut self, end: End) -> Option<Shared> {
        match receive_shared_memory_file(end) {
            Ok(file) => Some(Shared::from_owned(file)),
            Err(why) => {
                log!("[scm] no shared memory for end {end}: {why}");
                None
            }
        }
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
        g_wl_drm_enable.load(Relaxed) != 0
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
    loop {
        polls = (polls + 1) % POLLS_PER_FRAME;
        with_server(|server| {
            server.poll();
            if polls == 0 {
                server.tick();
            }
        });
        task::sleep_ms(POLL_MS);
    }
}

fn start() -> Option<()> {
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

fn is_page_shown(color: u32) -> bool {
    const MOST_OF_IT: u32 = 50;
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    with_server(|server| {
        let Some(page) = server.page_with(color) else {
            log!("[page] no client has a window");
            return false;
        };
        let [width, height] = page.size;
        let title = server.title(page.client).escape_ascii();
        log!("[page] client {} ('{title}') {width}x{height}, {} layer(s)", page.client, page.layers);
        let is_shown = page.percent >= MOST_OF_IT;
        if is_shown && !IS_REPORTED.swap(true, Relaxed) {
            log!("[time] PAGE ON SCREEN at {} ms since boot", timer::ms());
        }
        let verdict = if is_shown { "the PAGE is on screen" } else { "only the CHROME" };
        log!("[page] VERDICT: {verdict} -- {}% of the content area is {color:06x}", page.percent);
        is_shown
    })
}

fn counts() -> Counts {
    with_server(|server| server.counts())
}

export! {
    fn wayland_start() -> c_int { if start().is_some() { 0 } else { -1 } }
    fn wayland_clients() -> c_uint { counts().clients }
    fn wayland_messages() -> c_uint { counts().messages }
    fn wayland_commits() -> c_uint { counts().commits }
    fn wayland_shows_page(color: u32) -> c_int { is_page_shown(color).into() }
    fn wayland_poke_center() {
        const LEFT_BUTTON: u32 = 0x110;
        const S: u32 = 31;
        with_server(|server| {
            let Some(client) = server.largest() else { return };
            let [x, y] = server.size(client).map(|size| size / 2);
            server.move_pointer([x, y]);
            server.move_pointer([x + 3, y + 2]);
            for is_pressed in [true, false] {
                server.press_button([x + 3, y + 2], LEFT_BUTTON, is_pressed);
            }
            for is_pressed in [true, false] {
                server.press_key(S, is_pressed);
            }
        });
    }
}

export! {
    unsafe fn wayland_largest_window(width: *mut u32, height: *mut u32) {
        let size = with_server(|server| server.largest().map(|client| server.size(client)));
        let [wide, high] = size.unwrap_or([0, 0]).map(i32::cast_unsigned);
        width.write(wide);
        height.write(high);
    }
}
