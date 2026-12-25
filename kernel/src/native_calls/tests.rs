use super::processes::split_words;
use super::*;

/// The shell and every program on a disk were built with these numbers.
#[test]
fn every_number_has_its_call() {
    const NOT_USED_ANY_MORE: usize = 31;
    let numbers: Vec<_> = TABLE.iter().flatten().map(|call| call.number).collect();
    let expected: Vec<_> = (1..=348).filter(|&number| number != NOT_USED_ANY_MORE).collect();
    assert_eq!(numbers, expected);
    assert_eq!([name(1), name(2), name(9999)], ["write", "exit", "?"]);
}

#[test]
fn words_are_split_where_the_shell_did_not_protect_them() {
    assert_eq!(
        split_words(b"  -p Reply\xA0with\xA0one  word "),
        [b"-p".to_vec(), b"Reply with one".to_vec(), b"word".to_vec()]
    );
    assert!(split_words(b"").is_empty());
    assert_eq!(split_words(&b"a ".repeat(40)).len(), 16);
}
