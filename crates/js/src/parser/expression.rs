use alloc::vec::Vec;

use super::{FunctionKind, Parser, push};
use crate::Stop;
use crate::ast::{Accessor, Assign, Binary, Class, FunctionId, Key, List, Logical, Node, NodeId, Unary};
use crate::heap::Heap;
use crate::lexer::{Kind, Lexer, Token, end_of_hole, unescape, unicode_escape};
use crate::names;

const MAX_ARROW_PARAMETERS: usize = 16;

#[derive(Clone, Copy)]
enum Infix {
    Binary(Binary),
    Logical(Logical),
}

const POWER: u8 = 12;

fn infix(token: &Token) -> Option<(Infix, u8)> {
    use Infix::{Binary as B, Logical as L};
    if !matches!(token.kind, Kind::Symbol | Kind::Keyword) {
        return None;
    }
    Some(match token.text {
        b"**" => (B(Binary::Power), POWER),
        b"*" => (B(Binary::Multiply), 11),
        b"/" => (B(Binary::Divide), 11),
        b"%" => (B(Binary::Remainder), 11),
        b"+" => (B(Binary::Add), 10),
        b"-" => (B(Binary::Subtract), 10),
        b"<<" => (B(Binary::ShiftLeft), 9),
        b">>" => (B(Binary::ShiftRight), 9),
        b">>>" => (B(Binary::ShiftRightUnsigned), 9),
        b"<" => (B(Binary::Less), 8),
        b">" => (B(Binary::Greater), 8),
        b"<=" => (B(Binary::LessOrEqual), 8),
        b">=" => (B(Binary::GreaterOrEqual), 8),
        b"in" => (B(Binary::In), 8),
        b"instanceof" => (B(Binary::InstanceOf), 8),
        b"===" => (B(Binary::Equal), 7),
        b"!==" => (B(Binary::NotEqual), 7),
        b"==" => (B(Binary::LooseEqual), 7),
        b"!=" => (B(Binary::LooseNotEqual), 7),
        b"&" => (B(Binary::BitAnd), 6),
        b"^" => (B(Binary::BitXor), 5),
        b"|" => (B(Binary::BitOr), 4),
        b"&&" => (L(Logical::And), 3),
        b"||" => (L(Logical::Or), 2),
        b"??" => (L(Logical::Nullish), 2),
        _ => return None,
    })
}

fn assignment_operator(token: &Token) -> Option<Assign> {
    if token.kind != Kind::Symbol {
        return None;
    }
    Some(match token.text {
        b"=" => Assign::Plain,
        b"+=" => Assign::With(Binary::Add),
        b"-=" => Assign::With(Binary::Subtract),
        b"*=" => Assign::With(Binary::Multiply),
        b"/=" => Assign::With(Binary::Divide),
        b"%=" => Assign::With(Binary::Remainder),
        b"**=" => Assign::With(Binary::Power),
        b"&=" => Assign::With(Binary::BitAnd),
        b"|=" => Assign::With(Binary::BitOr),
        b"^=" => Assign::With(Binary::BitXor),
        b"<<=" => Assign::With(Binary::ShiftLeft),
        b">>=" => Assign::With(Binary::ShiftRight),
        b">>>=" => Assign::With(Binary::ShiftRightUnsigned),
        b"||=" => Assign::If(Logical::Or),
        b"&&=" => Assign::If(Logical::And),
        b"??=" => Assign::If(Logical::Nullish),
        _ => return None,
    })
}

struct TemplateParts {
    texts: Vec<NodeId>,
    values: Vec<NodeId>,
}

impl<'a> Parser<'a, '_> {
    pub fn expression(&mut self) -> Result<NodeId, Stop> {
        let mut node = self.assignment()?;
        while self.take(b",")? {
            node = self.assignment()?;
        }
        Ok(node)
    }

    pub fn assignment(&mut self) -> Result<NodeId, Stop> {
        self.nested("max recursion", |parser| {
            if parser.function.is_generator && parser.peek()?.is_word(b"yield") {
                return parser.yielded();
            }
            if let Some(arrow) = parser.arrow()? {
                return Ok(arrow);
            }
            let target = parser.conditional()?;
            let Some(operator) = assignment_operator(&parser.peek()?) else { return Ok(target) };
            parser.advance()?;
            let value = parser.assignment()?;
            parser.ast.add(Node::Assign { operator, target, value })
        })
    }

    fn yielded(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let all = self.take(b"*")?;
        let next = self.peek()?;
        let ends = next.kind == Kind::End
            || next.kind == Kind::Symbol && [&b";"[..], b")", b"]", b"}", b",", b":"].contains(&next.text);
        let value = if ends { None } else { Some(self.assignment()?) };
        self.ast.add(Node::Yield { value, all })
    }

    fn arrow(&mut self) -> Result<Option<NodeId>, Stop> {
        let start = self.place();
        let mut is_async = false;
        if self.peek()?.is_word(b"async") {
            self.advance()?;
            let next = self.peek()?;
            is_async = next.kind == Kind::Word || next.is_symbol(b"(");
            if !is_async {
                self.go_back(start);
            }
        }
        let parameters = if self.peek()?.kind == Kind::Word {
            let token = self.advance()?;
            let name = if self.at(b"=>")? { Some(self.name(token)?) } else { None };
            match name {
                Some(name) => Some(alloc::vec![self.ast.add(Node::Parameter { name, default: None, rest: false })?]),
                None => None,
            }
        } else if self.take(b"(")? {
            self.arrow_parameters()?
        } else {
            None
        };
        if let Some(parameters) = parameters
            && self.take(b"=>")?
        {
            return self.arrow_body(&parameters, is_async).map(Some);
        }
        self.go_back(start);
        Ok(None)
    }

    fn arrow_parameters(&mut self) -> Result<Option<Vec<NodeId>>, Stop> {
        let mut parameters = Vec::new();
        while !self.at(b")")? {
            let rest = self.take(b"...")?;
            let parameter = if !rest && self.at_pattern()? {
                let pattern = self.primary()?;
                self.with_default(pattern)?
            } else {
                if self.peek()?.kind != Kind::Word {
                    return Ok(None);
                }
                let token = self.advance()?;
                let name = self.name(token)?;
                self.ast.add(Node::Parameter { name, default: None, rest })?
            };
            if parameters.len() < MAX_ARROW_PARAMETERS {
                push(&mut parameters, parameter)?;
            }
            if rest || !self.take(b",")? {
                break;
            }
        }
        Ok(self.take(b")")?.then_some(parameters))
    }

    fn arrow_body(&mut self, parameters: &[NodeId], is_async: bool) -> Result<NodeId, Stop> {
        let kind = FunctionKind { is_generator: false, is_async, is_arrow: true };
        let outer = self.enter(kind);
        let body = if self.at(b"{")? {
            self.statement()?
        } else {
            let value = self.assignment()?;
            self.ast.add(Node::Return(Some(value)))?
        };
        let parameters = self.ast.add_list(parameters)?;
        let function = self.leave(outer, None, parameters, body, kind)?;
        self.ast.add(Node::Function(function))
    }

    fn conditional(&mut self) -> Result<NodeId, Stop> {
        let test = self.binary(1)?;
        if !self.take(b"?")? {
            return Ok(test);
        }
        let yes = self.assignment()?;
        self.expect(b":")?;
        let no = self.assignment()?;
        self.ast.add(Node::Conditional { test, yes, no })
    }

    fn binary(&mut self, least: u8) -> Result<NodeId, Stop> {
        let mut left = self.unary()?;
        while let Some((operator, strength)) = infix(&self.peek()?).filter(|&(_, strength)| strength >= least) {
            self.advance()?;
            let right = self.binary(if strength == POWER { strength } else { strength + 1 })?;
            left = self.ast.add(match operator {
                Infix::Binary(operator) => Node::Binary { operator, left, right },
                Infix::Logical(operator) => Node::Logical { operator, left, right },
            })?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<NodeId, Stop> {
        self.nested("expression nested too deep", |parser| {
            let token = parser.peek()?;
            if parser.function.is_async && token.is_word(b"await") {
                parser.advance()?;
                let value = parser.unary()?;
                return parser.ast.add(Node::Await(value));
            }
            if !matches!(token.kind, Kind::Symbol | Kind::Keyword) {
                return parser.postfix();
            }
            let operator = match token.text {
                b"!" => Unary::Not,
                b"-" => Unary::Minus,
                b"+" => Unary::Plus,
                b"~" => Unary::BitNot,
                b"typeof" => Unary::TypeOf,
                b"delete" => Unary::Delete,
                b"void" => Unary::Void,
                b"++" | b"--" => {
                    parser.advance()?;
                    let target = parser.unary()?;
                    let step = if token.text == b"++" { 1 } else { -1 };
                    return parser.ast.add(Node::Update { target, step, prefix: true });
                }
                _ => return parser.postfix(),
            };
            parser.advance()?;
            let operand = parser.unary()?;
            parser.ast.add(Node::Unary { operator, operand })
        })
    }

    fn member(&mut self, object: NodeId, optional: bool) -> Result<NodeId, Stop> {
        let token = self.advance()?;
        let name = self.name(token)?;
        self.ast.add(Node::Member { object, name, optional })
    }

    fn index(&mut self, object: NodeId, optional: bool) -> Result<NodeId, Stop> {
        let index = self.expression()?;
        self.expect(b"]")?;
        self.ast.add(Node::Index { object, index, optional })
    }

    fn call(&mut self, callee: NodeId, optional: bool) -> Result<NodeId, Stop> {
        let arguments = self.list(b")")?;
        self.ast.add(Node::Call { callee, arguments, optional })
    }

    pub fn postfix(&mut self) -> Result<NodeId, Stop> {
        let mut node = self.primary()?;
        let mut optional = false;
        loop {
            let token = self.peek()?;
            if token.kind == Kind::Template {
                self.advance()?;
                node = self.tagged_template(node, token.text)?;
                continue;
            }
            if token.kind != Kind::Symbol {
                return Ok(node);
            }
            node = match token.text {
                b"." => {
                    self.advance()?;
                    self.member(node, optional)?
                }
                b"[" => {
                    self.advance()?;
                    self.index(node, optional)?
                }
                b"(" => {
                    self.advance()?;
                    self.call(node, false)?
                }
                b"?." => {
                    self.advance()?;
                    optional = true;
                    if self.take(b"(")? {
                        self.call(node, true)?
                    } else if self.take(b"[")? {
                        self.index(node, true)?
                    } else {
                        self.member(node, true)?
                    }
                }
                b"++" | b"--" => {
                    self.advance()?;
                    let step = if token.text == b"++" { 1 } else { -1 };
                    self.ast.add(Node::Update { target: node, step, prefix: false })?
                }
                _ => return Ok(node),
            };
        }
    }

    fn list(&mut self, close: &[u8]) -> Result<List, Stop> {
        let mut items = Vec::new();
        while !self.at(close)? && self.peek()?.kind != Kind::End {
            let item = if self.at(b",")? {
                self.undefined()?
            } else if self.take(b"...")? {
                let value = self.assignment()?;
                self.ast.add(Node::Spread(value))?
            } else {
                self.assignment()?
            };
            push(&mut items, item)?;
            if !self.take(b",")? {
                break;
            }
        }
        self.expect(close)?;
        self.ast.add_list(&items)
    }

    pub fn primary(&mut self) -> Result<NodeId, Stop> {
        let token = self.advance()?;
        match token.kind {
            Kind::Template => self.template(token.text),
            Kind::Number => self.ast.add(Node::Number(token.number)),
            Kind::String => self.ast.add(Node::String(token.string)),
            Kind::Regex => {
                let source = self.heap.string(token.text)?;
                let flags: Vec<u8> = b"gims".iter().copied().filter(|flag| token.flags.contains(flag)).collect();
                let flags = self.heap.string(&flags)?;
                self.ast.add(Node::Regex { source, flags })
            }
            Kind::Word if token.text == b"async" && self.at_keyword(b"function")? => {
                self.advance()?;
                self.function_expression(true)
            }
            Kind::Word => {
                self.function.uses_arguments |= token.text == b"arguments";
                let name = self.heap.string(token.text)?;
                self.ast.add(Node::Identifier(name))
            }
            Kind::Keyword => self.keyword(token),
            Kind::Symbol => match token.text {
                b"(" => {
                    let node = self.expression()?;
                    self.expect(b")")?;
                    Ok(node)
                }
                b"[" => {
                    let items = self.list(b"]")?;
                    self.ast.add(Node::Array(items))
                }
                b"{" => self.object(),
                _ => Err(Stop::Failed("syntax: unexpected token")),
            },
            Kind::End => Err(Stop::Failed("syntax: unexpected token")),
        }
    }

    fn keyword(&mut self, token: Token) -> Result<NodeId, Stop> {
        let node = match token.text {
            b"true" | b"false" => Node::Bool(token.text == b"true"),
            b"null" => Node::Null,
            b"undefined" => Node::Undefined,
            b"this" => Node::This,
            b"super" => Node::Super,
            b"function" => return self.function_expression(false),
            b"class" => return self.class(),
            b"new" => return self.construction(),
            b"typeof" => {
                let operand = self.primary()?;
                Node::Unary { operator: Unary::TypeOf, operand }
            }
            _ => return Err(Stop::Failed("syntax: unexpected token")),
        };
        self.ast.add(node)
    }

    fn function_expression(&mut self, is_async: bool) -> Result<NodeId, Stop> {
        let is_generator = self.take(b"*")?;
        let name = self.optional_name()?;
        let function = self.function(name, FunctionKind { is_generator, is_async, is_arrow: false })?;
        self.ast.add(Node::Function(function))
    }

    fn construction(&mut self) -> Result<NodeId, Stop> {
        let place = self.place();
        if self.take(b".")? {
            if self.advance()?.is_word(b"target") {
                return self.ast.add(Node::NewTarget);
            }
            self.go_back(place);
        }
        let mut callee = self.primary()?;
        loop {
            if self.take(b".")? {
                callee = self.member(callee, false)?;
            } else if self.take(b"[")? {
                callee = self.index(callee, false)?;
            } else {
                break;
            }
        }
        let arguments = if self.take(b"(")? { self.list(b")")? } else { List::default() };
        self.ast.add(Node::New { callee, arguments })
    }

    fn method(&mut self, kind: FunctionKind) -> Result<NodeId, Stop> {
        let function = self.function(None, kind)?;
        self.ast.add(Node::Function(function))
    }

    fn property(&mut self) -> Result<NodeId, Stop> {
        let kind = self.method_prefix()?;
        if self.at(b"[")? {
            let key = self.computed_key()?;
            let value = if self.at(b"(")? {
                self.method(kind)?
            } else {
                self.expect(b":")?;
                self.assignment()?
            };
            return self.ast.add(Node::Property { key, value, accessor: None });
        }
        if let Some((accessor, name)) = self.accessor()? {
            let value = self.method(FunctionKind::default())?;
            return self.ast.add(Node::Property { key: Key::Named(name), value, accessor: Some(accessor) });
        }
        let is_arguments = self.peek()?.is_word(b"arguments");
        let name = self.property_name()?;
        let value = if self.take(b":")? {
            self.assignment()?
        } else if self.at(b"(")? {
            self.method(kind)?
        } else {
            self.function.uses_arguments |= is_arguments;
            let target = self.ast.add(Node::Identifier(name))?;
            self.with_default(target)?
        };
        self.ast.add(Node::Property { key: Key::Named(name), value, accessor: None })
    }

    fn object(&mut self) -> Result<NodeId, Stop> {
        let mut properties = Vec::new();
        while !self.at(b"}")? && self.peek()?.kind != Kind::End {
            if self.take(b"...")? {
                let value = self.assignment()?;
                let spread = self.ast.add(Node::Spread(value))?;
                push(&mut properties, spread)?;
                self.take(b",")?;
                continue;
            }
            let property = self.property()?;
            push(&mut properties, property)?;
            if !self.take(b",")? {
                break;
            }
        }
        self.expect(b"}")?;
        let properties = self.ast.add_list(&properties)?;
        self.ast.add(Node::Object(properties))
    }

    fn class(&mut self) -> Result<NodeId, Stop> {
        let name = self.optional_name()?;
        let parent = if self.take_keyword(b"extends")? { Some(self.postfix()?) } else { None };
        self.expect(b"{")?;
        let mut members = ClassMembers::default();
        while !self.at(b"}")? && self.peek()?.kind != Kind::End {
            if !self.take(b";")? {
                self.class_member(&mut members)?;
            }
        }
        self.expect(b"}")?;
        let class = Class {
            name,
            parent,
            constructor: members.constructor,
            methods: self.ast.add_list(&members.methods)?,
            fields: self.ast.add_list(&members.fields)?,
            statics: self.ast.add_list(&members.statics)?,
        };
        let class = self.ast.add_class(class)?;
        self.ast.add(Node::Class(class))
    }

    fn class_method(
        &mut self,
        key: Key,
        accessor: Option<Accessor>,
        kind: FunctionKind,
        members: &mut ClassMembers,
    ) -> Result<(), Stop> {
        let name = if let Key::Named(name) = key { Some(name) } else { None };
        let function = self.function(name, kind)?;
        if name.is_some_and(|name| self.heap.is_same(name, names::CONSTRUCTOR)) {
            members.constructor = Some(function);
            return Ok(());
        }
        let method = self.ast.function_mut(function);
        (method.key, method.accessor) = (Some(key), accessor);
        let node = self.ast.add(Node::Function(function))?;
        push(&mut members.methods, node)
    }

    fn class_member(&mut self, members: &mut ClassMembers) -> Result<(), Stop> {
        let kind = self.method_prefix()?;
        if self.at(b"[")? {
            let key = self.computed_key()?;
            if self.at(b"(")? {
                return self.class_method(key, None, kind, members);
            }
            return self.skip_semicolons();
        }
        let place = self.place();
        let is_static = self.advance()?.text == b"static" && self.peek()?.kind == Kind::Word;
        if !is_static {
            self.go_back(place);
        }
        if let Some((accessor, name)) = self.accessor()? {
            let mut ignored = ClassMembers::default();
            let members = if is_static { &mut ignored } else { members };
            return self.class_method(Key::Named(name), Some(accessor), FunctionKind::default(), members);
        }
        let token = self.advance()?;
        let name = self.name(token)?;
        if self.at(b"(")? {
            if !is_static {
                return self.class_method(Key::Named(name), None, kind, members);
            }
            let function = self.function(Some(name), kind)?;
            self.ast.function_mut(function).key = Some(Key::Named(name));
            let value = self.ast.add(Node::Function(function))?;
            let property = self.ast.add(Node::Property { key: Key::Named(name), value, accessor: None })?;
            return push(&mut members.statics, property);
        }
        let value = if self.take(b"=")? { self.assignment()? } else { self.undefined()? };
        if is_static {
            let property = self.ast.add(Node::Property { key: Key::Named(name), value, accessor: None })?;
            push(&mut members.statics, property)?;
        } else {
            let object = self.ast.add(Node::This)?;
            let target = self.ast.add(Node::Member { object, name, optional: false })?;
            let assign = self.ast.add(Node::Assign { operator: Assign::Plain, target, value })?;
            push(&mut members.fields, assign)?;
        }
        self.skip_semicolons()
    }

    fn template_parts(&mut self, source: &'a [u8]) -> Result<TemplateParts, Stop> {
        let mut parts = TemplateParts { texts: Vec::new(), values: Vec::new() };
        let mut text = Vec::new();
        let mut at = 0;
        while at < source.len() {
            let byte = match source[at..] {
                [b'\\', b'u', ref digits @ ..] => {
                    let byte = unicode_escape(digits);
                    at += if byte.is_some() { 6 } else { 2 };
                    byte.unwrap_or(b'u')
                }
                [b'\\', escape, ..] => {
                    at += 2;
                    if escape == b'0' { escape } else { unescape(escape) }
                }
                [b'$', b'{', ..] => {
                    let end = end_of_hole(source, at + 2);
                    self.flush(&mut text, &mut parts.texts)?;
                    let inner = Lexer::new(&source[at + 2..end]);
                    let (lexer, peeked) = (core::mem::replace(&mut self.lexer, inner), self.peeked.take());
                    let value = self.assignment()?;
                    (self.lexer, self.peeked) = (lexer, peeked);
                    push(&mut parts.values, value)?;
                    at = end + 1;
                    continue;
                }
                [byte, ..] => {
                    at += 1;
                    byte
                }
                [] => break,
            };
            push(&mut text, byte)?;
        }
        self.flush(&mut text, &mut parts.texts)?;
        Ok(parts)
    }

    fn flush(&mut self, text: &mut Vec<u8>, into: &mut Vec<NodeId>) -> Result<(), Stop> {
        let string = Heap::string(self.heap, text)?;
        text.clear();
        let node = self.ast.add(Node::String(string))?;
        push(into, node)
    }

    fn template(&mut self, source: &'a [u8]) -> Result<NodeId, Stop> {
        let parts = self.template_parts(source)?;
        let mut node = parts.texts[0];
        for (value, text) in parts.values.iter().zip(&parts.texts[1..]) {
            for right in [*value, *text] {
                node = self.ast.add(Node::Binary { operator: Binary::Add, left: node, right })?;
            }
        }
        Ok(node)
    }

    fn tagged_template(&mut self, callee: NodeId, source: &'a [u8]) -> Result<NodeId, Stop> {
        let parts = self.template_parts(source)?;
        let texts = self.ast.add_list(&parts.texts)?;
        let mut arguments = alloc::vec![self.ast.add(Node::Array(texts))?];
        arguments.extend(parts.values);
        let arguments = self.ast.add_list(&arguments)?;
        self.ast.add(Node::Call { callee, arguments, optional: false })
    }
}

#[derive(Default)]
struct ClassMembers {
    constructor: Option<FunctionId>,
    methods: Vec<NodeId>,
    fields: Vec<NodeId>,
    statics: Vec<NodeId>,
}
