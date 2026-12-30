use core::sync::atomic::AtomicI32;

use super::queue::{QUEUE, is_on_a_cpu, remove, ring};
use super::sleep::{wake, wake_when_off};
use super::*;
use crate::cpu::{local_apic, time_stamp};
use crate::log;
use crate::processes::stops;

const fn must_stop_by_itself(task: &Task) -> bool {
    task.locks > 0 || task.state == RUNNING || task.in_kernel > 0 && task.state != BLOCKED
}

/// A task that holds a lock would keep it forever, and one that runs on another CPU can take one at any time. Both are
/// only asked to stop, and do so on their way out of the kernel or at the next tick.
///
/// # Safety
/// `task` is null or allocated.
pub unsafe fn stop(task: *mut Task) {
    let running = current();
    // SAFETY: passed on to the caller.
    let Some(task) = unsafe { task.as_mut() }.filter(|task| !core::ptr::eq(*task, running)) else { return };
    let queue = QUEUE.lock();
    if task.state == DEAD || task.state == STOPPED {
        return;
    }
    task.wake_at = 0;
    if must_stop_by_itself(task) {
        task.stop_pending = 1;
        drop(queue);
        // SAFETY: as above.
        return unsafe { wake(task) };
    }
    task.state = STOPPED;
    task.wake_pending = 0;
}

/// It goes on after `resume`. As with `stop`, a task that may hold something that others need pauses by itself.
///
/// # Safety
/// `task` is null or allocated.
pub unsafe fn pause(task: *mut Task) {
    // SAFETY: passed on to the caller.
    let Some(task) = (unsafe { task.as_mut() }) else { return };
    let _queue = QUEUE.lock();
    if task.state == DEAD || task.state == STOPPED {
        return;
    }
    if must_stop_by_itself(task) {
        task.pause_pending = 1;
    } else {
        task.wake_at = 0;
        task.state = STOPPED;
    }
}

fn stop_if_asked() {
    let must_stop = with_current(false, |task| {
        task.in_kernel == 0 && task.locks == 0 && core::mem::take(&mut task.stop_pending) != 0
    });
    if must_stop {
        switch::exit();
    }
}

/// The timer asks, too, because a task can leave the kernel while another CPU sets the mark.
pub fn stop_or_pause_if_asked() {
    stop_if_asked();
    pause_if_asked();
}

fn pause_if_asked() {
    if with_current(true, |task| task.pause_pending == 0 || task.in_kernel != 0 || task.locks != 0) {
        return;
    }
    stops::this_task_rests(false);
    let _interrupts = NoInterrupts::new();
    let must_pause = {
        let _queue = QUEUE.lock();
        with_current(false, |task| {
            let must_pause = task.in_kernel == 0 && task.locks == 0 && core::mem::take(&mut task.pause_pending) != 0;
            if must_pause {
                task.state = STOPPED;
            }
            must_pause
        })
    };
    if must_pause {
        // SAFETY: interrupts are off, and the lock is free again.
        unsafe { switch::switch(0) };
    }
}

/// A program that is stopped just before it sleeps would tell nobody until the end of its sleep.
pub fn pause_instead_of_sleeping() -> bool {
    if with_current(true, |task| task.pause_pending == 0 || task.locks != 0) {
        return false;
    }
    stops::this_task_rests(true);
    let _interrupts = NoInterrupts::new();
    let must_pause = {
        let _queue = QUEUE.lock();
        with_current(false, |task| {
            let must_pause = core::mem::take(&mut task.pause_pending) != 0;
            if must_pause {
                task.state = STOPPED;
            }
            must_pause
        })
    };
    if must_pause {
        // SAFETY: as in `pause_if_asked`.
        unsafe { switch::switch(0) };
    }
    must_pause
}

pub fn resume(task: &mut Task) {
    {
        let queue = QUEUE.lock();
        task.pause_pending = 0;
        if task.state != STOPPED {
            return;
        }
        if is_on_a_cpu(task) {
            task.state = BLOCKED;
            wake_when_off(task);
        } else {
            queue.make_ready(task);
        }
    }
    local_apic::poke_an_idle_cpu(|_| true);
}

/// Returns the time, because reading the clock is a good part of a short call.
pub fn enter_kernel() -> u64 {
    let now = time_stamp();
    with_current((), |task| {
        if task.in_kernel == 0 {
            task.kernel_since = task.cycles_used_at(now);
        }
        task.in_kernel += 1;
    });
    now
}

pub fn leave_kernel() {
    with_current((), |task| {
        if task.in_kernel == 1 {
            let spent = task.cycles_used().saturating_sub(task.kernel_since);
            task.kernel_cycles += spent;
            this_cpu().kernel_cycles.fetch_add(spent, Relaxed);
        }
        task.in_kernel = (task.in_kernel - 1).max(0);
    });
    stop_or_pause_if_asked();
}

/// # Safety
/// `task` is null or allocated.
pub unsafe fn is_off_its_stack(task: *mut Task) -> bool {
    // SAFETY: passed on to the caller. Other CPUs set the flag while this reads it.
    task.is_null() || unsafe { AtomicI32::from_ptr(&raw mut (*task).off_cpu) }.load(Acquire) != 0 || {
        let _queue = QUEUE.lock();
        !is_on_a_cpu(task)
    }
}

/// It has ended, or was stopped while it waited and will never run again.
///
/// # Safety
/// `task` is allocated.
pub unsafe fn is_gone(task: *mut Task) -> bool {
    // SAFETY: passed on to the caller.
    unsafe { has_ended(task) || (*task).state == STOPPED && is_off_its_stack(task) }
}

/// # Safety
/// The task `is_gone`, and nobody can find it any more to let it go on.
pub unsafe fn free_gone(task: *mut Task) {
    // SAFETY: passed on to the caller. A stopped task is still on the ring.
    unsafe {
        {
            let _queue = QUEUE.lock();
            if (*task).state == STOPPED {
                (*task).state = DEAD;
                remove(task);
            }
        }
        new::free(task);
    }
}

/// # Safety
/// `task` is allocated.
pub unsafe fn report(task: *mut Task) {
    let (on_ring, is_running) = {
        let _queue = QUEUE.lock();
        // SAFETY: the running task is on the ring.
        let on_ring = unsafe { ring(current()) }.any(|other| other == task);
        (on_ring, CPUS.iter().any(|cpu| cpu.current.load(Relaxed) == task))
    };
    // SAFETY: passed on to the caller.
    let task = unsafe { &*task };
    log!(
        "[sched]   tid {} state={} in_ring={} on_cpu={} affinity={:x} online={:x} eligible_anywhere={} pin={} \
         wake_pending={} off_cpu={}",
        task.id,
        task.state,
        u8::from(on_ring),
        u8::from(is_running),
        task.affinity,
        online(),
        u8::from(task.affinity & online() != 0),
        task.pin_core,
        task.wake_pending,
        task.off_cpu
    );
}
