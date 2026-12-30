use super::deliver::{take, take_sent};
use super::*;
use crate::processes::end_if_killed;
use crate::task;
use crate::timer::Deadline;

pub enum Ended {
    TooLate,
    Interrupted,
}

pub fn take_any(process: Process, task: &Task, wanted: Set) -> Option<Sent> {
    let waiting = (pending(process).load(Acquire) | pending_of(task).load(Acquire)) & wanted;
    let signal = Signal::all().find(|&signal| signal.is_in(waiting) && take(process, task, signal))?;
    Some(take_sent(process, signal))
}

pub fn wait_for_any(wanted: u64, end: Option<Deadline>) -> Result<Sent, Ended> {
    const LONGEST_MS: u64 = 1000;
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return Err(Ended::Interrupted) };
    let wanted = wanted & !NEVER_BLOCKED;
    task.sig_awaited = wanted;
    let result = loop {
        end_if_killed();
        if let Some(sent) = take_any(process, task, wanted) {
            break Ok(sent);
        }
        if is_any_deliverable() {
            break Err(Ended::Interrupted);
        }
        if end.is_some_and(Deadline::is_over) {
            break Err(Ended::TooLate);
        }
        let look_again = Deadline::after_ms(LONGEST_MS);
        task::sleep_until(end.map_or(look_again, |end| end.min(look_again)));
    };
    task.sig_awaited = 0;
    result
}
