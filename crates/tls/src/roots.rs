use crypto::der::{Reader, SEQUENCE};

use crate::certificate::PublicKey;

/// Made by `tools/update-roots.py` from Mozilla's list in NSS 3.131.1 of 2026-08-16.
pub static MOZILLA: &[u8] = include_bytes!("roots.der");

pub(crate) struct Root<'a> {
    pub(crate) subject: &'a [u8],
    pub(crate) key: PublicKey<'a>,
}

pub(crate) fn roots(list: &[u8]) -> impl Iterator<Item = Root<'_>> {
    let mut list = Reader(list);
    core::iter::from_fn(move || {
        let mut root = Reader(list.value(SEQUENCE, 4)?);
        let (subject, key) = (root.value(SEQUENCE, 4)?, root.value(SEQUENCE, 4)?);
        Some(Root { subject, key: PublicKey::parse(key)? })
    })
}
