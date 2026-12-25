use testkit::{Fold, Recording, Rng};

use super::new::{Plan, adopt_first_cpu, adopt_this_cpu, create, free};
use super::queue::Queue;
use super::*;
use crate::cpu::TEST_CPU;

const TEST_CPUS: u32 = 3;
const MOST_TASKS: usize = 40;

unsafe extern "C" fn entry(_: *mut core::ffi::c_void) {}

fn use_cpu(cpu: u32) {
    TEST_CPU.store(cpu as i32, Relaxed);
}

fn step(rng: &mut Rng, tasks: &mut Vec<*mut Task>, fold: &mut Fold) {
    timer::pass(if rng.below(3) == 0 { rng.below(4) as u64 } else { 0 });
    use_cpu(rng.below(TEST_CPUS) as u32);
    let kind = rng.below(24);
    let running = current();
    let other = if tasks.is_empty() { null_mut() } else { tasks[rng.below(tasks.len() as u32)] };
    let number = rng.below(100) as i32;
    // SAFETY: the tasks in the list are allocated, and switching stacks does nothing in tests.
    unsafe {
        let is_free = (*running).pin_core < 0;
        match kind {
            0..6 => give_way(),
            6..9 if tasks.len() < MOST_TASKS => {
                tasks.push(create(entry, null_mut(), Plan { starts_stopped: number % 4 == 0, ..Plan::KERNEL }));
            }
            9 if is_free => sleep::block(0, 0, false),
            10 if is_free => sleep::block((timer::ms() + number as u64) * 1_000_000, 0, false),
            11 if is_free => sleep_ms(number as u64),
            6..15 => sleep::wake(other),
            15 => {
                set_nice(number - 50);
            }
            16 => {
                set_policy(number % 4, number);
            }
            17 if !other.is_null() => stop::stop(other),
            17..20 if !other.is_null() => stop::resume(&mut *other),
            20 if is_free => {
                set_affinity(number as u32 % 9);
            }
            21 => wake_sleepers(),
            22 => count_tick(10, number % 2 != 0),
            23 if is_free && number < 30 => {
                switch::leave();
                switch::finish();
                if let Some(at) = tasks.iter().position(|&task| task == running) {
                    tasks.swap_remove(at);
                }
                fold.number(i64::from(stop::is_off_its_stack(running)));
                free(running);
            }
            _ => {}
        }
    }
}

#[test]
fn tasks_run_in_the_order_the_c_scheduler_ran_them() {
    let _turn = crate::cpu::TEST_TURN.lock();
    crate::cpu::set_test_count(TEST_CPUS as i32);
    use_cpu(0);
    timer::pass(1);
    adopt_first_cpu(0);
    for cpu in 1..TEST_CPUS {
        use_cpu(cpu);
        adopt_this_cpu(0);
    }
    use_cpu(TEST_CPUS);
    let mut recording = Recording::open("tasks");
    let mut rng = Rng::new(31);
    let mut tasks = Vec::new();
    for round in 0..40 {
        let mut fold = Fold::default();
        for _ in 0..1000 {
            step(&mut rng, &mut tasks, &mut fold);
            fold.number(id());
        }
        // SAFETY: the tasks are allocated, and nothing else runs.
        unsafe {
            for task in queue::ring(current()) {
                let info = account::describe(&*task, timer::ms());
                fold.number(info.id);
                fold.number(info.state);
                fold.number(info.run_ms as i64);
                fold.number(info.nswitch as i64);
                fold.number(info.policy);
            }
            for &task in &tasks {
                fold.number((*task).vruntime as i64);
                fold.number((*task).nvcsw as i64);
                fold.number((*task).nivcsw as i64);
                fold.number((*task).wake_pending);
            }
        }
        fold.number(account::runnable() as i64);
        recording.check_fold(&format!("round {round}"), &mut fold);
    }
    recording.finish();
}

struct TwoCpus {
    queue: Queue,
    running: [*mut Task; 2],
    ms: u64,
}

impl TwoCpus {
    fn choose(&mut self, cpu: usize) {
        use_cpu(cpu as u32);
        let running = self.running[cpu];
        // SAFETY: the tasks live as long as the test, and only this thread uses them.
        unsafe {
            self.queue.charge(&mut *running, self.ms);
            let next = self.queue.choose(running).unwrap();
            (*running).state = READY;
            (*next).state = RUNNING;
            (*next).last_in = self.ms;
            self.running[cpu] = next;
        }
    }
}

#[test]
fn every_ready_task_runs_soon_after_one_gave_way_often() {
    const TASKS: usize = 5;
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let mut tasks: [Task; TASKS] = [const { unsafe { core::mem::zeroed() } }; TASKS];
    let start: *mut Task = tasks.as_mut_ptr();
    let [holder, own_loop, never_waits, spinner, only_there] = [0, 1, 2, 3, 4].map(|at| start.wrapping_add(at));
    let mut turns = [0; TASKS];
    // SAFETY: as in `TwoCpus::choose`.
    unsafe {
        for (task, next, only_cpu, state) in [
            (holder, own_loop, -1, RUNNING),
            (own_loop, never_waits, 1, RUNNING),
            (never_waits, holder, 1, READY),
            (spinner, holder, -1, BLOCKED),
            (only_there, holder, 1, BLOCKED),
        ] {
            (*task).next = next;
            (*task).pin_core = only_cpu;
            (*task).affinity = u32::MAX;
            (*task).state = state;
        }
        let mut cpus = TwoCpus { queue: Queue::new(), running: [holder, own_loop], ms: 1 };
        (0..100_000).for_each(|_| cpus.choose(0));
        cpus.queue.put_last(own_loop);
        cpus.choose(1);
        for task in [spinner, only_there] {
            cpus.queue.make_ready(&mut *task);
            queue::insert_after(own_loop, task);
        }
        for _ in 0..400 {
            cpus.ms += 1;
            for cpu in [0, 1] {
                if cpus.running[cpu] == own_loop {
                    cpus.queue.put_last(own_loop);
                }
                cpus.choose(cpu);
                turns[cpus.running[cpu].offset_from(start) as usize] += 1;
            }
        }
    }
    let [holder, own_loop, never_waits, spinner, only_there] = turns;
    assert!([holder, never_waits, spinner, only_there].into_iter().all(|turns| turns > 100), "{turns:?}");
    assert!(own_loop < 10, "{turns:?}");
}

#[test]
fn a_task_that_holds_a_lock_goes_on_until_it_let_go() {
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let [mut running, mut other]: [Task; 2] = [const { unsafe { core::mem::zeroed() } }; 2];
    use_cpu(0);
    let before = this_cpu().current.swap(&raw mut running, Relaxed);
    (running.next, other.next) = (&raw mut other, &raw mut running);
    for (locks, state, wanted) in
        [(1, READY, (READY, 1)), (1, BLOCKED, (READY, 1)), (0, READY, (STOPPED, 0)), (0, BLOCKED, (STOPPED, 0))]
    {
        (other.locks, other.state, other.stop_pending) = (locks, state, 0);
        // SAFETY: both tasks live as long as the test, and only this thread uses them.
        unsafe { stop::stop(&raw mut other) };
        assert_eq!((other.state, other.stop_pending), wanted, "{locks} locks in state {state}");
    }
    let lock = crate::lock::TaskLock::new(());
    let guard = lock.lock();
    assert_eq!(running.locks, 1);
    drop(guard);
    assert_eq!(running.locks, 0);
    this_cpu().current.store(before, Relaxed);
}
