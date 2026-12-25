extern crate std;

use std::string::String;
use std::vec::Vec;

use super::*;
use crate::roots::MOZILLA;
use crypto::der::{Reader, SEQUENCE};

const CHAINS: &[u8] = include_bytes!("../../../../tests/recorded/tls/chains.bin");
const ROOT: &[u8] = include_bytes!("../../../../tests/recorded/tls/root.der");
const HOST: &[u8] = b"site.test";
const NOW: DateTime = DateTime { year: 2026, month: 12, day: 25, hour: 12, minute: 0, second: 0 };

fn certificates(der: &[u8]) -> Vec<Certificate<'_>> {
    let mut rest = Reader(der);
    core::iter::from_fn(|| {
        let start = rest.0;
        rest.value(SEQUENCE, 4)?;
        Some(Certificate::parse(&start[..start.len() - rest.0.len()]).expect("a certificate"))
    })
    .collect()
}

fn chains() -> impl Iterator<Item = (String, Vec<Certificate<'static>>)> {
    let mut rest = Reader(CHAINS);
    core::iter::from_fn(move || {
        let len = rest.byte()?;
        let name = String::from_utf8(rest.take(len.into())?.to_vec()).expect("a name");
        let [high, low] = *rest.take(2)?.first_chunk()?;
        Some((name, certificates(rest.take(u16::from_be_bytes([high, low]).into())?)))
    })
}

#[test]
fn a_chain_is_good_only_when_every_part_of_it_is() {
    let problems = [
        ("other-host", Problem::OtherHost),
        ("old", Problem::OutOfDate),
        ("not-allowed", Problem::NotAllowed),
        ("unknown", Problem::UnknownRoot),
    ];
    let mut count = 0;
    for (name, chain) in chains() {
        let expected = problems.iter().find(|(start, _)| name.starts_with(start)).map(|(_, problem)| *problem);
        assert_eq!(check(&chain, HOST, Some(&NOW), ROOT).err(), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 24);
}

#[test]
fn an_address_is_not_a_name() {
    let (_, chain) = chains().find(|(name, _)| name == "other-host-address").expect("the case");
    assert!(check(&chain, b"192.0.2.7", Some(&NOW), ROOT).is_ok());
    assert_eq!(check(&chain, b"192.0.2.8", Some(&NOW), ROOT).err(), Some(Problem::OtherHost));
}

#[test]
fn a_good_chain_needs_its_own_root() {
    let good: Vec<_> = chains().filter(|(name, _)| name == "good").collect();
    assert_eq!(check(&good[0].1, HOST, Some(&NOW), MOZILLA).err(), Some(Problem::UnknownRoot));
    assert_eq!(check(&[], HOST, Some(&NOW), ROOT).err(), Some(Problem::NoCertificate));
}

#[test]
fn without_a_clock_no_date_counts() {
    for (name, chain) in chains().filter(|(name, _)| name.starts_with("old")) {
        assert!(check(&chain, HOST, None, ROOT).is_ok(), "{name}");
    }
}

#[test]
fn the_built_in_list_is_whole() {
    let list: Vec<_> = roots(MOZILLA).collect();
    assert!(list.len() > 100);
    let names = |root: &Root| {
        String::from_utf8_lossy(crate::certificate::common_name(root.subject).unwrap_or_default()).into_owned()
    };
    for name in ["ISRG Root X1", "DigiCert Global Root G2", "GTS Root R4", "GlobalSign"] {
        assert!(list.iter().any(|root| names(root) == name), "{name}");
    }
}
