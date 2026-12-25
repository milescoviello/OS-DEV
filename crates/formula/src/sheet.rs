use alloc::vec;
use alloc::vec::Vec;

mod csv;
mod display;
mod functions;
mod references;
mod sort;

use crate::cursor::{Arithmetic, Cursor};
use crate::functions::{E, PI};
pub use display::{Format, shown};
pub use references::{Area, Place, shifted};

pub const COLUMNS: usize = 26;
pub const ROWS: usize = 100;
pub const LONGEST: usize = 47;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Syntax,
    Circular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Empty,
    Text,
    Number(f64),
    Fault(Fault),
}

impl Value {
    pub fn number(self) -> Option<f64> {
        if let Self::Number(number) = self { Some(number) } else { None }
    }
}

pub struct Sheet {
    pub texts: Vec<Vec<u8>>,
    values: Vec<Value>,
}

impl Default for Sheet {
    fn default() -> Self {
        Self { texts: vec![Vec::new(); ROWS * COLUMNS], values: vec![Value::Empty; ROWS * COLUMNS] }
    }
}

impl Sheet {
    pub fn text(&self, place: Place) -> &[u8] {
        &self.texts[place.index()]
    }

    pub fn set_text(&mut self, place: Place, text: &[u8]) {
        self.texts[place.index()] = text[..text.len().min(LONGEST)].into();
    }

    pub fn value(&self, place: Place) -> Value {
        self.values[place.index()]
    }

    pub fn update(&mut self) {
        let mut evaluation = Evaluation { texts: &self.texts, states: vec![State::New; ROWS * COLUMNS], depth: 0 };
        self.values = Place::all().map(|place| evaluation.value(place)).collect();
    }

    pub fn find(&self, text: &[u8], after: Place) -> Option<Place> {
        let is_in = |cell: &[u8]| cell.windows(text.len()).any(|part| part.eq_ignore_ascii_case(text));
        let matches = |place: &Place| {
            let number = self.value(*place).number();
            is_in(self.text(*place)) || number.is_some_and(|number| is_in(shown(number, 40).as_bytes()))
        };
        let count = ROWS * COLUMNS;
        let mut others = (1..=count).map(|step| Place::of_index((after.index() + step) % count));
        if text.is_empty() { None } else { others.find(matches) }
    }
}

#[derive(Clone, Copy)]
enum State {
    New,
    Started { is_circular: bool },
    Done(Value),
}

struct Evaluation<'a> {
    texts: &'a [Vec<u8>],
    states: Vec<State>,
    depth: usize,
}

impl Evaluation<'_> {
    fn value(&mut self, place: Place) -> Value {
        const DEEPEST: usize = 100;
        match self.states[place.index()] {
            State::Done(value) => return value,
            State::Started { .. } => {
                self.states[place.index()] = State::Started { is_circular: true };
                return Value::Fault(Fault::Circular);
            }
            State::New => {}
        }
        let texts = self.texts;
        let value = match &*texts[place.index()] {
            [] => Value::Empty,
            [b'=', ..] if self.depth == DEEPEST => Value::Fault(Fault::Circular),
            [b'=', formula @ ..] => {
                self.states[place.index()] = State::Started { is_circular: false };
                self.depth += 1;
                let result = Formula { cursor: Cursor::new(formula), fault: None, evaluation: self }.result();
                self.depth -= 1;
                match (result, self.states[place.index()]) {
                    (Ok(_), State::Started { is_circular: true }) => Value::Fault(Fault::Circular),
                    (result, _) => result.map_or_else(Value::Fault, Value::Number),
                }
            }
            text => literal(text).map_or(Value::Text, Value::Number),
        };
        self.states[place.index()] = State::Done(value);
        value
    }
}

fn literal(text: &[u8]) -> Option<f64> {
    let text = text.trim_ascii();
    let (is_negative, digits) = match text {
        [b'-', digits @ ..] => (true, digits),
        [b'+', digits @ ..] => (false, digits),
        digits => (false, digits),
    };
    let mut cursor = Cursor::new(digits);
    let number = cursor.number().filter(|_| cursor.peek().is_none())?;
    Some(if is_negative { -number } else { number })
}

type Comparison = fn(&f64, &f64) -> bool;

struct Formula<'a, 'b> {
    cursor: Cursor<'a>,
    fault: Option<Fault>,
    evaluation: &'b mut Evaluation<'a>,
}

impl Formula<'_, '_> {
    fn result(mut self) -> Result<f64, Fault> {
        let value = self.comparison();
        if !self.cursor.is_at_end() {
            return Err(Fault::Syntax);
        }
        self.fault.map_or(Ok(value), Err)
    }

    fn fail(&mut self) -> f64 {
        self.fault = Some(Fault::Syntax);
        0.0
    }

    fn expect(&mut self, text: &[u8]) -> Option<()> {
        let is_next = self.cursor.eat_after_spaces(text);
        if !is_next {
            self.fail();
        }
        is_next.then_some(())
    }

    fn cell(&mut self, place: Place) -> Value {
        let value = self.evaluation.value(place);
        if let Value::Fault(fault) = value {
            self.fault = Some(fault);
        }
        value
    }

    fn cell_number(&mut self, place: Place) -> f64 {
        self.cell(place).number().unwrap_or(0.0)
    }

    fn operator(&mut self) -> Option<Comparison> {
        self.cursor.skip_spaces();
        let operators: [(&[u8], Comparison); 6] =
            [(b"=", f64::eq), (b"<=", f64::le), (b"<>", f64::ne), (b"<", f64::lt), (b">=", f64::ge), (b">", f64::gt)];
        operators.into_iter().find(|(name, _)| self.cursor.eat(name)).map(|(_, operator)| operator)
    }

    fn comparison(&mut self) -> f64 {
        let mut value = self.sum();
        while let Some(operator) = self.operator() {
            value = f64::from(operator(&value, &self.sum()));
        }
        value
    }

    fn factor(&mut self) -> f64 {
        self.cursor.skip_spaces();
        if self.cursor.eat(b"(") {
            let value = self.comparison();
            self.expect(b")");
            return value;
        }
        if self.cursor.eat(b"-") {
            return -self.factor();
        }
        if self.cursor.eat(b"+") {
            return self.factor();
        }
        if let Some(number) = self.cursor.number() {
            return number;
        }
        let start = self.cursor.place();
        if let Some(place) = Place::read(&mut self.cursor) {
            self.cursor.skip_spaces();
            if self.cursor.peek() != Some(b'(') {
                return self.cell_number(place);
            }
            self.cursor.return_to(start);
        }
        self.named()
    }

    fn named(&mut self) -> f64 {
        const LONGEST_NAME: usize = 15;
        if !self.cursor.peek().is_some_and(|byte| byte.is_ascii_alphabetic()) {
            return self.fail();
        }
        let name = self.cursor.word(LONGEST_NAME, |byte| byte.is_ascii_alphanumeric());
        let name = name.to_ascii_lowercase();
        if self.cursor.eat(b"(") {
            return self.call(&name).unwrap_or(0.0);
        }
        match &*name {
            b"pi" => PI,
            b"e" => E,
            _ => self.fail(),
        }
    }
}

impl<'a> Arithmetic<'a> for Formula<'a, '_> {
    fn cursor(&mut self) -> &mut Cursor<'a> {
        &mut self.cursor
    }

    fn operand(&mut self) -> f64 {
        let base = self.factor();
        if self.cursor.eat_after_spaces(b"^") { number::pow(base, self.operand()) } else { base }
    }
}
