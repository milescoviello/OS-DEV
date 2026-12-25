use alloc::vec::Vec;

use ulib::system::*;

use super::process_test::in_child;
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("terminal: lines, echo and control keys", terminal_edits_lines),
    ("terminal: bytes as they are", terminal_passes_bytes),
    ("terminal: waiting keys can be dropped", waiting_keys_are_dropped),
    ("terminal: groups and sessions", groups_and_sessions),
];

const SET_FOREGROUND: i32 = 1;
const SET_MODE: i32 = 0;

fn new_terminal() -> Result<(i32, i32), alloc::string::String> {
    const NOBODY: i32 = 99_999;
    let keyboard = expect(open_terminal(), "terminal")? as i32;
    control_terminal(keyboard, SET_FOREGROUND, NOBODY);
    Ok((keyboard, keyboard | 1))
}

fn next(end: i32) -> Option<Vec<u8>> {
    let mut room = [0; 80];
    let len = read_terminal(end, &mut room)?;
    Some(room[..len as usize].into())
}

fn terminal_edits_lines() -> Outcome {
    let (keyboard, program) = new_terminal()?;
    let typed = |keys: &[u8], line: &[u8]| {
        write_terminal(keyboard, keys);
        check(next(program).as_deref() == Some(line), "the program got another line")
    };
    typed(b"hi\n", b"hi\n")?;
    check(next(keyboard).is_some_and(|echo| echo.starts_with(b"hi")), "no echo")?;
    typed(b"ab\x08c\n", b"ac\n")?;
    next(keyboard);
    write_terminal(keyboard, b"xy\x03");
    check(next(keyboard).is_some_and(|echo| echo.windows(2).any(|pair| pair == b"^C")), "Ctrl-C does not show")?;
    typed(b"z\n", b"z\n")?;
    typed(b"\x04", b"")?;
    typed(b"ok\n", b"ok\n")
}

fn terminal_passes_bytes() -> Outcome {
    let (keyboard, program) = new_terminal()?;
    control_terminal(keyboard, SET_MODE, 0);
    write_terminal(keyboard, b"R");
    check(next(program).as_deref() == Some(b"R"), "the key waits for a line")?;
    write_terminal(program, b"OUT");
    check(next(keyboard).as_deref() == Some(b"OUT"), "the output is different, or the key came back")
}

fn waiting_keys_are_dropped() -> Outcome {
    const UNKNOWN: u32 = 99;
    let are_dropped = [TCIFLUSH, TCOFLUSH, TCIOFLUSH].into_iter().all(|queue| drop_waiting_keys(queue).is_some());
    check(are_dropped && wait_for_output().is_some(), "a queue cannot be emptied")?;
    check(drop_waiting_keys(UNKNOWN).is_none(), "an unknown queue was emptied")
}

fn groups_and_sessions() -> Outcome {
    const GROUP: u32 = 1234;
    let before = expect(foreground_group(), "foreground group")? as u32;
    let is_changed = set_foreground_group(GROUP).is_some() && foreground_group() == Some(GROUP.into());
    set_foreground_group(before);
    check(is_changed, "the foreground group does not change")?;
    let code = in_child(|| {
        let own = process_id();
        (own.is_none() || new_session() != own || session_of(0) != own).into()
    })?;
    check(code == 0, "a new session has another number")
}
