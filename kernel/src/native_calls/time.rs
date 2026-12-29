use desktop::system::Date;

use super::{Arguments, calls};
use crate::desktop::local_date;
use crate::lock::with_interrupts;
use crate::memory::time_page;
use crate::processes::end_if_killed;
use crate::task;
use crate::timer::{self, clock_chip, hpet};

const REAL_TIME: i32 = 0;
const MS_PER_SECOND: u64 = 1000;
const NS_PER_MS: u64 = 1_000_000;

/// The clock ticks every 10 ms, and the tick that is under way does not count.
fn sleep(ms: u64) {
    end_if_killed();
    with_interrupts(|| task::sleep_ms((ms / timer::TICK_MS + 1) * timer::TICK_MS));
}

fn sleep_or_give_way(ms: u64) {
    if ms > 0 { sleep(ms) } else { task::give_way() }
}

fn ms_of(seconds: u64, ns: u64) -> u64 {
    seconds.wrapping_mul(MS_PER_SECOND).wrapping_add(ns / NS_PER_MS)
}

fn sleep_by_clock(a: &Arguments) {
    const UNTIL: i32 = 1;
    let asked = ms_of(a.word(2), a.word(3));
    let now = || if a.int(0) == REAL_TIME { u64::from(clock_chip::seconds()) * MS_PER_SECOND } else { timer::ms() };
    sleep_or_give_way(if a.int(1) & UNTIL != 0 { asked.saturating_sub(now()) } else { asked });
}

fn print_time(a: &Arguments) -> Option<usize> {
    const LEN: usize = 21;
    if a.word(2) < LEN as u64 {
        return Some(0);
    }
    let Date { year, month, day, hour, minute, second } = local_date();
    a.print(1, LEN, |out| writeln!(out, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"))
}

fn set_clock(a: &Arguments) -> Option<()> {
    (a.int(0) == REAL_TIME).then_some(())?;
    time_page::vdso_set_realtime(a.word(1));
    time_page::tick(timer::ticks());
    Some(())
}

fn precise_clock(question: i32) -> u64 {
    match question {
        1 => hpet::hpet_hz(),
        2 => hpet::hpet_counter(),
        3 => hpet::hpet_present() as u64,
        _ => hpet::hpet_ns(),
    }
}

calls! {
    SYS_time STDIO |a| => print_time(a)?;
    SYS_uptime_ms STDIO |_a| => timer::ms();
    SYS_sleep STDIO |a| => sleep(a.word(0));
    SYS_nanosleep NOTHING |a| => if a.has(0) || a.has(1) { sleep(ms_of(a.word(0), a.word(1))) } else { task::give_way() };
    SYS_clock_nanosleep NOTHING |a| => sleep_by_clock(a);
    SYS_clock_getres NOTHING |_a| => timer::TICK_MS * NS_PER_MS;
    SYS_clock_settime STDIO |a| => set_clock(a)?;
    SYS_hpet STDIO |a| => precise_clock(a.int(0));
}
