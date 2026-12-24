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
mod lexer;
mod library;
mod names;
mod native;
mod number;
mod page;
mod parser;
mod property;
mod regex;
mod statement;
mod value;

pub use host::{Element, Host, NoHost, Property, Reply, StoragePlace};
pub use page::{Engine, Outcome};

use value::Value;

const MAX_DEPTH: usize = 120;
const MAX_PROTOTYPES: usize = 1000;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Stop {
    Thrown(Value),
    Failed(&'static str),
    OutOfMemory,
}

pub(crate) type Eval = Result<Value, Stop>;
