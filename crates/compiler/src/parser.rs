use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::machine::DATA_START;
use crate::tokens::{Keyword, Token, Tokens};
use crate::{INT_SIZE, Library, Operator, Program, Step};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub what: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Type {
    is_char: bool,
    stars: u32,
}

const CHAR: Type = Type { is_char: true, stars: 0 };
const INT: Type = Type { is_char: false, stars: 0 };

impl Type {
    fn size(self) -> i64 {
        if self == CHAR { 1 } else { INT_SIZE as i64 }
    }

    fn target(self) -> Option<Self> {
        Some(Self { stars: self.stars.checked_sub(1)?, ..self })
    }

    fn step(self) -> i64 {
        self.target().map_or(1, Self::size)
    }

    fn load(self) -> Step {
        if self == CHAR { Step::LoadChar } else { Step::LoadInt }
    }

    fn store(self) -> Step {
        if self == CHAR { Step::StoreChar } else { Step::StoreInt }
    }
}

#[derive(Clone, Copy, Debug)]
enum Meaning {
    Constant(i64),
    Function(usize),
    Library(Library),
    Global(i64),
    Local(i64),
}

type Names<'a> = BTreeMap<&'a [u8], (Meaning, Type)>;

struct Parser<'a> {
    tokens: Tokens<'a>,
    token: Token<'a>,
    steps: Vec<Step>,
    globals: Names<'a>,
    locals: Names<'a>,
    kind: Type,
    depth: usize,
}

type Outcome<T = ()> = Result<T, Error>;

const LIBRARY: [(&[u8], Library); 9] = [
    (b"open", Library::Open),
    (b"read", Library::Read),
    (b"close", Library::Close),
    (b"printf", Library::Print),
    (b"malloc", Library::Allocate),
    (b"free", Library::Free),
    (b"memset", Library::Fill),
    (b"memcmp", Library::Compare),
    (b"exit", Library::Exit),
];

pub fn compile(source: &[u8]) -> Result<Program, Error> {
    let mut tokens = Tokens::new(source, alloc::vec![0; DATA_START]);
    let token = tokens.next();
    let globals = LIBRARY.map(|(name, function)| (name, (Meaning::Library(function), INT)));
    let steps = [Step::Push, Step::CallLibrary(Library::Exit, 1)].into();
    let mut parser =
        Parser { tokens, token, steps, globals: globals.into(), locals: Names::new(), kind: INT, depth: 0 };
    while parser.token != Token::End {
        parser.declaration()?;
    }
    let Some(&(Meaning::Function(start), _)) = parser.globals.get(&b"main"[..]) else {
        return parser.fail("main() not defined");
    };
    Ok(Program { steps: parser.steps, start, data: parser.tokens.data })
}

impl<'a> Parser<'a> {
    fn fail<T>(&self, what: &'static str) -> Outcome<T> {
        Err(Error { line: self.tokens.line, what })
    }

    fn next(&mut self) {
        self.token = self.tokens.next();
    }

    fn follows(&mut self, token: Token) -> bool {
        let follows = self.token == token;
        if follows {
            self.next();
        }
        follows
    }

    fn expect(&mut self, mark: u8, what: &'static str) -> Outcome {
        if self.follows(Token::Mark(mark)) { Ok(()) } else { self.fail(what) }
    }

    fn add(&mut self, step: Step) {
        self.steps.push(step);
    }

    fn base_type(&mut self) -> Option<Type> {
        let base = match self.token {
            Token::Keyword(Keyword::Int) => INT,
            Token::Keyword(Keyword::Char) => CHAR,
            _ => return None,
        };
        self.next();
        Some(base)
    }

    fn stars(&mut self, mut kind: Type) -> Type {
        while self.follows(Token::Operator(Operator::Multiply)) {
            kind.stars += 1;
        }
        kind
    }

    fn name(&mut self, what: &'static str) -> Outcome<&'a [u8]> {
        let Token::Name(name) = self.token else { return self.fail(what) };
        self.next();
        Ok(name)
    }

    fn declaration(&mut self) -> Outcome {
        if self.follows(Token::Keyword(Keyword::Enum)) {
            self.constants()?;
        }
        let base = self.base_type().unwrap_or(INT);
        while !matches!(self.token, Token::Mark(b';' | b'}')) {
            let kind = self.stars(base);
            let name = self.name("bad global declaration")?;
            if self.globals.contains_key(name) {
                return self.fail("duplicate global definition");
            }
            if self.follows(Token::Mark(b'(')) {
                self.globals.insert(name, (Meaning::Function(self.steps.len()), kind));
                self.function()?;
            } else {
                self.align_data();
                let address = self.tokens.data.len();
                self.tokens.data.resize(address + INT_SIZE, 0);
                self.globals.insert(name, (Meaning::Global(address as i64), kind));
            }
            self.follows(Token::Mark(b','));
        }
        self.next();
        Ok(())
    }

    fn align_data(&mut self) {
        let len = self.tokens.data.len().next_multiple_of(INT_SIZE);
        self.tokens.data.resize(len, 0);
    }

    fn constants(&mut self) -> Outcome {
        if self.token != Token::Mark(b'{') {
            self.next();
        }
        if !self.follows(Token::Mark(b'{')) {
            return Ok(());
        }
        let mut value = 0;
        while !self.follows(Token::Mark(b'}')) {
            let name = self.name("bad enum identifier")?;
            if self.follows(Token::Operator(Operator::Assign)) {
                let Token::Number(number) = self.token else { return self.fail("bad enum initializer") };
                value = number;
                self.next();
            }
            self.globals.insert(name, (Meaning::Constant(value), INT));
            value += 1;
            self.follows(Token::Mark(b','));
        }
        Ok(())
    }

    fn local(&mut self, base: Type, place: i64, errors: [&'static str; 2]) -> Outcome {
        let kind = self.stars(base);
        let name = self.name(errors[0])?;
        if self.locals.insert(name, (Meaning::Local(place), kind)).is_some() {
            return self.fail(errors[1]);
        }
        self.follows(Token::Mark(b','));
        Ok(())
    }

    /// The parameters lie above the frame, below them the return address and the frame of the caller.
    fn function(&mut self) -> Outcome {
        self.locals.clear();
        let mut count = 0;
        while !self.follows(Token::Mark(b')')) {
            let base = self.base_type().unwrap_or(INT);
            self.local(base, count, ["bad parameter declaration", "duplicate parameter definition"])?;
            count += 1;
        }
        self.expect(b'{', "bad function definition")?;
        for (meaning, _) in self.locals.values_mut() {
            if let Meaning::Local(place) = meaning {
                *place = count + 1 - *place;
            }
        }
        let mut locals = 0;
        while let Some(base) = self.base_type() {
            while !self.follows(Token::Mark(b';')) {
                locals += 1;
                self.local(base, -locals, ["bad local declaration", "duplicate local definition"])?;
            }
        }
        self.add(Step::Enter(locals as usize));
        while self.token != Token::Mark(b'}') {
            self.statement()?;
        }
        self.add(Step::Leave);
        self.locals.clear();
        Ok(())
    }

    fn deeper<T>(&mut self, run: impl FnOnce(&mut Self) -> Outcome<T>) -> Outcome<T> {
        const DEEPEST: usize = 200;
        if self.depth == DEEPEST {
            return self.fail("nested too deeply");
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }

    fn statement(&mut self) -> Outcome {
        self.deeper(Self::statement_inside)
    }

    fn condition(&mut self) -> Outcome<usize> {
        self.expect(b'(', "open paren expected")?;
        self.expression(Operator::Assign)?;
        self.expect(b')', "close paren expected")?;
        self.add(Step::JumpIfZero(0));
        Ok(self.steps.len() - 1)
    }

    fn statement_inside(&mut self) -> Outcome {
        match self.token {
            Token::Keyword(Keyword::If) => {
                self.next();
                let mut jump = self.condition()?;
                self.statement()?;
                if self.follows(Token::Keyword(Keyword::Else)) {
                    self.add(Step::Jump(0));
                    self.steps[jump] = Step::JumpIfZero(self.steps.len());
                    jump = self.steps.len() - 1;
                    self.statement()?;
                    self.steps[jump] = Step::Jump(self.steps.len());
                } else {
                    self.steps[jump] = Step::JumpIfZero(self.steps.len());
                }
            }
            Token::Keyword(Keyword::While) => {
                self.next();
                let start = self.steps.len();
                let jump = self.condition()?;
                self.statement()?;
                self.add(Step::Jump(start));
                self.steps[jump] = Step::JumpIfZero(self.steps.len());
            }
            Token::Keyword(Keyword::Return) => {
                self.next();
                if self.token != Token::Mark(b';') {
                    self.expression(Operator::Assign)?;
                }
                self.add(Step::Leave);
                self.expect(b';', "semicolon expected")?;
            }
            Token::Mark(b'{') => {
                self.next();
                while !self.follows(Token::Mark(b'}')) {
                    self.statement()?;
                }
            }
            Token::Mark(b';') => self.next(),
            _ => {
                self.expression(Operator::Assign)?;
                self.expect(b';', "semicolon expected")?;
            }
        }
        Ok(())
    }

    fn expression(&mut self, level: Operator) -> Outcome {
        self.deeper(|parser| {
            parser.operand()?;
            while let Token::Operator(operator) = parser.token
                && operator >= level
            {
                parser.next();
                parser.operation(operator)?;
            }
            Ok(())
        })
    }

    fn number(&mut self, value: i64) {
        self.add(Step::Number(value));
        self.kind = INT;
    }

    fn operand(&mut self) -> Outcome {
        let token = self.token;
        if token == Token::End {
            return self.fail("unexpected eof in expression");
        }
        self.next();
        match token {
            Token::Number(value) => self.number(value),
            Token::Text(start) => {
                while matches!(self.token, Token::Text(_)) {
                    self.next();
                }
                self.tokens.data.push(0);
                self.align_data();
                self.add(Step::Number(start as i64));
                self.kind = Type { stars: 1, ..CHAR };
            }
            Token::Keyword(Keyword::Sizeof) => {
                self.expect(b'(', "open paren expected in sizeof")?;
                let base = self.base_type().unwrap_or(INT);
                let kind = self.stars(base);
                self.expect(b')', "close paren expected in sizeof")?;
                self.number(kind.size());
            }
            Token::Name(name) => self.named(name)?,
            Token::Mark(b'(') => self.in_parentheses()?,
            Token::Mark(b'!') => {
                self.expression(Operator::Increment)?;
                self.combine_with(0, Operator::Equal);
            }
            Token::Mark(b'~') => {
                self.expression(Operator::Increment)?;
                self.combine_with(-1, Operator::Xor);
            }
            Token::Operator(operator) => self.signed(operator)?,
            _ => return self.fail("bad expression"),
        }
        Ok(())
    }

    fn combine_with(&mut self, value: i64, operator: Operator) {
        self.add(Step::Push);
        self.number(value);
        self.add(Step::Combine(operator));
    }

    fn named(&mut self, name: &'a [u8]) -> Outcome {
        let known = self.locals.get(name).or_else(|| self.globals.get(name)).copied();
        if self.follows(Token::Mark(b'(')) {
            return self.call(known);
        }
        let Some((meaning, kind)) = known else { return self.fail("undefined variable") };
        match meaning {
            Meaning::Constant(value) => {
                self.number(value);
                return Ok(());
            }
            Meaning::Local(place) => self.add(Step::Local(place)),
            Meaning::Global(address) => self.add(Step::Number(address)),
            _ => return self.fail("undefined variable"),
        }
        self.add(kind.load());
        self.kind = kind;
        Ok(())
    }

    fn call(&mut self, known: Option<(Meaning, Type)>) -> Outcome {
        let mut count = 0;
        while !self.follows(Token::Mark(b')')) {
            self.expression(Operator::Assign)?;
            self.add(Step::Push);
            count += 1;
            self.follows(Token::Mark(b','));
        }
        self.kind = match known {
            Some((Meaning::Library(function), kind)) => {
                self.add(Step::CallLibrary(function, count));
                kind
            }
            Some((Meaning::Function(start), kind)) => {
                self.add(Step::Call(start));
                kind
            }
            _ => return self.fail("bad function call"),
        };
        if count > 0 {
            self.add(Step::Drop(count));
        }
        Ok(())
    }

    fn in_parentheses(&mut self) -> Outcome {
        if let Some(base) = self.base_type() {
            let kind = self.stars(base);
            self.expect(b')', "bad cast")?;
            self.expression(Operator::Increment)?;
            self.kind = kind;
            return Ok(());
        }
        self.expression(Operator::Assign)?;
        self.expect(b')', "close paren expected")
    }

    fn signed(&mut self, operator: Operator) -> Outcome {
        match operator {
            Operator::Multiply => {
                self.expression(Operator::Increment)?;
                let Some(kind) = self.kind.target() else { return self.fail("bad dereference") };
                self.add(kind.load());
                self.kind = kind;
            }
            Operator::And => {
                self.expression(Operator::Increment)?;
                self.take_load("bad address-of")?;
                self.kind.stars += 1;
            }
            Operator::Add => {
                self.expression(Operator::Increment)?;
                self.kind = INT;
            }
            Operator::Subtract => {
                if let Token::Number(value) = self.token {
                    self.next();
                    self.number(value.wrapping_neg());
                } else {
                    self.add(Step::Number(-1));
                    self.add(Step::Push);
                    self.expression(Operator::Increment)?;
                    self.add(Step::Combine(Operator::Multiply));
                    self.kind = INT;
                }
            }
            Operator::Increment | Operator::Decrement => {
                self.expression(Operator::Increment)?;
                self.change_by_one(operator, "bad lvalue in pre-increment")?;
            }
            _ => return self.fail("bad expression"),
        }
        Ok(())
    }

    /// Whatever has an address ends in the step that loads from it.
    fn take_load(&mut self, what: &'static str) -> Outcome<Step> {
        match self.steps.pop() {
            Some(step @ (Step::LoadInt | Step::LoadChar)) => Ok(step),
            _ => self.fail(what),
        }
    }

    fn add_step_size(&mut self, operator: Operator) {
        self.add(Step::Push);
        self.add(Step::Number(self.kind.step()));
        self.add(Step::Combine(if operator == Operator::Increment { Operator::Add } else { Operator::Subtract }));
    }

    fn change_by_one(&mut self, operator: Operator, what: &'static str) -> Outcome {
        let load = self.take_load(what)?;
        self.add(Step::Push);
        self.add(load);
        self.add_step_size(operator);
        self.add(self.kind.store());
        Ok(())
    }

    fn scale(&mut self, kind: Type) {
        if kind.step() > 1 {
            self.add(Step::Push);
            self.add(Step::Number(kind.step()));
            self.add(Step::Combine(Operator::Multiply));
        }
    }

    fn operation(&mut self, operator: Operator) -> Outcome {
        let kind = self.kind;
        match operator {
            Operator::Assign => {
                self.take_load("bad lvalue in assignment")?;
                self.add(Step::Push);
                self.expression(Operator::Assign)?;
                self.add(kind.store());
                self.kind = kind;
            }
            Operator::Condition => {
                self.add(Step::JumpIfZero(0));
                let first = self.steps.len() - 1;
                self.expression(Operator::Assign)?;
                self.expect(b':', "conditional missing colon")?;
                self.add(Step::Jump(0));
                let second = self.steps.len() - 1;
                self.steps[first] = Step::JumpIfZero(second + 1);
                self.expression(Operator::Condition)?;
                self.steps[second] = Step::Jump(self.steps.len());
            }
            Operator::OrElse | Operator::AndThen => {
                let is_or = operator == Operator::OrElse;
                self.add(Step::Jump(0));
                let jump = self.steps.len() - 1;
                self.expression(if is_or { Operator::AndThen } else { Operator::Or })?;
                let end = self.steps.len();
                self.steps[jump] = if is_or { Step::JumpUnlessZero(end) } else { Step::JumpIfZero(end) };
                self.kind = INT;
            }
            Operator::Add => {
                self.add(Step::Push);
                self.expression(Operator::Multiply)?;
                self.scale(kind);
                self.add(Step::Combine(Operator::Add));
                self.kind = kind;
            }
            Operator::Subtract => self.subtract(kind)?,
            Operator::Increment | Operator::Decrement => {
                self.change_by_one(operator, "bad lvalue in post-increment")?;
                let back = if operator == Operator::Increment { Operator::Decrement } else { Operator::Increment };
                self.add_step_size(back);
            }
            Operator::Index => {
                self.add(Step::Push);
                self.expression(Operator::Assign)?;
                self.expect(b']', "close bracket expected")?;
                let Some(target) = kind.target() else { return self.fail("pointer type expected") };
                self.scale(kind);
                self.add(Step::Combine(Operator::Add));
                self.add(target.load());
                self.kind = target;
            }
            _ => {
                self.add(Step::Push);
                self.expression(level_after(operator))?;
                self.add(Step::Combine(operator));
                self.kind = INT;
            }
        }
        Ok(())
    }

    fn subtract(&mut self, kind: Type) -> Outcome {
        self.add(Step::Push);
        self.expression(Operator::Multiply)?;
        if kind.step() > 1 && kind == self.kind {
            self.add(Step::Combine(Operator::Subtract));
            self.add(Step::Push);
            self.add(Step::Number(kind.step()));
            self.add(Step::Combine(Operator::Divide));
            self.kind = INT;
        } else {
            self.scale(kind);
            self.add(Step::Combine(Operator::Subtract));
            self.kind = kind;
        }
        Ok(())
    }
}

fn level_after(operator: Operator) -> Operator {
    match operator {
        Operator::Or => Operator::Xor,
        Operator::Xor => Operator::And,
        Operator::And => Operator::Equal,
        Operator::Equal | Operator::NotEqual => Operator::Less,
        Operator::Less | Operator::Greater | Operator::AtMost | Operator::AtLeast => Operator::ShiftLeft,
        Operator::ShiftLeft | Operator::ShiftRight => Operator::Add,
        _ => Operator::Increment,
    }
}
