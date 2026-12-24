use alloc::vec::Vec;

use crate::ast::Ast;
use crate::heap::{Heap, Kind, ObjectId, ScopeId};
use crate::machine::Machine;
use crate::parser::Parser;
use crate::value::Value;
use crate::{Host, Stop, names};

const MAX_MESSAGE: usize = 127;

pub struct Engine<H> {
    machine: Machine<H>,
}

pub struct Outcome {
    pub output: Vec<u8>,
    pub failed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    None,
    New,
    Same,
}

impl<H: Host> Engine<H> {
    pub fn new(host: H, limit: usize) -> Self {
        Self { machine: Machine::new(host, limit) }
    }

    pub fn host(&mut self) -> &mut H {
        &mut self.machine.host
    }

    pub fn set_location(&mut self, url: &[u8]) {
        self.machine.location = url.to_vec();
    }

    pub fn run(&mut self, source: &[u8], room: usize) -> Outcome {
        self.execute(source, room, Page::None)
    }

    pub fn load(&mut self, source: &[u8], room: usize) -> Outcome {
        self.execute(source, room, Page::New)
    }

    pub fn run_in_page(&mut self, source: &[u8], room: usize) -> Outcome {
        self.execute(source, room, Page::Same)
    }

    pub fn close_page(&mut self) {
        self.machine.global = None;
        self.machine.handlers = None;
        self.machine.heap = Heap::empty(self.machine.heap.limit());
        self.machine.ast = Ast::default();
    }

    pub fn fire(&mut self, element: &[u8], event: &[u8], room: usize) -> Option<Outcome> {
        let handlers = self.machine.handlers?;
        self.begin(room);
        let result = self.fire_in(handlers, element, event).transpose()?;
        Some(self.finish(result))
    }

    fn fire_in(&mut self, handlers: ObjectId, element: &[u8], event: &[u8]) -> Result<Option<()>, Stop> {
        let (element, event) = (self.machine.heap.string(element)?, self.machine.heap.string(event)?);
        let key = self.machine.heap.join(&[event, names::SPACE, element])?;
        let Some(handler) = self.machine.heap.get(handlers, key) else { return Ok(None) };
        let target = self.machine.named_element(element)?;
        let details = self.machine.heap.new_object(Kind::Plain)?;
        self.machine.heap.set(details, names::TYPE, event.into())?;
        self.machine.heap.set(details, names::TARGET, target)?;
        self.machine.call(handler, target, &[Value::Object(details)])?;
        self.machine.run_timers().map(Some)
    }

    fn start(&mut self, page: Page) -> Result<ScopeId, Stop> {
        self.close_page();
        self.machine.heap.add_names()?;
        let global = self.machine.heap.new_scope(None)?;
        self.machine.install_globals(global)?;
        if page != Page::None {
            self.machine.handlers = Some(self.machine.heap.new_object(Kind::Plain)?);
        }
        self.machine.global = Some(global);
        Ok(global)
    }

    fn begin(&mut self, room: usize) {
        self.machine.depth = 0;
        self.machine.generated = None;
        self.machine.new_target = Value::Undefined;
        self.machine.timers.clear();
        self.machine.output = Vec::new();
        self.machine.room = room;
    }

    fn execute(&mut self, source: &[u8], room: usize, page: Page) -> Outcome {
        self.begin(room);
        let result = self.execute_source(source, page);
        self.finish(result)
    }

    fn execute_source(&mut self, source: &[u8], page: Page) -> Result<(), Stop> {
        let global = match self.machine.global.filter(|_| page == Page::Same) {
            Some(global) => global,
            None => self.start(page)?,
        };
        let program = Parser::new(source, &mut self.machine.ast, &mut self.machine.heap).program()?;
        for name in program.variables {
            self.machine.declare(global, name)?;
        }
        self.machine.statements(program.statements, global)?;
        self.machine.run_timers()
    }

    fn finish(&mut self, result: Result<(), Stop>) -> Outcome {
        if let Err(stop) = result {
            self.machine.depth = 0;
            let message = match stop {
                Stop::Thrown(value) => self.machine.as_text(value).map(|text| self.machine.heap.text(text).to_vec()),
                Stop::Failed(message) => Ok(message.as_bytes().to_vec()),
                Stop::OutOfMemory => Ok(b"out of memory (arena)".to_vec()),
            };
            let mut message = message.unwrap_or_else(|_| b"error".to_vec());
            message.truncate(MAX_MESSAGE);
            self.put_bytes(&[b"\n[js error: ", message.as_slice(), b"]\n"].concat());
        }
        Outcome { output: core::mem::take(&mut self.machine.output), failed: result.is_err() }
    }

    fn put_bytes(&mut self, text: &[u8]) {
        let len = text.len().min(self.machine.room - self.machine.output.len());
        if self.machine.output.try_reserve(len).is_ok() {
            self.machine.output.extend_from_slice(&text[..len]);
        }
    }
}
