use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::vec::Vec;

use testkit::Fold;

use crate::{End, Host, Layout, Memory, Received};

pub const FILES: usize = 6;
pub const FILE_BYTES: usize = 65536;
const MOST_INCOMING: usize = 1 << 16;

pub struct File {
    pub room: Cell<usize>,
    pub color: Cell<u32>,
    pub fetches: Cell<u32>,
    index: usize,
}

#[derive(Clone)]
pub struct Shared(Rc<File>, bool);

#[derive(Default)]
pub struct Connection {
    incoming: Vec<u8>,
    first: usize,
    pub sent: Vec<u8>,
    pub room: usize,
    pub piece: usize,
    pub is_closed: bool,
    pub files: VecDeque<usize>,
}

pub struct Machine {
    pub now: u64,
    pub ends: Vec<Connection>,
    pub files: [Rc<File>; FILES],
    pub has_render_node: bool,
    pub fold: Fold,
    waiting: usize,
}

impl Shared {
    pub fn index(&self) -> usize {
        self.0.index
    }
}

impl Memory for Shared {
    fn bytes(&self) -> usize {
        self.0.room.get()
    }

    fn room(&self) -> usize {
        self.0.room.get()
    }

    fn word(&self, _: usize) -> u32 {
        self.0.color.get()
    }

    fn fetch(&self, _: &Layout) {
        self.0.fetches.set(self.0.fetches.get() + 1);
    }

    fn is_a_copy(&self) -> bool {
        self.1
    }
}

impl Connection {
    pub fn receive(&mut self, message: &[u8]) {
        if self.incoming.len() + message.len() <= MOST_INCOMING {
            self.incoming.extend(message);
        }
    }
}

impl Machine {
    pub fn new() -> Self {
        Self {
            now: 1000,
            ends: Vec::new(),
            files: core::array::from_fn(|index| {
                Rc::new(File { room: Cell::new(0), color: Cell::new(0), fetches: Cell::new(0), index })
            }),
            has_render_node: false,
            fold: Fold::default(),
            waiting: 0,
        }
    }

    pub fn connect(&mut self, room: usize, piece: usize) {
        self.ends.push(Connection { room, piece, ..Connection::default() });
        self.waiting += 1;
    }

    pub fn note(&mut self, what: &[u8], numbers: [i64; 3]) {
        self.fold.bytes(what);
        numbers.into_iter().for_each(|number| self.fold.number(number));
    }

    pub fn fold_sent(&mut self) {
        self.ends.iter_mut().for_each(|end| self.fold.bytes(&core::mem::take(&mut end.sent)));
    }

    pub fn fold_users(&mut self) {
        self.files.iter().for_each(|file| self.fold.number(Rc::strong_count(file) as i64 - 1));
    }
}

impl Host for Machine {
    type Memory = Shared;

    fn accept(&mut self) -> Option<End> {
        self.waiting = self.waiting.checked_sub(1)?;
        Some((self.ends.len() - 1 - self.waiting) as End)
    }

    fn receive(&mut self, end: End, out: &mut [u8]) -> Received {
        let end = &mut self.ends[end as usize];
        let waiting = &end.incoming[end.first..];
        if waiting.is_empty() {
            return if end.is_closed { Received::Closed } else { Received::Nothing };
        }
        let len = waiting.len().min(end.piece).min(out.len());
        out[..len].copy_from_slice(&waiting[..len]);
        end.first += len;
        Received::Bytes(len)
    }

    fn send(&mut self, end: End, bytes: &[u8]) -> usize {
        let end = &mut self.ends[end as usize];
        let len = bytes.len().min(end.room);
        end.sent.extend(&bytes[..len]);
        end.room -= len;
        len
    }

    fn close(&mut self, end: End) {
        self.note(b"close", [end.into(), 0, 0]);
    }

    fn process(&self, end: End) -> i32 {
        100 + end
    }

    fn take_memory(&mut self, end: End) -> Option<Shared> {
        let file = self.ends[end as usize].files.pop_front()?;
        Some(Shared(self.files[file].clone(), false))
    }

    fn take_graphics_buffer(&mut self, end: End) -> Option<Shared> {
        self.take_memory(end).map(|Shared(file, _)| Shared(file, true))
    }

    fn give_memory(&mut self, end: End, name: &str, bytes: &[u8]) -> bool {
        self.note(name.as_bytes(), [end.into(), bytes.len() as i64, 0]);
        self.fold.bytes(bytes);
        !self.now.is_multiple_of(5)
    }

    fn ms(&self) -> u64 {
        self.now
    }

    fn cycles(&self) -> u64 {
        self.now
    }

    fn screen_size(&self) -> [u32; 2] {
        [1920, 1080]
    }

    fn buffer_layout(&self) -> Option<[u32; 2]> {
        self.has_render_node.then_some([0x00FF_FFFF, 0xFFFF_FFFF])
    }

    fn log(&self, _: fmt::Arguments) {}
}
