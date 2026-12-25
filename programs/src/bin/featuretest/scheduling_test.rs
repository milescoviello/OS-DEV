use core::sync::atomic::Ordering::Relaxed;

use ulib::memory::Mapping;
use ulib::system::*;
use ulib::{sleep_ms, uptime_ms};

use super::process_test::{in_child, start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("nice: a nice process gets less time", nice_gets_less),
    ("scheduling: policies and priorities", policies_have_priorities),
    ("scheduling: the higher priority runs first", higher_runs_first),
    ("processors: a process stays where it may run", process_stays_on_processor),
];

const FIRST_PROCESSOR: u32 = 1;

fn nice_gets_less() -> Outcome {
    const TIME_MS: u64 = 1000;
    let end = uptime_ms() + TIME_MS;
    let turns = |niceness: i32| {
        let segment = expect(memory_segment(IPC_PRIVATE as i32, 4096, IPC_CREAT), "segment")? as i32;
        let view = expect(Mapping::segment(segment, 4096), "view")?;
        remove_memory_segment(segment, IPC_RMID);
        start_check(|| {
            allow_processors(FIRST_PROCESSOR);
            set_niceness(niceness);
            while uptime_ms() < end {
                (0..10_000).for_each(|_| _ = view.word().fetch_add(1, Relaxed));
            }
            true
        })
        .map(|child| (child, view))
    };
    let (normal, nice) = (turns(0)?, turns(10)?);
    check(went_well(normal.0) & went_well(nice.0), "a child failed")?;
    let [normal, nice] = [normal, nice].map(|(_, view)| view.word().load(Relaxed));
    check(normal > 2 * nice, "both got about the same")
}

fn policies_have_priorities() -> Outcome {
    const UNKNOWN: u32 = 999;
    let range = |policy| (lowest_priority(policy), highest_priority(policy));
    check(range(SCHED_FIFO) == (Some(1), Some(99)) && range(SCHED_RR) == (Some(1), Some(99)), "other real-time range")?;
    check(range(SCHED_OTHER) == (Some(0), Some(0)), "ordinary processes have priorities")?;
    check(range(UNKNOWN) == (None, None), "an unknown policy has priorities")?;
    let now = || (policy(), policy_priority());
    check(now() == (Some(SCHED_OTHER.into()), Some(0)), "it begins with another policy")?;
    check(set_policy(SCHED_FIFO, 42).is_some(), "it cannot be changed")?;
    check(now() == (Some(SCHED_FIFO.into()), Some(42)), "the change does not show")?;
    let (mut seconds, mut nanoseconds) = (-1, -1);
    round_robin_time(&mut seconds, &mut nanoseconds);
    check(seconds == 0 && nanoseconds > 0, "round robin has no time slice")
}

fn higher_runs_first() -> Outcome {
    let set = expect(semaphore_set(IPC_PRIVATE as i32, 1, IPC_CREAT), "semaphore")? as i32;
    let segment = expect(memory_segment(IPC_PRIVATE as i32, 4096, IPC_CREAT), "segment")? as i32;
    let change = |sem_op| change_semaphores(set, &[sembuf { sem_num: 0, sem_op, sem_flg: 0 }], 1);
    let waiter = |priority, expected_place| {
        start_check(move || {
            let Some(places) = Mapping::segment(segment, 4096) else { return false };
            allow_processors(FIRST_PROCESSOR);
            set_policy(SCHED_FIFO, priority);
            change(-1).is_some() && places.word().fetch_add(1, Relaxed) == expected_place
        })
    };
    let (low, high) = (waiter(10, 1)?, waiter(50, 0)?);
    sleep_ms(150);
    check(change(2).is_some(), "the semaphore cannot be raised")?;
    let outcome = check(went_well(low) & went_well(high), "the lower one ran first");
    control_semaphore(set, 0, IPC_RMID, 0);
    remove_memory_segment(segment, IPC_RMID);
    outcome
}

fn process_stays_on_processor() -> Outcome {
    const NOT_THERE: u32 = 1 << 30;
    let all = expect(allowed_processors(), "processors")? as u32;
    let code = in_child(|| {
        let is_set = allow_processors(FIRST_PROCESSOR).is_some() && allowed_processors() == Some(1);
        let stays = (0..200).all(|_| let_others_run().is_some() && current_processor() == Some(0));
        (!(is_set && stays)).into()
    })?;
    check(code == 0, "it ran elsewhere")?;
    let others = all & !(1 << expect(current_processor(), "current processor")?);
    if others != 0 {
        check(allow_processors(others).is_some(), "it cannot move away")?;
        check(current_processor().is_some_and(|now| others >> now & 1 != 0), "it did not move away")?;
    }
    let before = allowed_processors();
    check(allow_processors(0).is_none() && allow_processors(NOT_THERE).is_none(), "it accepts no processor at all")?;
    check(allowed_processors() == before, "a refused change changed something")
}
