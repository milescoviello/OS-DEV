use super::calls;
use crate::signals::{self, groups, send, settings, timers};

calls! {
    SYS_signal STDIO |a| => settings::signal_set(a.int(0), a.word(1), a.word(2));
    SYS_sigaction STDIO |a| => settings::sigaction(a.int(0), a.word(1), a.word(2), a.word(3) as u32);
    SYS_sigprocmask NOTHING |a| => settings::change_mask(a.int(0), a.word(1));
    SYS_sigpending NOTHING |_a| => settings::all_pending();
    SYS_sigaltstack STDIO |a| => settings::sigaltstack(a.word(0), a.word(1));
    SYS_sigqueue STDIO |a| => send::sigqueue(a.int(0), a.int(1), a.word(2));
    SYS_signalfd NOTHING |a| => send::signalfd(a.word(0) as u32);
    SYS_raise STDIO |a| => signals::raise_own(a.process?, a.int(0));
    SYS_sigreturn NOTHING |a| => { signals::leave_handler(a.registers); a.registers.rax };
    SYS_sigsuspend NOTHING waits |a| => signals::wait_with_mask(a.registers, u64::from(a.word(0) as u32));
    SYS_pause NOTHING waits |a| => signals::wait_for_one(a.registers);
    SYS_setpgid PROC |a| => groups::setpgid(a.int(0), a.int(1));
    SYS_getpgid PROC |a| => groups::getpgid(a.int(0));
    SYS_getsid PROC |a| => groups::getsid(a.int(0));
    SYS_setsid PROC |_a| => groups::setsid();
    SYS_tcsetpgrp PROC |a| => groups::tcsetpgrp(a.int(0));
    SYS_tcgetpgrp PROC |_a| => groups::tcgetpgrp();
    SYS_killpg PROC |a| => groups::killpg(a.int(0), a.int(1));
    SYS_timer_create STDIO |a| => timers::timer_create(a.int(1), a.word(2));
    SYS_timer_settime STDIO |a| => timers::timer_settime(a.int(0), a.int(1) & 1, a.word(2), a.word(3));
    SYS_timer_gettime STDIO |a| => timers::timer_gettime(a.int(0));
    SYS_timer_delete STDIO |a| => timers::timer_delete(a.int(0));
    SYS_alarm STDIO |a| => timers::set_own_alarm(a.word(0));
    SYS_setitimer STDIO |a| => timers::setitimer(a.word(0), a.word(1));
    SYS_getitimer STDIO |a| => { let [left, every] = timers::ticks_and_interval_of_alarm(); a.write_if_wanted(0, left)?; a.write_if_wanted(1, every)? };
}
