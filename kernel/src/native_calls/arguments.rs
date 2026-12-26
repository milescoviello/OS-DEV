use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::{self, Write};
use core::mem::MaybeUninit;

use crate::cpu::Registers;
use crate::files::Path;
use crate::processes::{Process, rights};
use crate::user::{self, Input, Output};
use abi::{
    epoll_event, fiemap_extent, flock, mq_attr, rlimit, rusage, sembuf, siginfo, statvfs, statx, termios, tms, utsname,
};

const LONGEST_TEXT: usize = 1 << 16;

/// Everything that fails answers -1.
pub trait Answer {
    fn word(self) -> u64;
}

impl Answer for () {
    fn word(self) -> u64 {
        0
    }
}

impl Answer for u64 {
    fn word(self) -> u64 {
        self
    }
}

impl Answer for usize {
    fn word(self) -> u64 {
        self as u64
    }
}

impl Answer for i64 {
    fn word(self) -> u64 {
        self.cast_unsigned()
    }
}

impl Answer for c_int {
    fn word(self) -> u64 {
        i64::from(self).cast_unsigned()
    }
}

impl<T: Answer> Answer for Option<T> {
    fn word(self) -> u64 {
        self.map_or(u64::MAX, Answer::word)
    }
}

impl<T: Answer, E> Answer for Result<T, E> {
    fn word(self) -> u64 {
        self.ok().word()
    }
}

/// # Safety
/// The type holds only numbers, so any bytes make a valid one.
pub unsafe trait Plain: Copy {}

// SAFETY: they are numbers.
unsafe impl Plain for c_int {}
// SAFETY: as above.
unsafe impl Plain for u64 {}
// SAFETY: as above.
unsafe impl Plain for i64 {}
// SAFETY: as above.
unsafe impl<T: Plain, const LEN: usize> Plain for [T; LEN] {}
// SAFETY: as above.
unsafe impl Plain for u8 {}

macro_rules! plain {
    ($($structure:ident)*) => {$(
        // SAFETY: a structure of numbers, and none of its callers minds what is in its gaps.
        unsafe impl Plain for $structure {}
    )*};
}

plain! {
    epoll_event fiemap_extent flock mq_attr rlimit rusage sembuf siginfo statvfs statx termios tms utsname
}

pub fn read_plain<T: Plain>(address: u64) -> Option<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    // SAFETY: the bytes are those of the value, and the type can hold any.
    unsafe {
        let bytes = core::slice::from_raw_parts_mut(value.as_mut_ptr().cast::<u8>(), size_of::<T>());
        user::read(address, bytes).then(|| value.assume_init())
    }
}

pub fn write_plain<T: Plain>(address: u64, value: T) -> Option<()> {
    // SAFETY: the bytes are those of the value.
    let bytes = unsafe { core::slice::from_raw_parts((&raw const value).cast::<u8>(), size_of::<T>()) };
    user::write(address, bytes).then_some(())
}

pub struct Arguments<'a> {
    pub registers: &'a mut Registers,
    pub process: Option<Process>,
}

struct Printed {
    text: Vec<u8>,
    most: usize,
}

impl Write for Printed {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let len = text.len().min(self.most - self.text.len());
        self.text.try_reserve(len).map_err(|_| fmt::Error)?;
        self.text.extend_from_slice(&text.as_bytes()[..len]);
        if len == text.len() { Ok(()) } else { Err(fmt::Error) }
    }
}

impl<'a> Arguments<'a> {
    pub fn new(registers: &'a mut Registers, process: Option<Process>) -> Self {
        Self { registers, process }
    }

    pub fn word(&self, at: usize) -> u64 {
        let Registers { rdi, rsi, rdx, r10, r8, r9, .. } = *self.registers;
        [rdi, rsi, rdx, r10, r8, r9][at]
    }

    pub fn signed(&self, at: usize) -> i64 {
        self.word(at).cast_signed()
    }

    pub fn int(&self, at: usize) -> c_int {
        self.word(at) as c_int
    }

    pub fn len(&self, at: usize) -> usize {
        self.word(at) as usize
    }

    /// Programs pass these sizes as `int`.
    pub fn small_len(&self, at: usize) -> Option<usize> {
        usize::try_from(self.int(at)).ok()
    }

    pub fn has(&self, at: usize) -> bool {
        self.word(at) != 0
    }

    pub fn text(&self, at: usize) -> Option<Vec<u8>> {
        user::text(self.word(at), LONGEST_TEXT)
    }

    pub fn text_or_empty(&self, at: usize) -> Option<Vec<u8>> {
        if self.has(at) { self.text(at) } else { Some(Vec::new()) }
    }

    pub fn path(&self, at: usize) -> Option<Path> {
        Path::new(&[&self.text(at)?]).ok()
    }

    pub fn path_to_read(&self, at: usize) -> Option<Path> {
        self.path(at).filter(|path| self.may_open(path, rights::READ))
    }

    pub fn path_to_write(&self, at: usize) -> Option<Path> {
        self.path(at).filter(|path| self.may_open(path, rights::WRITE))
    }

    pub fn may_open(&self, path: &Path, access: u32) -> bool {
        self.process.is_none_or(|process| rights::may_open(process, path.bytes(), access))
    }

    pub fn input(&self, at: usize, len: usize) -> Option<Input> {
        user::input(self.word(at), len)
    }

    pub fn can_fill(&self, at: usize, len: usize) -> Option<()> {
        user::prepare_write(self.word(at), len as u64).then_some(())
    }

    pub fn can_take(&self, at: usize, len: usize) -> Option<()> {
        user::is_range_ready(self.word(at), len as u64).then_some(())
    }

    pub fn write_text(&self, at: usize, text: &[u8]) -> bool {
        user::write(self.word(at), text) && user::write(self.word(at) + text.len() as u64, &[0])
    }

    pub fn output(&self, at: usize, len: usize) -> Option<Output> {
        user::output(self.word(at), len)
    }

    pub fn fill<L: Copy + TryInto<usize>>(
        &self,
        at: usize,
        len: usize,
        run: impl FnOnce(&mut [u8]) -> Option<L>,
    ) -> Option<L> {
        let mut out = self.output(at, len)?;
        let answer = run(&mut out)?;
        out.give(answer.try_into().unwrap_or(0))?;
        Some(answer)
    }

    pub fn read<T: Plain>(&self, at: usize) -> Option<T> {
        read_plain(self.word(at))
    }

    pub fn write<T: Plain>(&self, at: usize, value: T) -> Option<()> {
        write_plain(self.word(at), value)
    }

    pub fn read_nth<T: Plain>(&self, at: usize, index: usize) -> Option<T> {
        read_plain(self.word(at).checked_add((index * size_of::<T>()) as u64)?)
    }

    pub fn write_nth<T: Plain>(&self, at: usize, index: usize, value: T) -> Option<()> {
        write_plain(self.word(at).checked_add((index * size_of::<T>()) as u64)?, value)
    }

    /// Programs pass null for what they do not want to know.
    pub fn write_if_wanted<T: Plain>(&self, at: usize, value: T) -> Option<()> {
        if self.has(at) { self.write(at, value) } else { Some(()) }
    }

    pub fn can_write<T: Plain>(&self, at: usize) -> Option<()> {
        user::prepare_write(self.word(at), size_of::<T>() as u64).then_some(())
    }

    /// What prints can hold a lock, and the program's memory may have to be read from a disk first.
    pub fn print(&self, at: usize, room: usize, print: impl FnOnce(&mut dyn Write) -> fmt::Result) -> Option<usize> {
        self.can_fill(at, room).filter(|()| room > 0)?;
        let mut printed = Printed { text: Vec::new(), most: room - 1 };
        // What does not fit is cut off.
        _ = print(&mut printed);
        self.write_text(at, &printed.text).then_some(printed.text.len())
    }
}
