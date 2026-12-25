use crate::bindings::{
    SYS_exec, SYS_fork, SYS_getrandom, SYS_kill, SYS_pledge, SYS_ps, SYS_setwall, SYS_sysinfo, SYS_waitpid,
};
use crate::calls::{ask, call};
use crate::files::with_name;

/// From now on the kernel refuses every call outside these groups.
pub fn promise_only(groups: &str) {
    // SAFETY: the kernel only reads the names.
    with_name(groups.as_bytes(), |groups| unsafe { call(SYS_pledge, [groups, 0, 0, 0, 0, 0]) });
}

fn text(call_number: u32, room: &mut [u8]) -> &[u8] {
    // SAFETY: the kernel writes at most `room.len()` bytes there.
    let len = unsafe { call(call_number, [0, room.as_mut_ptr().addr() as u64, room.len() as u64, 0, 0, 0]) };
    &room[..usize::try_from(len).unwrap_or(0).min(room.len())]
}

pub fn list(room: &mut [u8]) -> &[u8] {
    text(SYS_ps, room)
}

pub fn system_information(room: &mut [u8]) -> &[u8] {
    text(SYS_sysinfo, room)
}

pub fn end(id: u32) {
    ask(SYS_kill, [id.into()]);
}

pub fn fill_with_random(bytes: &mut [u8]) -> bool {
    // SAFETY: the kernel writes at most `bytes.len()` bytes there.
    let len = unsafe { call(SYS_getrandom, [bytes.as_mut_ptr().addr() as u64, bytes.len() as u64, 0, 0, 0, 0]) };
    usize::try_from(len) == Ok(bytes.len())
}

pub fn set_wallpaper(name: &[u8]) {
    // SAFETY: the kernel only reads the name.
    with_name(name, |name| unsafe { call(SYS_setwall, [name, 0, 0, 0, 0, 0]) });
}

pub enum Fork {
    Child,
    Parent { child: u32 },
}

pub fn fork() -> Option<Fork> {
    let child = u32::try_from(ask(SYS_fork, [])).ok()?;
    Some(if child == 0 { Fork::Child } else { Fork::Parent { child } })
}

pub fn wait_for(child: u32) -> Option<i32> {
    let mut code = 0_i32;
    // SAFETY: the kernel writes one number.
    let result = unsafe { call(SYS_waitpid, [child.into(), (&raw mut code).expose_provenance() as u64, 0, 0, 0, 0]) };
    (result >= 0).then_some(code)
}

pub fn become_program(name: &[u8], argument: &[u8]) {
    with_name(name, |name| {
        // SAFETY: the kernel only reads the two texts.
        with_name(argument, |argument| unsafe { call(SYS_exec, [name, argument, 0, 0, 0, 0]) })
    });
}
