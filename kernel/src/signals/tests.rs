use super::*;
use crate::processes::tests::{end, start};

#[test]
fn queued_values_come_in_the_order_they_were_sent() {
    let mut queue = Queue::EMPTY;
    let sent = |number, value| Sent { signal: Signal(number), code: -1, value, who: 0 };
    assert!((0..MOST_QUEUED as u64).all(|value| queue.push(sent(if value % 2 == 0 { 34 } else { 35 }, value))));
    assert!(!queue.push(sent(34, 99)), "a full queue refuses, so that the sender learns of it");
    for wanted in [0, 2, 4] {
        let index = queue.find(Signal(34)).unwrap();
        assert_eq!(queue.sent[index].value, wanted);
        queue.remove(index);
    }
    assert_eq!(queue.sent[queue.find(Signal(35)).unwrap()].value, 1);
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
