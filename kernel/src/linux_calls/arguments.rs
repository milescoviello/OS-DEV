use alloc::vec::Vec;
use core::ops::Deref;

use super::errors::{EFAULT, ENAMETOOLONG, ENOENT, ESRCH, Errno};
use super::paths;
use crate::cpu::Registers;
use crate::files::Path;
use crate::native_calls::{Arguments as Words, Plain};
use crate::processes::Process;
use crate::user::{self, Input, Output};

const LONGEST_NAME: usize = 4096;

pub struct Arguments<'a>(Words<'a>);

impl<'a> Deref for Arguments<'a> {
    type Target = Words<'a>;

    fn deref(&self) -> &Words<'a> {
        &self.0
    }
}

impl<'a> Arguments<'a> {
    pub fn new(registers: &'a mut Registers) -> Self {
        Self(Words::new(registers, Process::current()))
    }

    pub fn registers(&mut self) -> &mut Registers {
        self.0.registers
    }

    pub fn process(&self) -> Result<Process, Errno> {
        self.0.process.ok_or(ESRCH)
    }

    pub fn flag(&self, at: usize, flag: u64) -> bool {
        self.word(at) & flag != 0
    }

    /// Some programs keep the number of a request for `ioctl` in an `int`, which fills the upper half with its sign.
    pub fn request(&self) -> u64 {
        (self.word(1) as u32).into()
    }

    pub fn text(&self, at: usize) -> Result<Vec<u8>, Errno> {
        let start = self.word(at);
        user::text(start, LONGEST_NAME)
            .ok_or_else(|| if user::is_range_ready(start, LONGEST_NAME as u64) { ENAMETOOLONG } else { EFAULT })
    }

    /// An empty name is no name. Shell scripts count on that when they look for a program that is not installed.
    fn name(&self, at: usize) -> Result<Vec<u8>, Errno> {
        Some(self.text(at)?).filter(|name| !name.is_empty()).ok_or(ENOENT)
    }

    pub fn path(&self, at: usize) -> Result<Path, Errno> {
        let name = self.name(at)?;
        paths::refuse_slash_behind_file(&name, paths::translate(self.process()?, &name)?)
    }

    pub fn path_at(&self, directory_at: usize, name_at: usize) -> Result<Path, Errno> {
        let name = self.name(name_at)?;
        paths::refuse_slash_behind_file(&name, paths::translate_at(self.process()?, self.int(directory_at), &name)?)
    }

    pub fn input(&self, at: usize, len: usize) -> Result<Input, Errno> {
        self.0.input(at, len).ok_or(EFAULT)
    }

    pub fn can_fill(&self, at: usize, len: usize) -> Result<(), Errno> {
        self.0.can_fill(at, len).ok_or(EFAULT)
    }

    pub fn output(&self, at: usize, len: usize) -> Result<Output, Errno> {
        self.0.output(at, len).ok_or(EFAULT)
    }

    pub fn read<T: Plain>(&self, at: usize) -> Result<T, Errno> {
        self.0.read(at).ok_or(EFAULT)
    }

    pub fn write<T: Plain>(&self, at: usize, value: T) -> Result<(), Errno> {
        self.0.write(at, value).ok_or(EFAULT)
    }

    pub fn can_write<T: Plain>(&self, at: usize) -> Result<(), Errno> {
        self.0.can_write::<T>(at).ok_or(EFAULT)
    }

    pub fn write_if_wanted<T: Plain>(&self, at: usize, value: T) -> Result<(), Errno> {
        self.0.write_if_wanted(at, value).ok_or(EFAULT)
    }
}
