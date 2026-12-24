use crate::heap::{Kind, ObjectId};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

impl<H: Host> Machine<H> {
    pub fn print(&mut self, arguments: &[Value]) -> Eval {
        for (at, &value) in arguments.iter().enumerate() {
            if at > 0 {
                self.print_text(names::SPACE);
            }
            let text = self.as_text(value)?;
            self.print_text(text);
        }
        self.print_text(names::NEW_LINE);
        Ok(Value::Undefined)
    }

    pub fn document_write(&mut self, arguments: &[Value]) -> Eval {
        for &value in arguments {
            let text = self.as_text(value)?;
            if !self.host.write(self.heap.text(text)) {
                self.print_text(text);
            }
        }
        Ok(Value::Undefined)
    }

    pub fn stored_item(&mut self, arguments: &[Value]) -> Eval {
        let key = self.as_text(nth(arguments, 0))?;
        match self.host.stored(self.heap.text(key)) {
            Some(value) => self.heap.string(&value).map(Value::String),
            None => Ok(Value::Null),
        }
    }

    pub fn store_item(&mut self, arguments: &[Value]) -> Eval {
        let (key, value) = first_two(arguments);
        let (key, value) = (self.as_text(key)?, self.as_text(value)?);
        self.host.store(self.heap.text(key), self.heap.text(value));
        Ok(Value::Undefined)
    }

    pub fn remove_item(&mut self, arguments: &[Value]) -> Eval {
        let key = self.as_text(nth(arguments, 0))?;
        self.host.remove_stored(self.heap.text(key));
        Ok(Value::Undefined)
    }

    pub fn clear_items(&mut self, _: &[Value]) -> Eval {
        self.host.clear_stored();
        Ok(Value::Undefined)
    }

    pub fn new_location(&mut self) -> Result<ObjectId, Stop> {
        let url = self.heap.string(&self.location)?;
        let bytes = self.heap.text(url);
        let schemes: [(&[u8], usize, bool); 3] = [(b"https://", 6, true), (b"http://", 5, true), (b"file:", 5, false)];
        let known = schemes.into_iter().find(|(start, ..)| bytes.starts_with(start));
        let (start, protocol, has_host) = known.map_or((0, 0, false), |(start, name, has)| (start.len(), name, has));
        let from = |at: usize, ends: &[u8]| {
            bytes[at..].iter().position(|byte| ends.contains(byte)).map_or(bytes.len(), |offset| at + offset)
        };
        let path = if has_host { from(start, b"/?") } else { start };
        let search = from(path, b"?");
        let location = self.heap.new_object(Kind::Plain)?;
        for (name, part) in [
            (names::HREF, url),
            (names::PROTOCOL, url.slice(0, protocol)),
            (names::HOST, url.slice(start, path)),
            (names::PATH_NAME, url.slice(path, search)),
            (names::SEARCH, url.slice(search, url.len())),
        ] {
            self.heap.set(location, name, part.into())?;
        }
        Ok(location)
    }
}
