use alloc::vec::Vec;

use crate::code::{ALIAS, Code, EXTENDED, METHOD, NAME, ONE, PACKAGE, SCOPE, ZERO};
use crate::tables::HEADER;

const MUTEX: u8 = 0x01;
const EVENT: u8 = 0x02;
const REGION: u8 = 0x80;
const FIELD: u8 = 0x81;
const DEVICE: u8 = 0x82;
const PROCESSOR: u8 = 0x83;
const POWER_RESOURCE: u8 = 0x84;
const THERMAL_ZONE: u8 = 0x85;

const DEEPEST: usize = 24;

pub type Name = [u8; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Scope = 1,
    Device,
    Method,
    Name,
    Region,
    Field,
    Processor,
    PowerResource,
    ThermalZone,
    Mutex,
    Event,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub name: Name,
    pub kind: Kind,
    pub arguments: u8,
    pub start: usize,
    pub end: usize,
}

pub struct Namespace<'a> {
    pub definitions: &'a [u8],
    pub objects: Vec<Object>,
}

impl<'a> Namespace<'a> {
    pub fn parse(definitions: &'a [u8]) -> Self {
        let mut namespace = Self { definitions, objects: Vec::new() };
        if definitions.len() > HEADER {
            namespace.list(Code::new(definitions, HEADER, definitions.len()), 0);
        }
        namespace
    }

    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Object> {
        self.objects.iter().filter(move |object| object.kind == kind)
    }

    pub fn find(&self, kind: Kind, name: Name) -> Option<&Object> {
        self.of_kind(kind).find(|object| object.name == name)
    }

    pub fn code(&self, object: &Object) -> Code<'a> {
        Code::new(self.definitions, object.start, object.end)
    }

    pub fn sleep_values(&self) -> Option<[u8; 2]> {
        let mut code = self.code(self.find(Kind::Name, *b"_S5_")?);
        if code.next()? != PACKAGE {
            return None;
        }
        code.part_end()?;
        let len = code.next()?;
        let (first, second) = (code.small_number()?, code.small_number()?);
        (len >= 2).then_some([first as u8, second as u8])
    }

    fn add(&mut self, name: Option<Name>, kind: Kind, arguments: u8, body: Code) {
        if let Some(name) = name.filter(|name| name[0] != 0)
            && self.objects.try_reserve(1).is_ok()
        {
            self.objects.push(Object { name, kind, arguments, start: body.at, end: body.end });
        }
    }

    fn list(&mut self, mut code: Code, depth: usize) {
        while depth <= DEEPEST && !code.is_at_end() {
            if self.term(&mut code, depth).is_none() {
                return;
            }
        }
    }

    fn term(&mut self, code: &mut Code, depth: usize) -> Option<()> {
        match code.next()? {
            SCOPE => self.scope(code, Kind::Scope, depth),
            METHOD => {
                let end = code.part_end()?;
                let name = code.name()?;
                let flags = code.next()?;
                self.add(name, Kind::Method, flags & 7, code.until(end));
                code.at = end;
                Some(())
            }
            NAME => {
                let name = code.name()?;
                self.add(name, Kind::Name, 0, *code);
                code.skip_data()
            }
            ALIAS => {
                code.name()?;
                let name = code.name()?;
                self.add(name, Kind::Name, 0, code.until(0));
                Some(())
            }
            EXTENDED => self.extended(code, depth),
            _ => None,
        }
    }

    fn scope(&mut self, code: &mut Code, kind: Kind, depth: usize) -> Option<()> {
        let end = code.part_end()?;
        let name = code.name()?;
        self.add(name, kind, 0, code.until(end));
        self.list(code.until(end), depth + 1);
        code.at = end;
        Some(())
    }

    fn extended(&mut self, code: &mut Code, depth: usize) -> Option<()> {
        match code.next()? {
            DEVICE => self.scope(code, Kind::Device, depth),
            kind @ (PROCESSOR | POWER_RESOURCE | THERMAL_ZONE) => {
                let end = code.part_end()?;
                let name = code.name()?;
                let kind = match kind {
                    PROCESSOR => Kind::Processor,
                    POWER_RESOURCE => Kind::PowerResource,
                    _ => Kind::ThermalZone,
                };
                self.add(name, kind, 0, code.until(end));
                code.at = end;
                Some(())
            }
            FIELD => {
                let end = code.part_end()?;
                code.name()?;
                code.at += 1;
                let mut fields = code.until(end);
                while self.field(&mut fields).is_some() {}
                code.at = end;
                Some(())
            }
            REGION => {
                let name = code.name()?;
                self.add(name, Kind::Region, 0, *code);
                code.at += 1;
                code.skip_data()?;
                code.skip_data()
            }
            MUTEX => {
                let name = code.name()?;
                self.add(name, Kind::Mutex, 0, *code);
                code.at += 1;
                Some(())
            }
            EVENT => {
                let name = code.name()?;
                self.add(name, Kind::Event, 0, *code);
                Some(())
            }
            _ => None,
        }
    }

    fn field(&mut self, code: &mut Code) -> Option<()> {
        match code.peek()? {
            ZERO => code.at += 1,
            ONE => {
                code.at += 3;
                return Some(());
            }
            b'_' | b'A'..=b'Z' => {
                let name = [code.next()?, code.next()?, code.next()?, code.next()?];
                let place = *code;
                code.part_end()?;
                self.add(Some(name), Kind::Field, 0, place);
                return Some(());
            }
            _ => return None,
        }
        code.part_end().map(|_| ())
    }
}
