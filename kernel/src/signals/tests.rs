use super::*;
use crate::processes::tests::{end, start};

#[test]
fn queued_values_come_in_the_order_they_were_sent() {
    let mut queue = Queue::EMPTY;
    let sent = |number, value| Sent { signal: Signal(number), code: -1, value, who: 0, for_thread: None };
    assert!((0..MOST_QUEUED as u64).all(|value| queue.push(sent(if value % 2 == 0 { 34 } else { 35 }, value))));
    assert!(!queue.push(sent(34, 99)), "a full queue refuses, so that the sender learns of it");
    for wanted in [0, 2, 4] {
        assert_eq!(queue.take(Signal(34), None).unwrap().value, wanted);
    }
    assert_eq!(queue.take(Signal(35), None).unwrap().value, 1);
}

#[test]
fn of_a_signal_that_is_not_counted_the_first_stays_for_each_receiver() {
    let mut queue = Queue::EMPTY;
    let sent = |value, for_thread| Sent { signal: Signal(10), code: 0, value, who: 0, for_thread };
    assert!(
        [sent(1, None), sent(2, None), sent(3, Some(7)), sent(4, Some(7))].into_iter().all(|sent| queue.push(sent))
    );
    let mut take = |for_thread| queue.take(Signal(10), for_thread).map(|sent| sent.value);
    assert_eq!([take(Some(7)), take(None), take(Some(7)), take(None)], [Some(3), Some(1), None, None]);
    assert!([sent(5, Some(7)), sent(6, None), sent(7, Some(8))].into_iter().all(|sent| queue.push(sent)));
    queue.forget_thread(7);
    assert_eq!(queue.sent[..queue.len].iter().map(|sent| sent.value).collect::<alloc::vec::Vec<_>>(), [6, 7]);
}

#[test]
fn numbers_that_are_no_signals_are_refused() {
    assert_eq!([0, -1, 65, 300].map(Signal::new), [None; 4]);
    assert_eq!(Signal::all().map(Signal::bit).fold(0, |all, bit| all | bit), u64::MAX);
}

#[test]
fn programs_of_linux_end_with_more_signals() {
    let process = start(75);
    let count = || Signal::all().filter(|signal| signal.ends(process)).count();
    assert_eq!(count(), 16);
    process.follow_linux();
    assert_eq!(count(), 64 - 8);
    end(process);
}
