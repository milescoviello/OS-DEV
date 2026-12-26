use super::*;

/// The shell and every program on a disk were built with these numbers.
#[test]
fn every_number_has_its_call() {
    const NOT_USED_ANY_MORE: usize = 31;
    let numbers: Vec<_> = TABLE.iter().flatten().map(|call| call.number).collect();
    let expected: Vec<_> = (1..=350).filter(|&number| number != NOT_USED_ANY_MORE).collect();
    assert_eq!(numbers, expected);
    assert_eq!([name(1), name(2), name(9999)], ["write", "exit", "?"]);
}
