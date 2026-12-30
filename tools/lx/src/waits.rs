use std::ffi::{c_int, c_long};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::ptr::null;
use std::time::Duration;

use crate::linux::{EINVAL, last_error, result};

pub const ETIMEDOUT: i32 = 110;

unsafe extern "C" {
    pub fn syscall(number: c_long, ...) -> c_long;
    #[link_name = "poll"]
    fn ask_poll(wanted: *mut Wanted, count: usize, ms: c_int) -> c_int;
    fn epoll_create1(flags: c_int) -> c_int;
    fn epoll_ctl(watch: c_int, command: c_int, file: c_int, event: *mut Event) -> c_int;
    fn epoll_pwait(watch: c_int, events: *mut Event, most: c_int, ms: c_int, mask: *const [u64; 16]) -> c_int;
    fn ppoll(wanted: *mut Wanted, count: usize, time: *const Time, mask: *const [u64; 16]) -> c_int;
    fn nanosleep(time: *const Time, left: *mut Time) -> c_int;
    fn eventfd(start: u32, flags: c_int) -> c_int;
    pub fn clock_gettime(clock: c_int, time: *mut Time) -> c_int;
    fn clock_getres(clock: c_int, time: *mut Time) -> c_int;
    fn clock_nanosleep(clock: c_int, flags: c_int, time: *const Time, left: *mut Time) -> c_int;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Time {
    seconds: i64,
    nanoseconds: i64,
}

impl From<Duration> for Time {
    fn from(time: Duration) -> Self {
        Self { seconds: time.as_secs() as i64, nanoseconds: time.subsec_nanos().into() }
    }
}

impl From<Time> for Duration {
    fn from(time: Time) -> Self {
        Self::new(time.seconds as u64, time.nanoseconds as u32)
    }
}

pub const REAL_TIME: i32 = 0;
pub const MONOTONIC: i32 = 1;

pub fn now(clock: i32) -> Duration {
    let mut time = Time::default();
    // SAFETY: the kernel writes one time.
    result(unsafe { clock_gettime(clock, &mut time) }).expect("clock_gettime");
    time.into()
}

pub fn step_of_clock(clock: i32) -> Duration {
    let mut time = Time::default();
    // SAFETY: as above.
    result(unsafe { clock_getres(clock, &mut time) }).expect("clock_getres");
    time.into()
}

pub fn sleep_until(clock: i32, time: Duration) -> Result<(), i32> {
    const ABSOLUTE: c_int = 1;
    // SAFETY: the kernel only reads the time.
    match unsafe { clock_nanosleep(clock, ABSOLUTE, &time.into(), std::ptr::null_mut()) } {
        0 => Ok(()),
        error => Err(error),
    }
}

const FUTEX: c_long = 202;
const PRIVATE: c_int = 128;

fn answer(answer: c_long) -> Result<i32, i32> {
    if answer < 0 { Err(last_error()) } else { Ok(answer as i32) }
}

fn futex(place: usize, command: c_int, value: u32, time: Option<Duration>) -> Result<i32, i32> {
    const EVERY_WAITER: u32 = u32::MAX;
    let time = time.map(Time::from);
    let time = time.as_ref().map_or(null(), std::ptr::from_ref);
    // SAFETY: the callers give a place inside memory of the probe, and the kernel only reads there.
    answer(unsafe { syscall(FUTEX, place, command | PRIVATE, value, time, 0_usize, EVERY_WAITER) })
}

pub fn futex_wait(place: usize, value: u32, longest: Option<Duration>) -> Result<i32, i32> {
    futex(place, 0, value, longest)
}

pub fn futex_wait_until(place: usize, value: u32, time: Duration, is_real_time: bool) -> Result<i32, i32> {
    const WAIT_BITS: c_int = 9;
    const OF_REAL_TIME: c_int = 256;
    futex(place, WAIT_BITS | if is_real_time { OF_REAL_TIME } else { 0 }, value, Some(time))
}

pub fn futex_lock(place: usize, end: Option<Duration>) -> Result<i32, i32> {
    const LOCK: c_int = 6;
    futex(place, LOCK, 0, end)
}

pub fn futex_try_lock(place: usize) -> Result<i32, i32> {
    const TRY_LOCK: c_int = 8;
    futex(place, TRY_LOCK, 0, None)
}

pub fn futex_unlock(place: usize) -> Result<i32, i32> {
    const UNLOCK: c_int = 7;
    futex(place, UNLOCK, 0, None)
}

pub fn futex_wake(place: usize, most: u32) -> Result<i32, i32> {
    futex(place, 1, most, None)
}

pub fn futex_of_two(places: [usize; 2], command: c_int, counts: [u32; 2], code: u32) -> Result<i32, i32> {
    let [first, second] = places;
    // SAFETY: as in `futex`, and the kernel also changes the second word, which is atomic for the probes.
    answer(unsafe { syscall(FUTEX, first, command | PRIVATE, counts[0], counts[1] as usize, second, code) })
}

pub fn futex_wait_bits(place: usize, value: u32, bits: u32) -> Result<i32, i32> {
    // SAFETY: as in `futex`.
    answer(unsafe { syscall(FUTEX, place, 9 | PRIVATE, value, null::<Time>(), 0_usize, bits) })
}

pub fn futex_wake_bits(place: usize, most: u32, bits: u32) -> Result<i32, i32> {
    // SAFETY: as in `futex`.
    answer(unsafe { syscall(FUTEX, place, 10 | PRIVATE, most, null::<Time>(), 0_usize, bits) })
}

pub fn futex_wait_any(words: &[(usize, u32)], end: Option<Duration>) -> Result<i32, i32> {
    const FUTEX_WAITV: c_long = 449;
    const OF_32_BITS: u64 = 2;
    let words: Vec<[u64; 3]> =
        words.iter().map(|&(place, value)| [value.into(), place as u64, OF_32_BITS | PRIVATE as u64]).collect();
    let end = end.map(Time::from);
    let end = end.as_ref().map_or(null(), std::ptr::from_ref);
    // SAFETY: the kernel reads as many words as there are, and the time.
    answer(unsafe { syscall(FUTEX_WAITV, words.as_ptr(), words.len(), 0, end, MONOTONIC) })
}

pub const POLL_IN: u32 = 1;
pub const POLL_OUT: u32 = 4;
pub const EDGE: u32 = 1 << 31;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Wanted {
    pub file: RawFd,
    pub wanted: i16,
    pub found: i16,
}

pub fn poll(wanted: &mut [Wanted], ms: Option<i32>) -> Result<i32, i32> {
    // SAFETY: the kernel writes only `found` of each.
    result(unsafe { ask_poll(wanted.as_mut_ptr(), wanted.len(), ms.unwrap_or(-1)) })
}

fn whole_mask(signals: u64) -> [u64; 16] {
    std::array::from_fn(|at| if at == 0 { signals } else { 0 })
}

pub fn poll_with_mask(wanted: &mut [Wanted], longest: Duration, mask: u64) -> Result<i32, i32> {
    // SAFETY: as for `poll`, and the mask is a whole one.
    result(unsafe { ppoll(wanted.as_mut_ptr(), wanted.len(), &longest.into(), &whole_mask(mask)) })
}

pub fn state_of(file: RawFd, wanted: u32, ms: i32) -> u32 {
    let mut files = [Wanted { file, wanted: wanted as i16, found: 0 }];
    poll(&mut files, Some(ms)).expect("poll");
    files[0].found as u16 as u32
}

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct Event {
    events: u32,
    mark: u64,
}

pub struct Watch(OwnedFd);

impl Watch {
    pub fn new() -> Result<Self, i32> {
        // SAFETY: nobody else owns the new descriptor.
        unsafe { result(epoll_create1(0)).map(|file| Self(OwnedFd::from_raw_fd(file))) }
    }

    pub fn file(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    fn change(&self, command: c_int, file: RawFd, events: u32, mark: u64) -> Result<i32, i32> {
        // SAFETY: the kernel only reads the event.
        result(unsafe { epoll_ctl(self.0.as_raw_fd(), command, file, &mut Event { events, mark }) })
    }

    pub fn add(&self, file: RawFd, events: u32, mark: u64) -> Result<i32, i32> {
        self.change(1, file, events, mark)
    }

    pub fn remove(&self, file: RawFd) -> Result<i32, i32> {
        self.change(2, file, 0, 0)
    }

    pub fn try_wait(&self, ms: Option<i32>, mask: Option<u64>) -> Result<Vec<(u32, u64)>, i32> {
        let mut events = [Event::default(); 16];
        let mask = mask.map(whole_mask);
        let mask = mask.as_ref().map_or(null(), std::ptr::from_ref);
        // SAFETY: the kernel writes at most as many events as fit.
        let count = unsafe { epoll_pwait(self.0.as_raw_fd(), events.as_mut_ptr(), 16, ms.unwrap_or(-1), mask) };
        let count = result(count)? as usize;
        Ok(events[..count].iter().map(|event| (event.events, event.mark)).collect())
    }

    pub fn wait(&self, ms: Option<i32>) -> Vec<(u32, u64)> {
        self.try_wait(ms, None).expect("epoll_wait")
    }
}

pub fn event_file(start: u32) -> Result<OwnedFd, i32> {
    const NOT_BLOCKING: c_int = 0;
    // SAFETY: nobody else owns the new descriptor.
    unsafe { result(eventfd(start, NOT_BLOCKING)).map(|file| OwnedFd::from_raw_fd(file)) }
}

pub fn thread_id() -> i32 {
    const GETTID: c_long = 186;
    // SAFETY: always sound.
    unsafe { syscall(GETTID) as i32 }
}

pub fn signal_thread(thread: i32, signal: i32) -> Result<i32, i32> {
    const TGKILL: c_long = 234;
    let process = i32::try_from(std::process::id()).map_err(|_| EINVAL)?;
    // SAFETY: the probe has a handler for the signals it sends to itself.
    answer(unsafe { syscall(TGKILL, process, thread, signal) })
}

pub fn signal_any_thread(thread: i32, signal: i32) -> Result<i32, i32> {
    const TKILL: c_long = 200;
    // SAFETY: as above.
    answer(unsafe { syscall(TKILL, thread, signal) })
}

pub fn compare_files(one: RawFd, other: RawFd) -> Result<i32, i32> {
    const KCMP: c_long = 312;
    const FILES: c_int = 0;
    let process = std::process::id();
    // SAFETY: always sound.
    answer(unsafe { syscall(KCMP, process, process, FILES, one as usize, other as usize) })
}

pub fn sleep_once(time: Duration) -> Option<Duration> {
    let mut left = Time::default();
    // SAFETY: the kernel reads one time and writes the other.
    let is_cut_short = unsafe { nanosleep(&time.into(), &mut left) } < 0;
    is_cut_short.then(|| left.into())
}

pub fn raw_call(number: c_long, [a, b, c, d]: [usize; 4]) -> Result<i32, i32> {
    raw_call_of_five(number, [a, b, c, d, 0])
}

pub fn raw_call_of_five(number: c_long, [a, b, c, d, e]: [usize; 5]) -> Result<i32, i32> {
    // SAFETY: the callers pass memory that no variable of the probe lives in.
    answer(unsafe { syscall(number, a, b, c, d, e) })
}
