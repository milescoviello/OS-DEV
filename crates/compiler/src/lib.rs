#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod machine;
mod parser;
mod printing;
mod tokens;

pub use machine::{Ending, Fault, Machine};
pub use parser::{Error, compile};

use alloc::vec::Vec;

pub(crate) const INT_SIZE: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Operator {
    Assign,
    Condition,
    OrElse,
    AndThen,
    Or,
    Xor,
    And,
    Equal,
    NotEqual,
    Less,
    Greater,
    AtMost,
    AtLeast,
    ShiftLeft,
    ShiftRight,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Increment,
    Decrement,
    Index,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Library {
    Open,
    Read,
    Close,
    Print,
    Allocate,
    Free,
    Fill,
    Compare,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Local(i64),
    Number(i64),
    Jump(usize),
    Call(usize),
    JumpIfZero(usize),
    JumpUnlessZero(usize),
    Enter(usize),
    Drop(usize),
    Leave,
    LoadInt,
    LoadChar,
    StoreInt,
    StoreChar,
    Push,
    Combine(Operator),
    CallLibrary(Library, usize),
}

pub struct Program {
    pub(crate) steps: Vec<Step>,
    pub(crate) start: usize,
    pub(crate) data: Vec<u8>,
}
