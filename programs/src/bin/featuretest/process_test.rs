use alloc::string::String;
use alloc::vec::Vec;
use core::arch::asm;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use ulib::library::Library;
use ulib::process::{Fork, become_program, fork, wait_for};
use ulib::system::*;
use ulib::{files, program, sleep_ms};

use super::descriptor_test::{new_pipe, number};
use super::{ARGUMENT_FILE, LEAVE, Outcome, SAVE_ARGUMENT, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("fork: memory is copied when it changes", fork_copies),
    ("exec: another program in the same process", exec_replaces),
    ("exec: a program that can be anywhere", movable_program_runs),
    ("shared libraries: functions, pointers and imports", libraries_are_loaded),
    ("directory: each process has its own", directory_stays),
    ("namespace: a private bind", bind_is_private),
    ("exec: a long argument arrives whole or not at all", argument_arrives),
    ("identity: system, user and parent", process_knows_who_it_is),
    ("host name: it can be changed", host_name_changes),
    ("priority: it can be changed", priority_changes),
    ("random bytes: up to 256", random_bytes_differ),
    ("waitid: how a child ended", end_is_described),
    ("Linux calls: a native program can make them", linux_calls_are_answered),
];

pub fn start(work: impl FnOnce() -> i32) -> Result<u32, String> {
    match expect(fork(), "child")? {
        Fork::Child => program::exit(work()),
        Fork::Parent { child } => Ok(child),
    }
}

pub struct Child {
    pub process: u32,
    pub task: u32,
}

/// `fork` gives the number of the process, but the call that ends a program wants that of its task.
pub fn start_to_end_it(work: impl FnOnce() -> i32) -> Result<Child, String> {
    let [output, input] = new_pipe()?;
    let process = start(|| {
        write(input, &thread_id().unwrap_or(0).to_le_bytes());
        close(output);
        close(input);
        work()
    })?;
    let task = expect(number(output), "number of the task")? as u32;
    close(output);
    close(input);
    Ok(Child { process, task })
}

pub fn in_child(work: impl FnOnce() -> i32) -> Result<i32, String> {
    expect(wait_for(start(work)?), "exit code")
}

pub fn start_check(work: impl FnOnce() -> bool) -> Result<u32, String> {
    start(|| (!work()).into())
}

pub fn went_well(child: u32) -> bool {
    wait_for(child) == Some(0)
}

fn fork_copies() -> Outcome {
    static SHARED: AtomicU32 = AtomicU32::new(111);
    let code = in_child(|| {
        let inherited = SHARED.swap(222, Relaxed);
        if inherited == 111 { 7 } else { 1 }
    })?;
    check(code == 7, "the child did not inherit the value")?;
    check(SHARED.load(Relaxed) == 111, "the child changed the parent's copy")
}

fn exec_replaces() -> Outcome {
    let code = in_child(|| {
        become_program(b"featuretest", LEAVE);
        1
    })?;
    check(code == 7, "the new program did not run")
}

fn movable_program_runs() -> Outcome {
    let code = in_child(|| {
        become_program(b"pietest", b"");
        1
    })?;
    check(code == 7, "a pointer was not corrected")
}

fn libraries_are_loaded() -> Outcome {
    type Function = extern "C" fn(i32, i32, i32) -> i32;
    let library = expect(Library::open("DLTEST.SO", &[]), "first library")?;
    let base = expect(Library::open("DLBASE.SO", &[]), "second library")?;
    let user = expect(Library::open("DLEXT.SO", &[&base]), "library that uses the second")?;
    let call = |library: &Library, name: &[u8], [a, b, c]: [i32; 3]| {
        let address = expect(library.address_of(name), "function")?;
        // SAFETY: the function is there. It takes at most three numbers, and ignores the others.
        let function: Function = unsafe { core::mem::transmute(address) };
        Ok::<_, String>(function(a, b, c))
    };
    check(call(&library, b"greet", [40, 0, 0])? == 42, "a function gave another result")?;
    check(call(&library, b"answer", [0; 3])? == 42, "a pointer in the library was not corrected")?;
    check(call(&user, b"ext_mac", [6, 7, 3])? == 45, "a function of another library was not found")?;
    check(library.address_of(b"base_mul").is_none(), "it has a function of another library")
}

fn directory_stays() -> Outcome {
    const MOST_BYTES: usize = 4096;
    check(chdir(Name(b"/proc")).is_some(), "no /proc")?;
    in_child(|| chdir(Name(b"/tmp")).is_none().into())?;
    let list = files::list(MOST_BYTES);
    check(list.windows(6).any(|part| part == b"uptime"), "the child moved the parent")
}

fn argument_arrives() -> Outcome {
    const FAILED: i32 = 9;
    let start_with = |argument: &[u8]| {
        in_child(|| {
            become_program(b"featuretest", argument);
            FAILED
        })
    };
    let argument = [SAVE_ARGUMENT, &"\"it's\" 100% für dich\\ ".as_bytes().repeat(120)].concat();
    check(start_with(&argument)? == 0, "the program does not start")?;
    let arrived = expect(files::read_start(ARGUMENT_FILE, 2 * argument.len()), "the argument")?;
    check(arrived == argument, "another argument arrived")?;
    check(start_with(&[SAVE_ARGUMENT, &[b'x'; 4096]].concat())? == FAILED, "one that does not fit is cut")
}

fn bind_is_private() -> Outcome {
    const FILE: &str = "/scratch/ns.txt";
    const MORE_THAN_NAMESPACES: usize = 10;
    for _ in 0..MORE_THAN_NAMESPACES {
        let code = in_child(|| {
            let is_ready = unshare().is_some() && bind(Name(b"/tmp"), Name(b"/scratch")).is_some();
            let is_written = is_ready && files::write(FILE, b"private");
            (!is_written || files::read_start(FILE, 32).as_deref() != Some(b"private")).into()
        })?;
        check(code == 0, "the bind did not work in the child")?;
    }
    check(files::read_start(FILE, 32).is_none(), "the parent sees the child's bind")
}

fn text(field: &[i8]) -> Vec<u8> {
    field.iter().map(|&byte| byte.cast_unsigned()).take_while(|&byte| byte != 0).collect()
}

fn process_knows_who_it_is() -> Outcome {
    let mut system = utsname::empty();
    check(about_system(&mut system).is_some(), "no system")?;
    check(text(&system.sysname) == b"OS-DEV" && text(&system.machine) == b"x86_64", "another system")?;
    check(!text(&system.release).is_empty(), "it has no version")?;
    check([user(), effective_user(), group(), effective_group()] == [Some(0); 4], "another user")?;
    let own = process_id();
    check(went_well(start_check(|| parent_id() == own)?), "the child has another parent")
}

fn host_name_changes() -> Outcome {
    const NEW: &[u8] = b"os-dev-box";
    let mut before = [0; 64];
    check(host_name(&mut before).is_some(), "there is none")?;
    set_host_name(NEW);
    let mut now = [0; 64];
    let mut system = utsname::empty();
    let is_known = host_name(&mut now).is_some() && about_system(&mut system).is_some();
    set_host_name(before.split(|&byte| byte == 0).next().unwrap_or(b"osdev"));
    check(is_known && now.starts_with(NEW) && text(&system.nodename) == NEW, "it did not change")
}

fn priority_changes() -> Outcome {
    check(set_priority(PRIO_PROCESS, 0, 7).is_some(), "it cannot be changed")?;
    check(priority(PRIO_PROCESS, 0) == Some(7), "it is another one")
}

fn random_bytes_differ() -> Outcome {
    let (mut first, mut second) = ([0; 32], [0; 32]);
    check(random_bytes(&mut first).is_some() && random_bytes(&mut second).is_some(), "there are none")?;
    check(first != second && first != [0; 32], "they repeat")?;
    check(random_bytes(&mut [0; 300]).is_none(), "it gave more than it may at once")
}

fn end_is_described() -> Outcome {
    let child = start(|| {
        sleep_ms(200);
        42
    })?;
    let mut end = siginfo { si_pid: -1, ..siginfo::empty() };
    let mut wait = |options| {
        wait_for_end(P_PID, child, &mut end, options).map(|_| (end.si_pid.cast_unsigned(), end.si_status, end.si_code))
    };
    check(wait(WNOHANG | WEXITED).is_some_and(|(process, ..)| process == 0), "it ended too early")?;
    check(wait(WEXITED) == Some((child, 42, CLD_EXITED as i32)), "another end")
}

fn linux_calls_are_answered() -> Outcome {
    const PROCESS_ID: u64 = 39;
    const UNKNOWN: u64 = 9999;
    const NO_SUCH_CALL: i64 = -38;
    let ask = |number: u64| {
        let answer: i64;
        // SAFETY: neither call has arguments. The instruction overwrites these two registers.
        unsafe { asm!("syscall", inout("rax") number => answer, out("rcx") _, out("r11") _, options(nostack)) };
        answer
    };
    check(process_id() == u64::try_from(ask(PROCESS_ID)).ok(), "another process")?;
    check(ask(UNKNOWN) == NO_SUCH_CALL, "an unknown call has another answer")
}
