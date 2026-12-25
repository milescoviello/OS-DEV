#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod assign;
mod ast;
mod call;
mod class;
mod convert;
mod evaluate;
mod heap;
mod host;
mod iterate;
mod lexer;
mod library;
mod machine;
mod names;
mod native;
mod number;
mod page;
mod parser;
mod property;
mod regex;
mod statement;
mod value;

pub use host::{Content, Drawing, Element, Host, Message, NoHost, Reply, Request, Shape};
pub use page::{Engine, Outcome};

use value::Value;

const MAX_DEPTH: usize = 120;
const MAX_PROTOTYPES: usize = 1000;

#[derive(Clone, Copy, Debug)]
enum Stop {
    Thrown(Value),
    Failed(&'static str),
    OutOfMemory,
}

type Eval = Result<Value, Stop>;
