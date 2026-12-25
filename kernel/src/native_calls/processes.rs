use alloc::vec::Vec;
use core::ffi::c_int;

use super::{Arguments, calls};
use crate::bindings::{rlimit, ru_timeval, rusage, siginfo, task_info_t, tms};
use crate::files::Path;
use crate::processes::{
    Process, activity, embedded, exec, fork, limits, names, rights, run_linux, start, start_from_file, threads, trace,
    wait,
};
use crate::task::{self, account, thread_pointer};
use crate::timer;

const OWN: u64 = 0;

fn start_program(a: &Arguments) -> Option<()> {
    let (name, argument) = (a.text(0)?, a.text_or_empty(1)?);
    if start::embedded(&name, &argument, None).is_some() { Some(()) } else { start_from_file(&name) }
}

fn start_jailed(a: &Arguments) -> Option<()> {
    let promises = rights::parse_promises(&a.text(1)?)?;
    start::embedded(&a.text(0)?, b"", Some((promises, &a.text_or_empty(2)?))).map(|_| ())
}

/// The shell marks a character that it keeps from separating words with the highest bit.
pub fn split_words(line: &[u8]) -> Vec<Vec<u8>> {
    const MOST: usize = 16;
    const MARK: u8 = 0x80;
    let words = line.split(|&byte| byte == b' ').filter(|word| !word.is_empty());
    words.take(MOST).map(|word| word.iter().map(|byte| byte & !MARK).collect()).collect()
}

fn start_linux(a: &Arguments) -> Option<c_int> {
    let name = a.path(0)?;
    let is_on_disk = !name.bytes().starts_with(b"/") || name.bytes().starts_with(b"/disk");
    let path = if is_on_disk { name } else { Path::new(&[b"/disk2", name.bytes()]).ok()? };
    let words = split_words(&a.text_or_empty(1).unwrap_or_default());
    let arguments: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    run_linux(path.bytes(), &arguments, a.process?).map(Process::id)
}

fn wait_for_child(a: &Arguments) -> Option<i64> {
    let mut status = 0;
    if a.has(1) {
        a.can_write::<c_int>(1)?;
    }
    // SAFETY: the status is a number.
    let id = unsafe { wait::app_waitpid(a.int(0), &raw mut status) };
    if id > 0 {
        a.write_if_wanted(1, status)?;
    }
    Some(id)
}

fn wait_for_details(a: &Arguments) -> Option<i64> {
    let mut details = siginfo { si_signo: 0, si_errno: 0, si_code: 0, si_pid: 0, si_uid: 0, si_status: 0 };
    if a.has(2) {
        a.can_write::<siginfo>(2)?;
    }
    // SAFETY: the details are the kernel's.
    let result = unsafe { wait::app_waitid(a.int(0), a.int(1), &raw mut details, a.int(3)) };
    if result == 0 {
        a.write_if_wanted(2, details)?;
    }
    Some(result)
}

fn kill(a: &Arguments) -> Option<()> {
    const DEAD: c_int = 3;
    let is_wanted = |found: &task_info_t| found.state != DEAD;
    let found = account::of_program(a.int(0)).filter(is_wanted)?;
    Process::of(found.proc_.cast())?.kill();
    Some(())
}

fn usage(a: &Arguments) -> Option<()> {
    let none = ru_timeval { tv_sec: 0, tv_usec: 0 };
    let mut usage =
        rusage { ru_utime: none, ru_stime: none, ru_maxrss: 0, ru_minflt: 0, ru_majflt: 0, ru_nvcsw: 0, ru_nivcsw: 0 };
    if a.word(0) == OWN {
        let time = |ms: u64| ru_timeval { tv_sec: (ms / 1000) as i64, tv_usec: (ms % 1000 * 1000) as i64 };
        let task = task::usage();
        (usage.ru_utime, usage.ru_stime) = (time(task.user_ms), time(task.system_ms));
        (usage.ru_nvcsw, usage.ru_nivcsw) = (task.waits as i64, task.interruptions as i64);
        let [minor, major] = a.process.map_or([0; 2], |process| activity(process).minor_and_major_faults());
        (usage.ru_minflt, usage.ru_majflt) = (minor as i64, major as i64);
        usage.ru_maxrss = (super::memory::resident_bytes(a) / 1024) as i64;
    }
    a.write(1, usage)
}

fn end(a: &Arguments) -> Option<()> {
    a.process?.exit(a.int(0))
}

fn times(a: &Arguments) -> Option<u64> {
    const MS: u64 = 10;
    let own = task::usage();
    let (tms_utime, tms_stime) = ((own.user_ms / MS) as i64, (own.system_ms / MS) as i64);
    a.write(0, tms { tms_utime, tms_stime, tms_cutime: 0, tms_cstime: 0 })?;
    Some(timer::ms() / MS)
}

fn limit(a: &Arguments) -> Option<()> {
    let value = limits::getrlimit(a.int(0));
    a.write(1, rlimit { rlim_cur: value, rlim_max: value })
}

fn is_about_itself(a: &Arguments) -> Option<()> {
    const PROCESS: c_int = 0;
    let is_own = !a.has(1) || a.process.is_some_and(|process| process.id() == a.int(1));
    (a.int(0) == PROCESS && is_own).then_some(())
}

fn turn_length(a: &Arguments) -> Option<()> {
    let ms = task::turn_ms();
    a.write_if_wanted(0, ms / 1000)?;
    a.write_if_wanted(1, ms % 1000 * 1_000_000)
}

fn give_up_paths(a: &Arguments) -> Option<()> {
    let access = rights::parse_access(&a.text_or_empty(1)?);
    rights::unveil(a.process?, &a.text_or_empty(0)?, access)
}

fn own_name(a: &Arguments) -> Option<usize> {
    let argument = names(a.process?).argument.get();
    a.print(0, a.small_len(1)?, |out| write!(out, "{}", argument.escape_ascii()))
}

calls! {
    SYS_getpid NOTHING |a| => a.process?.id();
    SYS_getppid NOTHING |a| => a.process?.parent();
    SYS_gettid NOTHING |_a| => task::id();
    SYS_getuid NOTHING |_a| => ();
    SYS_getgid NOTHING |_a| => ();
    SYS_geteuid NOTHING |_a| => ();
    SYS_getegid NOTHING |_a| => ();
    SYS_getarg STDIO |a| => own_name(a)?;
    SYS_apps PROC |a| => a.print(0, a.small_len(1)?, |out| embedded::print_names(out))?;
    SYS_spawn PROC |a| => start_program(a)?;
    SYS_jail NOTHING |a| => start_jailed(a)?;
    SYS_linux_run NOTHING |a| => start_linux(a)?;
    SYS_exec PROC |a| => exec::native(a.process?, &a.text(0)?, &a.text_or_empty(1)?, a.registers)?;
    SYS_fork PROC |a| => fork::fork_here(a.process?, a.registers)?;
    SYS_waitpid PROC |a| => wait_for_child(a)?;
    SYS_waitid PROC |a| => wait_for_details(a)?;
    SYS_exit NOTHING |a| => end(a)?;
    SYS_kill PROC |a| => kill(a)?;
    SYS_clone THREAD |a| => threads::start_native(a.process?, a.registers, a.word(0), a.word(1), a.word(2))?;
    SYS_join THREAD |a| => threads::app_join(a.int(0));
    SYS_thread_exit NOTHING |_a| => threads::app_thread_exit();
    SYS_set_tid_address NOTHING |a| => threads::app_set_tid_address(a.word(0));
    SYS_set_tls NOTHING |a| => thread_pointer::task_set_fs_base(a.word(0));
    SYS_set_robust_list NOTHING |a| => task::task_set_robust(a.word(0));
    SYS_prctl NOTHING |a| => names::prctl(a.int(0), a.word(1));
    SYS_nice STDIO |a| => task::task_set_nice(a.int(0));
    SYS_getpriority NOTHING |a| => { is_about_itself(a)?; task::task_get_nice() };
    SYS_setpriority NOTHING |a| => { is_about_itself(a)?; task::task_set_nice(a.int(2)); };
    SYS_sched_yield NOTHING |_a| => task::give_way();
    SYS_sched_setscheduler STDIO |a| => task::task_set_sched(a.int(0), a.int(1));
    SYS_sched_getscheduler STDIO |_a| => task::task_get_sched();
    SYS_sched_getparam STDIO |_a| => task::task_get_sched_priority();
    SYS_sched_get_priority_max STDIO |a| => task::task_sched_get_priority_max(a.int(0));
    SYS_sched_get_priority_min STDIO |a| => task::task_sched_get_priority_min(a.int(0));
    SYS_sched_rr_get_interval STDIO |a| => turn_length(a)?;
    SYS_sched_setaffinity STDIO |a| => task::task_set_affinity(a.word(0) as u32);
    SYS_sched_getaffinity NOTHING |_a| => u64::from(task::task_get_affinity());
    SYS_getrlimit STDIO |a| => limit(a)?;
    SYS_setrlimit STDIO |a| => limits::setrlimit(a.int(0), a.read::<rlimit>(1)?.rlim_cur);
    SYS_prlimit NOTHING |a| => limits::prlimit(a.int(0), a.int(1), a.word(2), a.int(3));
    SYS_getrusage STDIO |a| => usage(a)?;
    SYS_times NOTHING |a| => times(a)?;
    SYS_pledge NOTHING |a| => rights::promise(a.process?, rights::parse_promises(&a.text(0)?)?)?;
    SYS_unveil NOTHING |a| => give_up_paths(a)?;
    SYS_seccomp NOTHING |a| => trace::seccomp_arm(a.int(0));
    SYS_seccomp_filter NOTHING |a| => rights::install_filter(a.process?, a.input(0, a.len(1))?)?;
    SYS_seccomp_wait NOTHING |a| => { a.can_write::<[u64; 4]>(1)?; trace::wait_for_call(a.int(0))?.map_or(Some(0), |call| a.write(1, call).map(|()| 1))? };
    SYS_seccomp_reply NOTHING |a| => trace::seccomp_reply(a.int(0), a.int(1), a.signed(2));
    SYS_singlestep NOTHING |a| => trace::start_steps(a.process?, a.registers, a.int(0));
    SYS_ptrace PROC |a| => trace::ptrace(a.signed(0), a.int(1), a.word(2), a.word(3));
    SYS_process_vm_read PROC |a| => { a.output(2, a.len(3))?; trace::process_vm_read(a.int(0), a.word(1), a.word(2), a.word(3)) };
    SYS_process_vm_write PROC |a| => { a.input(2, a.len(3))?; trace::process_vm_write(a.int(0), a.word(1), a.word(2), a.word(3)) };
}
