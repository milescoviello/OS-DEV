mod expression;
mod statement;

use alloc::vec::Vec;

use crate::ast::{Accessor, Assign, Ast, Function, FunctionId, Key, List, Node, NodeId};
use crate::heap::{Heap, Str};
use crate::lexer::{Kind, Lexer, Token};
use crate::{MAX_DEPTH, Stop, number};

const MAX_PARAMETERS: usize = 32;

struct FunctionState {
    variables: Vec<Str>,
    uses_arguments: bool,
    is_generator: bool,
    is_async: bool,
}

pub struct Parser<'a, 'h> {
    lexer: Lexer<'a>,
    peeked: Option<Token<'a>>,
    ast: &'h mut Ast,
    heap: &'h mut Heap,
    depth: usize,
    function: FunctionState,
}

#[derive(Clone, Copy)]
struct Place<'a> {
    lexer: Lexer<'a>,
    peeked: Option<Token<'a>>,
}

#[derive(Clone, Copy, Default)]
struct FunctionKind {
    is_generator: bool,
    is_async: bool,
    is_arrow: bool,
}

pub struct Program {
    pub statements: List,
    pub variables: Vec<Str>,
}

impl<'a, 'h> Parser<'a, 'h> {
    pub fn new(source: &'a [u8], ast: &'h mut Ast, heap: &'h mut Heap) -> Self {
        let function =
            FunctionState { variables: Vec::new(), uses_arguments: false, is_generator: false, is_async: false };
        Self { lexer: Lexer::new(source), peeked: None, ast, heap, depth: 0, function }
    }

    pub fn program(mut self) -> Result<Program, Stop> {
        let mut statements = Vec::new();
        loop {
            self.skip_semicolons()?;
            if self.peek()?.kind == Kind::End {
                break;
            }
            let statement = self.statement()?;
            push(&mut statements, statement)?;
        }
        Ok(Program { statements: self.ast.add_list(&statements)?, variables: self.function.variables })
    }

    fn peek(&mut self) -> Result<Token<'a>, Stop> {
        if self.peeked.is_none() {
            self.peeked = Some(self.lexer.next(self.heap)?);
        }
        self.peeked.ok_or(Stop::OutOfMemory)
    }

    fn advance(&mut self) -> Result<Token<'a>, Stop> {
        let token = self.peek()?;
        self.peeked = None;
        Ok(token)
    }

    fn at(&mut self, symbol: &[u8]) -> Result<bool, Stop> {
        Ok(self.peek()?.is_symbol(symbol))
    }

    fn at_keyword(&mut self, keyword: &[u8]) -> Result<bool, Stop> {
        Ok(self.peek()?.is_keyword(keyword))
    }

    fn take(&mut self, symbol: &[u8]) -> Result<bool, Stop> {
        let found = self.at(symbol)?;
        if found {
            self.peeked = None;
        }
        Ok(found)
    }

    fn take_keyword(&mut self, keyword: &[u8]) -> Result<bool, Stop> {
        let found = self.at_keyword(keyword)?;
        if found {
            self.peeked = None;
        }
        Ok(found)
    }

    fn expect(&mut self, symbol: &[u8]) -> Result<(), Stop> {
        if self.advance()?.is_symbol(symbol) { Ok(()) } else { Err(Stop::Failed("syntax: expected punctuation")) }
    }

    fn skip_semicolons(&mut self) -> Result<(), Stop> {
        while self.take(b";")? {}
        Ok(())
    }

    fn place(&self) -> Place<'a> {
        Place { lexer: self.lexer, peeked: self.peeked }
    }

    fn go_back(&mut self, place: Place<'a>) {
        (self.lexer, self.peeked) = (place.lexer, place.peeked);
    }

    fn nested<T>(&mut self, message: &'static str, run: impl FnOnce(&mut Self) -> Result<T, Stop>) -> Result<T, Stop> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Stop::Failed(message));
        }
        let result = run(self);
        self.depth -= 1;
        result
    }

    fn name(&mut self, token: Token) -> Result<Str, Stop> {
        if token.kind == Kind::String { Ok(token.string) } else { self.heap.string(token.text) }
    }

    fn optional_name(&mut self) -> Result<Option<Str>, Stop> {
        if self.peek()?.kind != Kind::Word {
            return Ok(None);
        }
        let token = self.advance()?;
        self.name(token).map(Some)
    }

    fn undefined(&mut self) -> Result<NodeId, Stop> {
        self.ast.add(Node::Undefined)
    }

    fn with_default(&mut self, target: NodeId) -> Result<NodeId, Stop> {
        if !self.take(b"=")? {
            return Ok(target);
        }
        let value = self.assignment()?;
        self.ast.add(Node::Assign { operator: Assign::Plain, target, value })
    }

    fn at_pattern(&mut self) -> Result<bool, Stop> {
        Ok(self.at(b"[")? || self.at(b"{")?)
    }

    fn parameters(&mut self) -> Result<List, Stop> {
        self.expect(b"(")?;
        let mut parameters = Vec::new();
        while !self.at(b")")? && self.peek()?.kind != Kind::End {
            let rest = self.take(b"...")?;
            let parameter = if !rest && self.at_pattern()? {
                let pattern = self.primary()?;
                Some(self.with_default(pattern)?)
            } else {
                let token = self.advance()?;
                if token.kind == Kind::Word {
                    let name = self.name(token)?;
                    let default = if !rest && self.take(b"=")? { Some(self.assignment()?) } else { None };
                    Some(self.ast.add(Node::Parameter { name, default, rest })?)
                } else {
                    None
                }
            };
            if let Some(parameter) = parameter.filter(|_| parameters.len() < MAX_PARAMETERS) {
                push(&mut parameters, parameter)?;
            }
            if rest || !self.take(b",")? {
                break;
            }
        }
        self.expect(b")")?;
        self.ast.add_list(&parameters)
    }

    fn function(&mut self, name: Option<Str>, kind: FunctionKind) -> Result<FunctionId, Stop> {
        let outer = self.enter(kind);
        let parameters = self.parameters()?;
        let body = self.statement()?;
        self.leave(outer, name, parameters, body, kind)
    }

    fn enter(&mut self, kind: FunctionKind) -> FunctionState {
        let is_generator = if kind.is_arrow { self.function.is_generator } else { kind.is_generator };
        let inner =
            FunctionState { variables: Vec::new(), uses_arguments: false, is_generator, is_async: kind.is_async };
        core::mem::replace(&mut self.function, inner)
    }

    fn leave(
        &mut self,
        mut outer: FunctionState,
        name: Option<Str>,
        parameters: List,
        body: NodeId,
        kind: FunctionKind,
    ) -> Result<FunctionId, Stop> {
        let uses_arguments = self.function.uses_arguments;
        outer.uses_arguments |= kind.is_arrow && uses_arguments;
        let inner = core::mem::replace(&mut self.function, outer);
        let variables = self.ast.add_names(&inner.variables)?;
        self.ast.add_function(Function {
            name,
            key: None,
            accessor: None,
            parameters,
            body,
            variables,
            is_arrow: kind.is_arrow,
            is_generator: kind.is_generator,
            is_async: kind.is_async,
            uses_arguments: uses_arguments && !kind.is_arrow,
        })
    }

    fn declare(&mut self, name: Str) -> Result<(), Stop> {
        let known = self.function.variables.iter().any(|&known| self.heap.is_same(known, name));
        if known || name.is_empty() { Ok(()) } else { push(&mut self.function.variables, name) }
    }

    fn method_prefix(&mut self) -> Result<FunctionKind, Stop> {
        let place = self.place();
        let mut kind = FunctionKind::default();
        if self.peek()?.is_word(b"async") {
            self.advance()?;
            let next = self.peek()?;
            kind.is_async = matches!(next.kind, Kind::Word | Kind::Keyword | Kind::String)
                || next.is_symbol(b"*")
                || next.is_symbol(b"[");
            if !kind.is_async {
                self.go_back(place);
            }
        }
        kind.is_generator = self.take(b"*")?;
        Ok(kind)
    }

    fn accessor(&mut self) -> Result<Option<(Accessor, Str)>, Stop> {
        let place = self.place();
        let word = self.peek()?;
        let accessor = match word.text {
            b"get" if word.kind == Kind::Word => Accessor::Get,
            b"set" if word.kind == Kind::Word => Accessor::Set,
            _ => return Ok(None),
        };
        self.advance()?;
        let token = self.peek()?;
        if matches!(token.kind, Kind::Word | Kind::Keyword | Kind::String) {
            self.advance()?;
            if self.at(b"(")? {
                return Ok(Some((accessor, self.name(token)?)));
            }
        }
        self.go_back(place);
        Ok(None)
    }

    fn property_name(&mut self) -> Result<Str, Stop> {
        let token = self.advance()?;
        if token.kind == Kind::Number { self.heap.string(&number::to_text(token.number)) } else { self.name(token) }
    }

    fn computed_key(&mut self) -> Result<Key, Stop> {
        self.expect(b"[")?;
        let key = self.assignment()?;
        self.expect(b"]")?;
        Ok(Key::Computed(key))
    }
}

pub fn push<T>(items: &mut Vec<T>, item: T) -> Result<(), Stop> {
    items.try_reserve(1).map_err(|_| Stop::OutOfMemory)?;
    items.push(item);
    Ok(())
}
