use super::deliver::{take, take_sent};
use super::*;
use crate::processes::end_if_killed;
use crate::{task, timer};

pub enum Ended {
    TooLate,
    Interrupted,
}

fn take_any(process: Process, task: &Task, wanted: Set) -> Option<Sent> {
    let waiting = (pending(process).load(Acquire) | pending_of(task).load(Acquire)) & wanted;
    let signal = Signal::all().find(|&signal| signal.is_in(waiting) && take(process, task, signal))?;
    Some(take_sent(process, signal))
}

pub fn wait_for_any(wanted: u64, until_ns: Option<u64>) -> Result<Sent, Ended> {
    const LONGEST_MS: u64 = 1000;
    const NS_PER_MS: u64 = 1_000_000;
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
        let left_ms = until_ns.map_or(LONGEST_MS, |until| until.saturating_sub(timer::ns()).div_ceil(NS_PER_MS));
        if left_ms == 0 {
            break Err(Ended::TooLate);
        }
        task::sleep_until_woken(left_ms.min(LONGEST_MS));
    };
    task.sig_awaited = 0;
    result
}
