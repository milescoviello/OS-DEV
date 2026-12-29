use testkit::{Fold, Recording, Rng};

use super::new::{Plan, adopt_first_cpu, adopt_this_cpu, create, free};
use super::queue::Queue;
use super::*;
use crate::cpu::TEST_CPU;
use crate::timer::NS_PER_MS;

const TEST_CPUS: u32 = 3;
const MOST_TASKS: usize = 40;

unsafe extern "C" fn entry(_: *mut core::ffi::c_void) {}

/// The queue and the numbers of the tasks belong to the whole kernel, so another test may have used them.
fn start_with(cpus: u32) {
    *queue::QUEUE.lock() = Queue::new();
    new::NEXT_ID.store(0, Relaxed);
    crate::cpu::set_test_count(cpus as i32);
    use_cpu(0);
    adopt_first_cpu(0);
}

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
            // The recording is from a kernel that stopped a task while it ran on another CPU.
            17 if !other.is_null() && other != running && (*other).state == RUNNING => {
                ((*other).state, (*other).wake_at, (*other).wake_pending) = (STOPPED, 0, 0);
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
fn a_task_that_is_woken_while_its_cpu_leaves_it_is_ready_after_that() {
    let _turn = crate::cpu::TEST_TURN.lock();
    timer::pass(1);
    start_with(TEST_CPUS);
    // SAFETY: the task is allocated, and switching stacks does nothing in tests.
    unsafe {
        let task = create(entry, null_mut(), Plan::KERNEL);
        (*task).state = BLOCKED;
        this_cpu().leaving.store(task, Relaxed);
        let before = changes();
        sleep::wake(task);
        assert_eq!(((*task).state, changes()), (BLOCKED, before));
        switch::finish();
        assert_eq!(((*task).state, (*task).wake_pending, changes()), (READY, 0, before + 1));
    }
}

#[test]
fn a_cpu_that_goes_on_to_a_task_is_not_idle_any_more() {
    let _turn = crate::cpu::TEST_TURN.lock();
    timer::pass(1);
    start_with(1);
    // SAFETY: the task is allocated, and switching stacks does nothing in tests.
    let task = unsafe { create(entry, null_mut(), Plan::KERNEL) };
    crate::cpu::local_apic::set_idle(true);
    while current() != task {
        give_way();
    }
    assert!(!crate::cpu::local_apic::is_idle(0));
}

#[test]
fn those_who_wait_for_a_lock_are_woken_one_by_one_in_their_order() {
    let _turn = crate::cpu::TEST_TURN.lock();
    timer::pass(1);
    start_with(1);
    let mut waiters = crate::wait::Waiters::new();
    let first = current();
    // SAFETY: the tasks are allocated, and switching stacks does nothing in tests.
    unsafe {
        let tasks: Vec<*mut Task> = (0..12).map(|_| create(entry, null_mut(), Plan::KERNEL)).collect();
        for &task in &tasks {
            this_cpu().current.store(task, Relaxed);
            waiters.join();
            (*task).state = BLOCKED;
        }
        this_cpu().current.store(first, Relaxed);
        for count in 1..=tasks.len() {
            waiters.wake_first();
            let ready = tasks.iter().take_while(|&&task| (*task).state == READY).count();
            assert_eq!((ready, tasks.iter().filter(|&&task| (*task).state == READY).count()), (count, count));
        }
    }
}

#[test]
fn tasks_run_in_the_recorded_order() {
    let _turn = crate::cpu::TEST_TURN.lock();
    timer::pass(1);
    start_with(TEST_CPUS);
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
                let info = account::describe(&*task, timer::ns());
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
        let own_tasks_of_cpus = i64::from(TEST_CPUS);
        fold.number(account::runnable() as i64 + own_tasks_of_cpus);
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
            self.queue.charge(&mut *running, self.ms * NS_PER_MS, NS_PER_MS);
            let next = self.queue.choose(running).unwrap();
            (*running).state = READY;
            (*next).state = RUNNING;
            (*next).last_in = self.ms * NS_PER_MS;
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
fn a_nice_task_gets_less_time_whatever_other_cpus_do() {
    const TASKS: usize = 3;
    const NICE_10: u32 = 110;
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let mut tasks: [Task; TASKS] = [const { unsafe { core::mem::zeroed() } }; TASKS];
    let start: *mut Task = tasks.as_mut_ptr();
    let [normal, nice, alone] = [0, 1, 2].map(|at| start.wrapping_add(at));
    let mut turns = [0; TASKS];
    // SAFETY: as in `TwoCpus::choose`.
    unsafe {
        for (task, next, only_cpu, weight, state) in [
            (normal, nice, 0, NORMAL_WEIGHT, RUNNING),
            (nice, alone, 0, NICE_10, READY),
            (alone, normal, 1, NORMAL_WEIGHT, RUNNING),
        ] {
            (*task).next = next;
            (*task).pin_core = only_cpu;
            (*task).weight = weight;
            (*task).state = state;
        }
        let mut cpus = TwoCpus { queue: Queue::new(), running: [normal, alone], ms: 1 };
        for _ in 0..1000 {
            cpus.ms += 10;
            (0..20).for_each(|_| cpus.choose(1));
            cpus.choose(0);
            turns[cpus.running[0].offset_from(start) as usize] += 1;
        }
    }
    let [normal, nice, _] = turns;
    assert!(normal > 7 * nice && nice > 50, "{turns:?}");
}

#[test]
fn a_task_keeps_the_cpu_it_has_just_got_until_the_next_tick() {
    let _turn = crate::cpu::TEST_TURN.lock();
    start_with(1);
    // SAFETY: the entry never runs in tests, and the task is freed when nothing uses it any more.
    unsafe {
        let other = create(entry, null_mut(), Plan::KERNEL);
        let own = current();
        give_way();
        while current() == own {
            give_way();
        }
        assert_eq!(current(), other);
        timer::pass(10);
        switch::tick();
        assert_eq!(current(), other, "an overdue tick took the CPU away at once");
        timer::pass(10);
        switch::tick();
        assert_eq!(current(), own);
    }
}

#[test]
fn a_cpu_leaves_its_own_loop_for_a_task_that_ran_far_ahead() {
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let mut tasks: [Task; 3] = [const { unsafe { core::mem::zeroed() } }; 3];
    let start: *mut Task = tasks.as_mut_ptr();
    let [own_loop, ahead, elsewhere] = [0, 1, 2].map(|at| start.wrapping_add(at));
    // SAFETY: as in `TwoCpus::choose`.
    unsafe {
        for (task, next, only_cpu, state) in
            [(own_loop, ahead, 0, RUNNING), (ahead, elsewhere, -1, READY), (elsewhere, own_loop, 1, RUNNING)]
        {
            (*task).next = next;
            (*task).pin_core = only_cpu;
            (*task).affinity = u32::MAX;
            (*task).state = state;
        }
        let mut cpus = TwoCpus { queue: Queue::new(), running: [own_loop, elsewhere], ms: 1 };
        (0..1000).for_each(|_| cpus.queue.charge(&mut *ahead, 0, NS_PER_MS));
        cpus.queue.put_last(own_loop);
        cpus.choose(0);
        assert_eq!(cpus.running[0], ahead);
    }
}

#[test]
fn a_task_goes_on_until_it_let_go_of_everything() {
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let [mut running, mut other]: [Task; 2] = [const { unsafe { core::mem::zeroed() } }; 2];
    use_cpu(0);
    let before = this_cpu().current.swap(&raw mut running, Relaxed);
    (running.next, other.next) = (&raw mut other, &raw mut running);
    for (locks, state, wanted) in [
        (1, READY, (READY, 1)),
        (1, BLOCKED, (READY, 1)),
        (0, READY, (STOPPED, 0)),
        (0, BLOCKED, (STOPPED, 0)),
        (0, RUNNING, (RUNNING, 1)),
    ] {
        (other.locks, other.state, other.stop_pending) = (locks, state, 0);
        // SAFETY: both tasks live as long as the test, and only this thread uses them.
        unsafe { stop::stop(&raw mut other) };
        assert_eq!((other.state, other.stop_pending), wanted, "{locks} locks in state {state}");
    }
    other.stop_pending = 0;
    for (locks, in_kernel, state, wanted) in [
        (1, 1, READY, (READY, 1)),
        (1, 1, BLOCKED, (BLOCKED, 1)),
        (0, 1, READY, (READY, 1)),
        (0, 1, BLOCKED, (STOPPED, 0)),
        (0, 0, READY, (STOPPED, 0)),
        (0, 0, RUNNING, (RUNNING, 1)),
    ] {
        (other.locks, other.in_kernel, other.state, other.pause_pending) = (locks, in_kernel, state, 0);
        // SAFETY: as above.
        unsafe { stop::pause(&raw mut other) };
        assert_eq!((other.state, other.pause_pending), wanted, "{locks} locks, {in_kernel} calls, state {state}");
        assert_eq!(other.stop_pending, 0);
        stop::resume(&mut other);
        assert_eq!(other.pause_pending, 0);
    }
    let lock = crate::lock::TaskLock::new(());
    let guard = lock.lock();
    assert_eq!(running.locks, 1);
    drop(guard);
    assert_eq!(running.locks, 0);
    this_cpu().current.store(before, Relaxed);
}

#[test]
fn a_task_that_mostly_waits_runs_as_soon_as_it_wakes_up() {
    const SHORT: u64 = NS_PER_MS / 50;
    let _turn = crate::cpu::TEST_TURN.lock();
    // SAFETY: a task of zeros is valid.
    let [mut busy, mut waiter]: [Task; 2] = [const { unsafe { core::mem::zeroed() } }; 2];
    (busy.next, waiter.next) = (&raw mut waiter, &raw mut busy);
    (busy.affinity, waiter.affinity) = (u32::MAX, u32::MAX);
    (busy.state, waiter.state) = (RUNNING, BLOCKED);
    let mut queue = Queue::new();
    let mut now = 0;
    use_cpu(0);
    for turn in 0..1000 {
        now += 2 * NS_PER_MS;
        queue.make_ready(&mut waiter);
        assert!(busy.is_ahead_of(&waiter, now).is_some(), "turn {turn}");
        queue.charge(&mut busy, now, 0);
        // SAFETY: both tasks live as long as the test, and only this thread uses them.
        assert_eq!(unsafe { queue.choose(&raw mut busy) }, Some(&raw mut waiter), "turn {turn}");
        waiter.last_in = now;
        now += SHORT;
        queue.charge(&mut waiter, now, 0);
        (waiter.state, busy.last_in) = (BLOCKED, now);
    }
    waiter.vruntime = busy.vruntime;
    assert_eq!(busy.is_ahead_of(&waiter, now + SHORT), None, "not worth a switch yet");
    assert!(busy.is_ahead_of(&waiter, now + 2 * NS_PER_MS).is_some());
    waiter.policy = ROUND_ROBIN;
    assert!(busy.is_ahead_of(&waiter, now).is_some() && waiter.is_ahead_of(&busy, now).is_none());
}
