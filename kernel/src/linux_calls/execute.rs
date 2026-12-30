use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::errors::*;
use super::permissions::{check, rules_of};
use super::status::Status;
use super::{Arguments, calls, paths};
use crate::descriptors::programs::name_of;
use crate::files::{self, Path};
use crate::processes::capabilities::Capability::LookIntoAnyone;
use crate::processes::identity::{self, RUN};
use crate::processes::{Process, exec, tracees};
use crate::{log, task, timer, user};

pub static CLAUDE_STARTED_MS: AtomicU64 = AtomicU64::new(0);

fn texts(mut address: u64) -> Result<Vec<Vec<u8>>, Errno> {
    const LONGEST: usize = 131_072;
    const ROOM: usize = 2 << 20;
    let mut texts = Vec::new();
    let mut room = ROOM;
    while address != 0 {
        let mut pointer = [0];
        user::read_words(address, &mut pointer).then_some(()).ok_or(EFAULT)?;
        if pointer[0] == 0 {
            break;
        }
        let text = user::text(pointer[0], LONGEST).ok_or(E2BIG)?;
        room = room.checked_sub(text.len() + 1 + size_of::<u64>()).ok_or(E2BIG)?;
        texts.try_reserve(1).map_err(|_| ENOMEM)?;
        texts.push(text);
        address += size_of::<u64>() as u64;
    }
    Ok(texts)
}

struct Interpreter {
    path: Vec<u8>,
    argument: Option<Vec<u8>>,
}

impl Interpreter {
    fn read(line: &[u8]) -> Option<Self> {
        let line = line.strip_prefix(b"#!")?.split(|&byte| byte == b'\n').next()?.trim_ascii();
        let end = line.iter().position(u8::is_ascii_whitespace).unwrap_or(line.len());
        let (path, argument) = (line[..end].to_vec(), line[end..].trim_ascii());
        (!path.is_empty()).then(|| Self { path, argument: (!argument.is_empty()).then(|| argument.to_vec()) })
    }

    fn of(path: &Path) -> Result<Option<Self>, Errno> {
        const LONGEST_LINE: usize = 256;
        let mut start = [0; LONGEST_LINE];
        let len = files::read_at(path.bytes(), 0, &mut start).map_err(|_| ENOENT)?;
        Ok(Self::read(&start[..len]))
    }
}

fn follow_scripts(
    process: Process,
    mut path: Path,
    mut arguments: Vec<Vec<u8>>,
) -> Result<(Path, Vec<Vec<u8>>), Errno> {
    const MOST_SCRIPTS: usize = 4;
    for _ in 0..=MOST_SCRIPTS {
        let Some(interpreter) = Interpreter::of(&path)? else { return Ok((path, arguments)) };
        let rest = arguments.into_iter().skip(1);
        let name = paths::as_seen_by_caller(&path);
        path = paths::translate(process, &interpreter.path)?;
        arguments =
            [Some(interpreter.path), interpreter.argument, Some(name)].into_iter().flatten().chain(rest).collect();
    }
    Err(ELOOP)
}

fn execute_at(a: &mut Arguments) -> Result<(), Errno> {
    const EMPTY_PATH: u64 = 0x1000;
    let is_open = a.flag(4, EMPTY_PATH) && a.text(1)?.is_empty();
    let path = if is_open { name_of(a.int(0)).ok_or(EBADF)? } else { a.path_at(0, 1)? };
    execute(a, path, 2)
}

fn execute(a: &mut Arguments, path: Path, arguments_at: usize) -> Result<(), Errno> {
    let process = a.process()?;
    let who = identity::of(process);
    check(&who, &Status::of_path(path.bytes(), true)?, RUN)?;
    let (mut arguments, variables) = (texts(a.word(arguments_at))?, texts(a.word(arguments_at + 1))?);
    // Programs take the first one for their name, whether it is there or not.
    if arguments.is_empty() {
        arguments.push(Vec::new());
    }
    let (program, arguments) = follow_scripts(process, path.clone(), arguments)?;
    let program = if paths::is_made_by_the_kernel(program.bytes()) { program } else { paths::without_links(program)? };
    let status = Status::of_path(program.bytes(), true)?;
    check(&who, &status, RUN)?;
    let rules = rules_of(&program)?;
    if rules.runs_nothing || rules_of(&path)?.runs_nothing {
        return Err(EACCES);
    }
    let who = if rules.ignores_set_ids || tracees::is_traced() && !who.can(LookIntoAnyone) {
        who
    } else {
        who.for_program(status.owners(), status.permissions())
    };
    let shown = program.bytes().escape_ascii();
    if program.bytes().windows(6).any(|part| part == b"claude") {
        CLAUDE_STARTED_MS.store(timer::ms(), Relaxed);
    }
    if process.is_started_by_kernel() {
        log!("[exec] pid {} -> {shown} ({} arguments)", process.id(), arguments.len());
    }
    let id = task::id();
    exec::linux(process, who, [path.bytes(), program.bytes()], arguments, variables, a.registers()).ok_or_else(
        || {
            log!("[linux] pid {} could not run {shown}", process.id());
            ENOEXEC
        },
    )?;
    if tracees::is_traced() {
        tracees::show_program(id);
    }
    Ok(())
}

calls! {
    execve 59 |a| => { let path = a.path(0)?; execute(a, path, 1)?; a.registers.rax };
    execveat 322 |a| => { execute_at(a)?; a.registers.rax };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        Interpreter::read(line).map(|interpreter| (interpreter.path, interpreter.argument))
    }

    #[test]
    fn a_script_names_its_interpreter() {
        assert_eq!(read(b"#!/bin/sh\necho"), Some((b"/bin/sh".to_vec(), None)));
        assert_eq!(
            read(b"#! /usr/bin/env python3 -u \n"),
            Some((b"/usr/bin/env".to_vec(), Some(b"python3 -u".to_vec())))
        );
        assert_eq!(read(b"#!/bin/sh"), Some((b"/bin/sh".to_vec(), None)));
        for other in [&b"#!\n"[..], b"\x7FELF", b"echo", b""] {
            assert_eq!(read(other), None);
        }
    }
}
