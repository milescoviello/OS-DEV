use alloc::vec::Vec;

use super::{Parser, push};
use crate::Stop;
use crate::ast::{ForHead, List, LoopScopes, Node, NodeId};
use crate::heap::Str;
use crate::lexer::Kind;

impl Parser<'_, '_> {
    pub fn statement(&mut self) -> Result<NodeId, Stop> {
        self.nested("max recursion", |parser| {
            let token = parser.peek()?;
            if token.kind == Kind::Word {
                let place = parser.place();
                parser.advance()?;
                if parser.take(b":")? {
                    let name = parser.name(token)?;
                    return parser.labelled(name);
                }
                let is_function = token.text == b"async" && parser.at_keyword(b"function")?;
                parser.go_back(place);
                if is_function {
                    return parser.primary();
                }
            }
            if token.is_symbol(b"{") {
                return parser.block();
            }
            if token.kind != Kind::Keyword {
                return parser.expression_statement();
            }
            match token.text {
                b"var" | b"let" | b"const" => parser.variables(),
                b"function" => parser.primary(),
                b"return" | b"break" | b"continue" | b"throw" => parser.jump(),
                b"if" => parser.condition(),
                b"while" => parser.while_loop(),
                b"do" => parser.do_loop(),
                b"for" => parser.for_loop(),
                b"switch" => parser.switch(),
                b"try" => parser.attempt(),
                _ => parser.expression_statement(),
            }
        })
    }

    fn expression_statement(&mut self) -> Result<NodeId, Stop> {
        let value = self.expression()?;
        self.ast.add(Node::Expression(value))
    }

    fn labelled(&mut self, name: Str) -> Result<NodeId, Stop> {
        let statement = self.statement()?;
        if let Node::While { label, .. } | Node::For { label, .. } | Node::ForEach { label, .. } =
            self.ast.node_mut(statement)
        {
            *label = Some(name);
        }
        Ok(statement)
    }

    fn needs_scope(&self, statement: NodeId) -> bool {
        match self.ast.node(statement) {
            Node::Variables { block_scoped, .. } => block_scoped,
            Node::Function(function) => self.ast.function(function).name.is_some(),
            Node::Expression(value) => match self.ast.node(value) {
                Node::Class(class) => self.ast.class(class).name.is_some(),
                _ => false,
            },
            _ => false,
        }
    }

    fn statements(&mut self, ends: impl Fn(&mut Self) -> Result<bool, Stop>) -> Result<Vec<NodeId>, Stop> {
        let mut statements = Vec::new();
        loop {
            self.skip_semicolons()?;
            if self.at(b"}")? || self.peek()?.kind == Kind::End || ends(self)? {
                return Ok(statements);
            }
            let statement = self.statement()?;
            push(&mut statements, statement)?;
        }
    }

    fn block(&mut self) -> Result<NodeId, Stop> {
        self.expect(b"{")?;
        let statements = self.statements(|_| Ok(false))?;
        self.expect(b"}")?;
        let has_scope = statements.iter().any(|&statement| self.needs_scope(statement));
        let statements = self.ast.add_list(&statements)?;
        self.ast.add(Node::Block { statements, has_scope })
    }

    fn variables(&mut self) -> Result<NodeId, Stop> {
        let block_scoped = self.advance()?.text != b"var";
        let mut declarations = Vec::new();
        loop {
            let (mut name, mut pattern) = (Str::EMPTY, None);
            if self.at_pattern()? {
                pattern = Some(self.primary()?);
            } else {
                let token = self.advance()?;
                name = self.name(token)?;
                if !block_scoped {
                    self.declare(name)?;
                }
            }
            let value = if self.take(b"=")? { Some(self.assignment()?) } else { None };
            let declaration = self.ast.add(Node::Declaration { name, pattern, value })?;
            push(&mut declarations, declaration)?;
            if !self.take(b",")? {
                break;
            }
        }
        let declarations = self.ast.add_list(&declarations)?;
        self.ast.add(Node::Variables { declarations, block_scoped })
    }

    fn jump(&mut self) -> Result<NodeId, Stop> {
        let keyword = self.advance()?.text;
        let node = match keyword {
            b"return" => {
                let ends = self.at(b"}")? || self.at(b";")? || self.peek()?.kind == Kind::End;
                Node::Return(if ends { None } else { Some(self.expression()?) })
            }
            b"throw" => Node::Throw(self.expression()?),
            b"break" => Node::Break(self.optional_name()?),
            _ => Node::Continue(self.optional_name()?),
        };
        self.ast.add(node)
    }

    fn parenthesized(&mut self) -> Result<NodeId, Stop> {
        self.expect(b"(")?;
        let value = self.expression()?;
        self.expect(b")")?;
        Ok(value)
    }

    fn condition(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let test = self.parenthesized()?;
        let yes = self.statement()?;
        self.skip_semicolons()?;
        let no = if self.take_keyword(b"else")? { Some(self.statement()?) } else { None };
        self.ast.add(Node::If { test, yes, no })
    }

    fn while_loop(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let test = self.parenthesized()?;
        let body = self.statement()?;
        self.ast.add(Node::While { test, body, label: None, test_first: true })
    }

    fn do_loop(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let body = self.statement()?;
        self.skip_semicolons()?;
        self.take_keyword(b"while")?;
        let test = self.parenthesized()?;
        self.ast.add(Node::While { test, body, label: None, test_first: false })
    }

    fn loop_body(&mut self, block_scoped: bool) -> Result<(NodeId, LoopScopes), Stop> {
        let before = self.ast.function_count();
        let body = self.statement()?;
        let scopes = match block_scoped {
            true if self.ast.function_count() > before => LoopScopes::PerTurn,
            true => LoopScopes::One,
            false => LoopScopes::None,
        };
        Ok((body, scopes))
    }

    fn for_each(&mut self) -> Result<Option<NodeId>, Stop> {
        let is_var = self.at_keyword(b"var")?;
        let block_scoped = self.at_keyword(b"let")? || self.at_keyword(b"const")?;
        if is_var || block_scoped {
            self.advance()?;
        }
        let is_pattern = self.at_pattern()?;
        if !is_pattern && self.peek()?.kind != Kind::Word {
            return Ok(None);
        }
        let target = self.primary()?;
        let keys = self.at_keyword(b"in")?;
        if !self.peek()?.is_word(b"of") && !(keys && !is_pattern) {
            return Ok(None);
        }
        self.advance()?;
        if let Node::Identifier(name) = self.ast.node(target)
            && !block_scoped
        {
            self.declare(name)?;
        }
        let over = self.expression()?;
        self.expect(b")")?;
        let (body, scopes) = self.loop_body(block_scoped)?;
        self.ast.add(Node::ForEach { target, over, keys, body, label: None, scopes }).map(Some)
    }

    fn for_loop(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        self.expect(b"(")?;
        let place = self.place();
        if let Some(node) = self.for_each()? {
            return Ok(node);
        }
        self.go_back(place);
        let block_scoped = self.at_keyword(b"let")? || self.at_keyword(b"const")?;
        let start = if self.at(b";")? {
            None
        } else if block_scoped || self.at_keyword(b"var")? {
            Some(self.variables()?)
        } else {
            Some(self.expression()?)
        };
        self.expect(b";")?;
        let test = if self.at(b";")? { None } else { Some(self.expression()?) };
        self.expect(b";")?;
        let step = if self.at(b")")? { None } else { Some(self.expression()?) };
        self.expect(b")")?;
        let (body, scopes) = self.loop_body(block_scoped)?;
        self.ast.add(Node::For { head: ForHead { start, test, step }, body, label: None, scopes })
    }

    fn case_body(&mut self) -> Result<List, Stop> {
        self.expect(b":")?;
        let statements = self.statements(|parser| Ok(parser.at_keyword(b"case")? || parser.at_keyword(b"default")?))?;
        self.ast.add_list(&statements)
    }

    fn switch(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let value = self.parenthesized()?;
        self.expect(b"{")?;
        let mut cases = Vec::new();
        while !self.at(b"}")? && self.peek()?.kind != Kind::End {
            let test = if self.take_keyword(b"case")? {
                Some(self.expression()?)
            } else if self.take_keyword(b"default")? {
                None
            } else {
                self.advance()?;
                continue;
            };
            let body = self.case_body()?;
            let case = self.ast.add(Node::Case { test, body })?;
            push(&mut cases, case)?;
        }
        self.expect(b"}")?;
        let cases = self.ast.add_list(&cases)?;
        self.ast.add(Node::Switch { value, cases })
    }

    fn attempt(&mut self) -> Result<NodeId, Stop> {
        self.advance()?;
        let block = self.block()?;
        let (mut name, mut handler, mut finally) = (None, None, None);
        if self.take_keyword(b"catch")? {
            if self.take(b"(")? {
                name = self.optional_name()?;
                if name.is_none() {
                    self.advance()?;
                }
                self.expect(b")")?;
            }
            handler = Some(self.block()?);
        }
        if self.take_keyword(b"finally")? {
            finally = Some(self.block()?);
        }
        self.ast.add(Node::Try { block, name, handler, finally })
    }
}
