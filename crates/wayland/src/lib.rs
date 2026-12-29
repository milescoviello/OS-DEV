#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod changes;
mod client;
mod host;
mod input;
mod objects;
mod page;
mod popup;
mod protocol;
mod statistics;
#[cfg(test)]
mod tests;
mod text;
mod wire;

use alloc::boxed::Box;
use alloc::vec::Vec;

pub use changes::Change;
use client::{Client, Commit, MOST_INCOMING, Tokens, WINDOWS};
pub use client::{Closing, Wish};
pub use host::{End, Host, Memory, Received};
use input::Modifiers;
pub use objects::{Area, Format, Layout};
use objects::{Content, Kind, Role};
use protocol::Interface;
use statistics::{FrameRate, Latency};
use wire::HEADER;

const MOST_CLIENTS: usize = 8;
pub const MOST_WINDOWS: usize = MOST_CLIENTS * WINDOWS;
const MOST_LAYERS: usize = 24;

pub struct Layer<'a, M> {
    pub x: i32,
    pub y: i32,
    pub memory: &'a M,
    pub layout: Layout,
}

#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub clients: u32,
    pub messages: u32,
    pub commits: u32,
}

pub struct Server<H: Host> {
    host: H,
    clients: [Option<Box<Client<H::Memory>>>; MOST_CLIENTS],
    counts: Counts,
    focused: Option<usize>,
    under_pointer: Option<usize>,
    modifiers: Modifiers,
    pressed: Vec<u32>,
    tokens: Tokens,
    frame_rate: FrameRate,
    latency: Latency,
}

impl<H: Host> Server<H> {
    pub const fn new(host: H) -> Self {
        Self {
            host,
            clients: [const { None }; MOST_CLIENTS],
            counts: Counts { clients: 0, messages: 0, commits: 0 },
            focused: None,
            under_pointer: None,
            modifiers: Modifiers::NONE,
            pressed: Vec::new(),
            tokens: Tokens(0),
            frame_rate: FrameRate::new(),
            latency: Latency::new(),
        }
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn take_change(&mut self, window: usize) -> Option<Change> {
        let client = self.clients.get_mut(window / WINDOWS)?.as_mut()?;
        let origin = client.origin(window % WINDOWS);
        Some(match client.windows[window % WINDOWS].changes.take()? {
            Change::Part(area) => Change::Part(area.moved_by(origin.map(i32::wrapping_neg))),
            Change::Window => Change::Window,
        })
    }

    pub fn take_wish(&mut self, window: usize) -> Option<Wish> {
        self.clients.get_mut(window / WINDOWS)?.as_mut()?.windows[window % WINDOWS].wish.take()
    }

    pub fn set_size(&mut self, window: usize, size: [u32; 2], is_maximized: bool) {
        if let Some(client) = self.clients.get_mut(window / WINDOWS).and_then(Option::as_mut) {
            client.set_size(&mut self.host, window % WINDOWS, size, is_maximized);
        }
    }

    pub fn close(&mut self, window: usize) -> Closing {
        let client = self.clients.get_mut(window / WINDOWS).and_then(Option::as_mut);
        client.map_or(Closing::IsAsked, |client| client.close(&mut self.host, window % WINDOWS))
    }

    pub fn poll(&mut self) {
        self.accept();
        for index in 0..MOST_CLIENTS {
            self.read(index);
        }
    }

    fn accept(&mut self) {
        while let Some(end) = self.host.accept() {
            let Some(place) = self.clients.iter_mut().find(|place| place.is_none()) else {
                self.host.log(format_args!("[wl] there is no room for another client"));
                return self.host.close(end);
            };
            let Some(client) = Client::new(end) else {
                self.host.log(format_args!("[wl] no memory for another client"));
                return self.host.close(end);
            };
            *place = Some(Box::new(client));
            self.counts.clients += 1;
            self.host.log(format_args!("[wl] client connected (ep {end})"));
        }
    }

    fn read(&mut self, index: usize) {
        let Some(client) = &mut self.clients[index] else { return };
        client.flush(&mut self.host);
        let received = self.host.receive(client.end, &mut client.incoming[client.filled..]);
        match received {
            Received::Nothing => {}
            Received::Bytes(len) => {
                client.filled += len;
                self.handle_messages(index);
            }
            Received::Closed => {
                self.host.log(format_args!("[wl] client disconnected (ep {})", client.end));
                self.host.close(client.end);
                self.clients[index] = None;
            }
        }
    }

    fn handle_messages(&mut self, index: usize) {
        let Some(client) = &mut self.clients[index] else { return };
        let filled = core::mem::replace(&mut client.filled, 0);
        let mut incoming = core::mem::take(&mut client.incoming);
        let mut done = 0;
        while let Some((header, rest)) = incoming[done..filled].split_first_chunk::<HEADER>() {
            let [object, opcode, size] = read_header(*header);
            let Some(size) = (size as usize).checked_sub(HEADER).filter(|size| size + HEADER <= MOST_INCOMING) else {
                done = filled;
                break;
            };
            let Some(arguments) = rest.get(..size) else { break };
            self.handle(index, object, opcode as u16, arguments);
            done += HEADER + size;
        }
        incoming.copy_within(done..filled, 0);
        if let Some(client) = &mut self.clients[index] {
            client.incoming = incoming;
            client.filled = filled - done;
        }
    }

    fn handle(&mut self, index: usize, object: u32, opcode: u16, arguments: &[u8]) {
        self.counts.messages += 1;
        let has_keyboard = |window: usize| window / WINDOWS == index;
        let is_focused = self.latency.is_waiting() && self.with_keyboard().is_some_and(has_keyboard);
        if is_focused {
            self.latency.note_answer(&self.host);
        }
        let Some(client) = &mut self.clients[index] else { return };
        let commit = client.handle(&mut self.host, &mut self.tokens, object, opcode, arguments);
        if let Some(Commit { surface, size }) = commit {
            self.counts.commits += 1;
            self.frame_rate.note(surface, size, &self.host);
            if is_focused {
                self.latency.stop(&self.host);
            }
        }
    }

    pub fn tick(&mut self) {
        if let Some(window) = self.with_keyboard()
            && let Some(client) = &mut self.clients[window / WINDOWS]
        {
            client.enter_keyboard(&mut self.host, window % WINDOWS);
        }
        self.clients.iter_mut().flatten().for_each(|client| client.enter_output(&mut self.host));
        self.clients.iter_mut().flatten().for_each(|client| client.answer_frames(&mut self.host));
    }

    fn client_with(&self, window: usize) -> Option<(&Client<H::Memory>, usize)> {
        Some((self.clients.get(window / WINDOWS)?.as_deref()?, window % WINDOWS))
    }

    pub fn process(&self, window: usize) -> Option<i32> {
        self.client_with(window).map(|(client, _)| self.host.process(client.end))
    }

    pub fn title(&self, window: usize) -> &[u8] {
        self.client_with(window).map_or(b"", |(client, index)| client.title(index))
    }

    pub fn app(&self, window: usize) -> &[u8] {
        self.client_with(window).map_or(b"", |(client, index)| client.app(index))
    }

    pub fn has_window(&self, window: usize) -> bool {
        let Some((client, index)) = self.client_with(window) else { return false };
        let has_shell = |client: &Client<H::Memory>| {
            client.objects.iter().any(|object| matches!(object.kind, Kind::Stateless(Interface::WmBase)))
        };
        let surface = client.objects.surface(client.windows[index].surface);
        surface.is_some_and(|surface| surface.role == Some(Role::Toplevel))
            || index == 0 && !self.clients.iter().flatten().any(|client| has_shell(client))
    }

    pub fn draws_own_frame(&self, window: usize) -> bool {
        self.client_with(window).is_some_and(|(client, index)| client.own_window_area(index).is_some())
    }

    pub fn visit_layers<'a>(&'a self, window: usize, mut visit: impl FnMut(Layer<'a, H::Memory>)) {
        let Some((client, index)) = self.client_with(window) else { return };
        let Some(window) = client.shown(index) else { return };
        let origin = client.origin(index);
        let mut left = MOST_LAYERS;
        client.objects.visit_from_back(window, |_, surface, [x, y]| {
            if let Some(Content { memory, layout }) = &surface.content {
                let [x, y] = [x.wrapping_sub(origin[0]), y.wrapping_sub(origin[1])];
                visit(Layer { x, y, memory, layout: *layout });
                left -= 1;
            }
            left > 0
        });
    }

    pub fn size(&self, window: usize) -> [i32; 2] {
        let mut whole = [0, 0];
        let Some((client, index)) = self.client_with(window) else { return whole };
        let Some(window) = client.shown(index) else { return whole };
        client.objects.visit_without_popups(window, [0, 0], |_, surface, [x, y]| {
            if let Some([width, height]) = surface.size() {
                whole = [whole[0].max(x.wrapping_add(width as i32)), whole[1].max(y.wrapping_add(height as i32))];
            }
            true
        });
        match client.own_window_area(index) {
            Some(area) if !whole.contains(&0) => [area.width.max(1), area.height.max(1)],
            _ => whole,
        }
    }

    pub fn largest(&self) -> Option<usize> {
        let area = |index: usize| self.size(index).map(i64::from).into_iter().product::<i64>();
        let largest = (0..MOST_WINDOWS).rev().max_by_key(|&index| area(index))?;
        (area(largest) > 0).then_some(largest)
    }
}

fn read_header(header: [u8; HEADER]) -> [u32; 3] {
    let [object, second] = [0, 4].map(|start| {
        let word = [0, 1, 2, 3].map(|index| header[start + index]);
        u32::from_le_bytes(word)
    });
    [object, second & 0xFFFF, second >> 16]
}
