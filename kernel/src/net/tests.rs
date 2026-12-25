use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;

use net::Address;
use net::tcp::Read;

use super::stream::Stream;
use super::{timer, with};

struct Counting;

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
    static HELD_IN_LAST_WAIT: Cell<Option<usize>> = const { Cell::new(None) };
}

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[global_allocator]
static COUNTING: Counting = Counting;

// SAFETY: passes everything on to the host's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = HELD.try_with(|held| held.set(held.get().wrapping_add(layout.size())));
        // SAFETY: passed on to the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, start: *mut u8, layout: Layout) {
        let _ = HELD.try_with(|held| held.set(held.get().wrapping_sub(layout.size())));
        // SAFETY: passed on to the caller.
        unsafe { System.dealloc(start, layout) }
    }
}

pub fn sleep_until_woken(most_ms: u64) {
    HELD_IN_LAST_WAIT.set(Some(HELD.get()));
    timer::pass(most_ms.div_ceil(10));
}

fn both_ends(port: u16) -> (Stream, Stream) {
    let here = Address([127, 0, 0, 1]);
    let client = with(|network, now| {
        let route = network.wire.route_inside(here).unwrap();
        network.ask_for_connection(route, port, now).unwrap()
    });
    (Stream::of(client), Stream::accept(port, 1000).unwrap())
}

/// The frames that the last look at the network leaves behind are not the task's.
fn assert_nothing_was_held_while_waiting() {
    const FRAMES: usize = 4096;
    let (held, now) = (HELD_IN_LAST_WAIT.take().expect("no wait"), HELD.get());
    assert!(held <= now + FRAMES, "a task that is stopped in this wait never frees {} bytes", held - now);
}

#[test]
fn a_task_that_waits_for_a_socket_holds_no_memory() {
    let _alone = ONE_AT_A_TIME.lock();
    let mut data = vec![1; 1 << 20];
    let (client, server) = both_ends(7);
    assert_eq!(client.read(&mut data, 50), Read::Nothing);
    assert_nothing_was_held_while_waiting();
    assert_eq!(server.write(&data), None);
    assert_nothing_was_held_while_waiting();
}

#[test]
fn what_one_end_writes_the_other_reads_until_the_end() {
    let _alone = ONE_AT_A_TIME.lock();
    let (client, server) = both_ends(8);
    assert_eq!(client.write(b"question"), Some(()));
    let mut room = [0; 100];
    assert_eq!(server.read(&mut room, 100), Read::Data(8));
    assert_eq!(&room[..8], b"question");
    client.close();
    assert_eq!(server.read(&mut room, 100), Read::End);
    server.close();
}
