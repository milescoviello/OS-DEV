use alloc::vec::Vec;

use crate::code::{BYTE, Code, DOUBLE_WORD, ONE, ONES, QUAD_WORD, WORD, ZERO, starts_name};
use crate::namespace::{Kind, Name, Namespace};

const LOCALS: u8 = 0x60;
const ARGUMENTS: u8 = 0x68;
const STORE: u8 = 0x70;
const ADD: u8 = 0x72;
const SUBTRACT: u8 = 0x74;
const INCREMENT: u8 = 0x75;
const DECREMENT: u8 = 0x76;
const MULTIPLY: u8 = 0x77;
const DIVIDE: u8 = 0x78;
const SHIFT_LEFT: u8 = 0x79;
const SHIFT_RIGHT: u8 = 0x7A;
const AND: u8 = 0x7B;
const NAND: u8 = 0x7C;
const OR: u8 = 0x7D;
const NOR: u8 = 0x7E;
const XOR: u8 = 0x7F;
const NOT: u8 = 0x80;
const BOTH: u8 = 0x90;
const EITHER: u8 = 0x91;
const NEITHER: u8 = 0x92;
const EQUAL: u8 = 0x93;
const GREATER: u8 = 0x94;
const LESS: u8 = 0x95;
const CONTINUE: u8 = 0x9F;
const IF: u8 = 0xA0;
const ELSE: u8 = 0xA1;
const WHILE: u8 = 0xA2;
const NO_OPERATION: u8 = 0xA3;
const RETURN: u8 = 0xA4;
const BREAK: u8 = 0xA5;

const MOST_STEPS: u32 = 400_000;
const DEEPEST: u32 = 24;
const DEEPEST_TERM: u32 = 64;
const VARIABLES: usize = 15;

enum Flow {
    Next,
    Break,
    Continue,
    Return(u64),
}

struct Frame {
    variables: [u64; VARIABLES],
    depth: u32,
    terms: u32,
}

pub struct Method<'a> {
    pub name: Name,
    pub arguments: u8,
    pub code: &'a [u8],
}

pub struct Machine<'a> {
    pub namespace: &'a Namespace<'a>,
    pub methods: &'a [Method<'a>],
    values: Vec<(Name, u64)>,
    steps: u32,
}

impl<'a> Machine<'a> {
    pub fn new(namespace: &'a Namespace<'a>, methods: &'a [Method<'a>]) -> Self {
        Self { namespace, methods, values: Vec::new(), steps: 0 }
    }

    pub fn call(mut self, name: Name, arguments: &[u64]) -> Option<u64> {
        let (_, code) = self.method(name)?;
        self.run_method(code, arguments, 1)
    }

    fn method(&self, name: Name) -> Option<(usize, Code<'a>)> {
        if let Some(method) = self.methods.iter().find(|method| method.name == name) {
            return Some((method.arguments.into(), Code::new(method.code, 0, method.code.len())));
        }
        let mut methods = self.namespace.of_kind(Kind::Method);
        let method = methods.find(|method| method.name == name && method.start < method.end)?;
        Some((method.arguments.into(), self.namespace.code(method)))
    }

    fn run_method(&mut self, code: Code, arguments: &[u64], depth: u32) -> Option<u64> {
        let mut frame = Frame { variables: [0; VARIABLES], depth, terms: 0 };
        let slots = &mut frame.variables[usize::from(ARGUMENTS - LOCALS)..];
        slots.iter_mut().zip(arguments).for_each(|(slot, &value)| *slot = value);
        match self.run(&mut frame, code)? {
            Flow::Return(value) => Some(value),
            _ => Some(0),
        }
    }

    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= MOST_STEPS).then_some(())
    }

    fn value(&self, name: Name) -> u64 {
        let changed = self.values.iter().find(|(known, _)| *known == name).map(|(_, value)| *value);
        changed.unwrap_or_else(|| {
            let mut same = self.namespace.of_kind(Kind::Name).filter(|object| object.name == name);
            same.find_map(|object| self.namespace.code(object).small_number()).unwrap_or(0)
        })
    }

    fn set(&mut self, name: Name, value: u64) -> Option<()> {
        if let Some(entry) = self.values.iter_mut().find(|(known, _)| *known == name) {
            entry.1 = value;
        } else {
            self.values.try_reserve(1).ok()?;
            self.values.push((name, value));
        }
        Some(())
    }

    fn store(&mut self, frame: &mut Frame, code: &mut Code, value: u64) -> Option<()> {
        match code.peek()? {
            ZERO => {
                code.at += 1;
                Some(())
            }
            variable if let Some(slot) = frame.variables.get_mut(usize::from(variable.wrapping_sub(LOCALS))) => {
                code.at += 1;
                *slot = value;
                Some(())
            }
            byte if starts_name(byte) => match code.name()? {
                Some(name) => self.set(name, value),
                None => Some(()),
            },
            _ => None,
        }
    }

    fn term(&mut self, frame: &mut Frame, code: &mut Code) -> Option<u64> {
        frame.terms += 1;
        let value = if frame.terms <= DEEPEST_TERM { self.term_inside(frame, code) } else { None };
        frame.terms -= 1;
        value
    }

    fn term_inside(&mut self, frame: &mut Frame, code: &mut Code) -> Option<u64> {
        self.step()?;
        let operation = code.next()?;
        match operation {
            ZERO => Some(0),
            ONE => Some(1),
            ONES => Some(u64::MAX),
            BYTE => code.number(1),
            WORD => code.number(2),
            DOUBLE_WORD => code.number(4),
            QUAD_WORD => code.number(8),
            LOCALS..STORE => frame.variables.get(usize::from(operation - LOCALS)).copied(),
            STORE => {
                let value = self.term(frame, code)?;
                self.store(frame, code, value)?;
                Some(value)
            }
            NOT => {
                let value = !self.term(frame, code)?;
                self.store(frame, code, value)?;
                Some(value)
            }
            NEITHER => Some((self.term(frame, code)? == 0).into()),
            INCREMENT | DECREMENT => {
                let mut place = *code;
                let value = match frame.variables.get(usize::from(code.peek()?.wrapping_sub(LOCALS))) {
                    Some(&value) => {
                        code.at += 1;
                        value
                    }
                    None if starts_name(code.peek()?) => code.name()?.map_or(0, |name| self.value(name)),
                    None => return None,
                };
                let value = if operation == INCREMENT { value.wrapping_add(1) } else { value.wrapping_sub(1) };
                self.store(frame, &mut place, value)?;
                Some(value)
            }
            DIVIDE => {
                let (a, b) = (self.term(frame, code)?, self.term(frame, code)?);
                let (quotient, remainder) = (a.checked_div(b).unwrap_or(0), a.checked_rem(b).unwrap_or(0));
                self.store(frame, code, remainder)?;
                self.store(frame, code, quotient)?;
                Some(quotient)
            }
            ADD | SUBTRACT | MULTIPLY..=XOR => {
                let (a, b) = (self.term(frame, code)?, self.term(frame, code)?);
                let value = match operation {
                    ADD => a.wrapping_add(b),
                    SUBTRACT => a.wrapping_sub(b),
                    MULTIPLY => a.wrapping_mul(b),
                    SHIFT_LEFT => a.wrapping_shl(b as u32),
                    SHIFT_RIGHT => a.wrapping_shr(b as u32),
                    AND => a & b,
                    NAND => !(a & b),
                    OR => a | b,
                    NOR => !(a | b),
                    _ => a ^ b,
                };
                self.store(frame, code, value)?;
                Some(value)
            }
            BOTH | EITHER | EQUAL | GREATER | LESS => {
                let (a, b) = (self.term(frame, code)?, self.term(frame, code)?);
                let is_true = match operation {
                    BOTH => a != 0 && b != 0,
                    EITHER => a != 0 || b != 0,
                    EQUAL => a == b,
                    GREATER => a > b,
                    _ => a < b,
                };
                Some(is_true.into())
            }
            byte if starts_name(byte) => {
                code.at -= 1;
                let Some(name) = code.name()? else { return Some(0) };
                let Some((count, body)) = self.method(name) else { return Some(self.value(name)) };
                if frame.depth >= DEEPEST {
                    return None;
                }
                let mut arguments = [0; 7];
                for argument in &mut arguments[..count] {
                    *argument = self.term(frame, code)?;
                }
                self.run_method(body, &arguments, frame.depth + 1)
            }
            _ => None,
        }
    }

    fn run(&mut self, frame: &mut Frame, mut code: Code) -> Option<Flow> {
        while let Some(operation) = code.peek() {
            self.step()?;
            let start = code;
            code.at += 1;
            match operation {
                RETURN => return Some(Flow::Return(self.term(frame, &mut code)?)),
                BREAK => return Some(Flow::Break),
                CONTINUE => return Some(Flow::Continue),
                NO_OPERATION => {}
                ELSE => code.at = code.part_end()?,
                IF => {
                    let end = code.part_end()?;
                    let mut body = code.until(end);
                    let is_true = self.term(frame, &mut body)? != 0;
                    code.at = end;
                    let mut otherwise = None;
                    if code.peek() == Some(ELSE) {
                        code.at += 1;
                        let end = code.part_end()?;
                        otherwise = Some(code.until(end));
                        code.at = end;
                    }
                    if let Some(body) = if is_true { Some(body) } else { otherwise } {
                        match self.run(frame, body)? {
                            Flow::Next => {}
                            flow => return Some(flow),
                        }
                    }
                }
                WHILE => {
                    let end = code.part_end()?;
                    let condition = code.until(end);
                    loop {
                        self.step()?;
                        let mut body = condition;
                        if self.term(frame, &mut body)? == 0 {
                            break;
                        }
                        match self.run(frame, body)? {
                            Flow::Next | Flow::Continue => {}
                            Flow::Break => break,
                            flow @ Flow::Return(_) => return Some(flow),
                        }
                    }
                    code.at = end;
                }
                _ => {
                    code = start;
                    self.term(frame, &mut code)?;
                }
            }
        }
        Some(Flow::Next)
    }
}
