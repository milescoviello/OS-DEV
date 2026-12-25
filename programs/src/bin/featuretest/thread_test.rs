use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

use alloc::vec::Vec;

use ulib::lock::Lock;
use ulib::memory::{Mapping, wait_on, wake};
use ulib::process::{Fork, fork, wait_for};
use ulib::thread::{HeldLocks, OWNER_DIED};
use ulib::{program, sleep_ms, system, thread, uptime_ms};

use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("threads: a lock and memory of their own", threads_share),
    ("robust futex: the owner of a lock ends", lock_survives_its_owner),
    ("futex: another process wakes this one", futex_between_processes),
    ("futex: the wait has an end", futex_wait_ends),
];

const STACK: usize = 64 << 10;

fn own_id() -> u64 {
    system::thread_id().unwrap_or(0)
}

fn threads_share() -> Outcome {
    const THREADS: usize = 4;
    const ROUNDS: u32 = 2000;
    static COUNTER: Lock<u32> = Lock::new(0);
    static OWN: [AtomicU64; THREADS] = [const { AtomicU64::new(0) }; THREADS];
    let work = |index: usize| {
        thread::set_own_memory(&OWN[index]);
        // SAFETY: `fs` points to this thread's place.
        unsafe { asm!("mov fs:[0], {}", in(reg) own_id(), options(nostack, preserves_flags)) };
        (0..ROUNDS).for_each(|_| COUNTER.with(|counter| *counter += 1));
    };
    let threads: Vec<_> = (0..THREADS).map(|index| thread::spawn(STACK, move || work(index))).collect();
    for (index, id) in threads.into_iter().enumerate() {
        let id = expect(id, "thread")?;
        check(thread::join(id), "join failed")?;
        check(OWN[index].load(Relaxed) == id.into(), "a thread wrote to the memory of another")?;
    }
    check(COUNTER.with(|counter| *counter) == THREADS as u32 * ROUNDS, "the lock let two threads in")
}

fn lock_survives_its_owner() -> Outcome {
    static WORD: AtomicU32 = AtomicU32::new(0);
    static HELD: HeldLocks = HeldLocks::new();
    let id = thread::spawn(STACK, || {
        HELD.hold(&WORD);
        WORD.store(own_id() as u32, Release);
    });
    let id = expect(id, "thread")?;
    while WORD.load(Acquire) == 0 {
        sleep_ms(5);
    }
    while let owner = WORD.load(Acquire)
        && owner & OWNER_DIED == 0
    {
        check(owner == id, "somebody else has the lock")?;
        wait_on(&WORD, owner, 5000);
    }
    check(thread::join(id), "join failed")
}

fn futex_between_processes() -> Outcome {
    let shared = expect(Mapping::shared(b"featuretest", 4096), "shared memory")?;
    let word = shared.word();
    word.store(1, Release);
    match expect(fork(), "child")? {
        Fork::Child => {
            let shared = Mapping::shared(b"featuretest", 4096);
            for _ in 0..200 {
                sleep_ms(10);
                if shared.as_ref().is_some_and(|shared| wake(shared.word(), 1) > 0) {
                    program::exit(0);
                }
            }
            program::exit(1)
        }
        Fork::Parent { child } => {
            let is_woken = wait_on(word, 1, 5000);
            system::remove_shared_memory(system::Name(b"featuretest"));
            check(is_woken, "nobody woke it")?;
            check(wait_for(child) == Some(0), "the child found nobody to wake")
        }
    }
}

fn futex_wait_ends() -> Outcome {
    static WORD: AtomicU32 = AtomicU32::new(0);
    let wait = |ms| {
        let start = uptime_ms();
        (wait_on(&WORD, 0, ms), uptime_ms() - start)
    };
    let (is_woken, ms) = wait(200);
    check(!is_woken && (150..2000).contains(&ms), "it did not end after its time")?;
    let waker = thread::spawn(STACK, || {
        sleep_ms(150);
        wake(&WORD, 1);
    });
    let (is_woken, ms) = wait(5000);
    check(is_woken && ms < 2000, "the thread did not wake it")?;
    check(thread::join(expect(waker, "thread")?), "the thread does not end")
}
