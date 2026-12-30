use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use net::clock::{MESSAGE, PORT, read_answer, write_query};

use super::{datagrams, names, random_number};
use crate::log;
use crate::once::Once;
use crate::task::{self, new::Plan};
use crate::timer::{clock_chip, counter};

const SERVERS: [&[u8]; 2] = [b"time.cloudflare.com", b"pool.ntp.org"];
const NS_PER_SECOND: i64 = 1_000_000_000;

static IS_LEFT_TO_PROGRAMS: AtomicBool = AtomicBool::new(false);

/// Two that correct the clock would undo each other's work.
pub fn leave_to_programs() {
    IS_LEFT_TO_PROGRAMS.store(true, Relaxed);
}

/// How far the server's clock is ahead. The answer is taken to be on its way as long as the question.
fn ask(name: &[u8]) -> Option<i64> {
    const EACH_MS: u64 = 1000;
    let stamp = u64::from(random_number()) << 32 | u64::from(random_number());
    let query: [u8; MESSAGE] = write_query(stamp);
    let server = names::find(name)?;
    let before = clock_chip::ns();
    let time = datagrams::ask(server, PORT, &query, 1, EACH_MS, |message| read_answer(message, stamp))?;
    let middle = before + clock_chip::ns().saturating_sub(before) / 2;
    Some(time.cast_signed() - middle.cast_signed())
}

fn ask_all() -> Option<i64> {
    const TRIES: usize = 2;
    SERVERS.iter().find_map(|name| (0..TRIES).find_map(|_| ask(name)))
}

fn correct(ahead: i64) {
    const LARGEST_SLOWLY: i64 = NS_PER_SECOND / 10;
    const WORTH_A_LINE: i64 = 2 * NS_PER_SECOND;
    if ahead.abs() <= LARGEST_SLOWLY && counter::go_ahead_slowly(ahead).is_some() {
        return;
    }
    clock_chip::set_ns(clock_chip::ns().saturating_add_signed(ahead));
    if ahead.abs() > WORTH_A_LINE {
        log!("[clock] set by the network, {} s off before", ahead.abs() / NS_PER_SECOND);
    }
}

/// The clock of a machine whose battery is empty starts years ago, and then no certificate is valid.
pub fn set() {
    static IS_KEPT: Once<bool> = Once::new();
    match ask_all() {
        Some(ahead) => correct(ahead),
        None => log!("[clock] no time server answers"),
    }
    IS_KEPT.get(|| task::new::spawn(keep, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }));
}

pub fn set_now() -> Option<()> {
    ask_all().map(correct)
}

const STACK_SIZE: u64 = 64 << 10;

fn keep() {
    const EVERY_MS: u64 = 3_600_000;
    loop {
        task::sleep_ms(EVERY_MS);
        if IS_LEFT_TO_PROGRAMS.load(Relaxed) {
            return;
        }
        if let Some(ahead) = ask_all() {
            correct(ahead);
        }
    }
}
