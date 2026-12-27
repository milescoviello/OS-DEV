use alloc::vec::Vec;

use super::identity::Identity;

const WORD: u64 = 8;
const ALIGN: u64 = 16;

pub struct Facts<'a> {
    pub headers: u64,
    pub header_size: u16,
    pub header_count: u16,
    pub base: u64,
    pub entry: u64,
    pub random: [u8; 16],
    pub who: &'a Identity,
}

/// What a Linux program finds at the end of its stack: the words that say where everything is, and then the texts.
pub fn build(end: u64, arguments: &[&[u8]], variables: &[&[u8]], facts: &Facts) -> Option<Vec<u8>> {
    let texts = || variables.iter().chain(arguments);
    let texts_len = facts.random.len() + texts().map(|text| text.len() + 1).sum::<usize>();
    let texts_start = end.checked_sub(texts_len as u64)?;
    let mut at = texts_start + facts.random.len() as u64;
    let mut addresses = Vec::new();
    addresses.try_reserve_exact(arguments.len() + variables.len()).ok()?;
    addresses.extend(texts().map(|text| {
        let address = at;
        at += text.len() as u64 + 1;
        address
    }));
    let (variable_addresses, argument_addresses) = addresses.split_at(variables.len());

    let facts_for_linker = facts.words(texts_start, argument_addresses.first().copied().unwrap_or(0));
    let words_len = (1 + arguments.len() + 1 + variables.len() + 1 + facts_for_linker.len()) as u64 * WORD;
    let start = texts_start.checked_sub(words_len)? & !(ALIGN - 1);
    let mut stack = Vec::new();
    stack.try_reserve_exact((end - start) as usize).ok()?;
    let words = [arguments.len() as u64].into_iter();
    let words = words.chain(argument_addresses.iter().copied()).chain([0]);
    let words = words.chain(variable_addresses.iter().copied()).chain([0]).chain(facts_for_linker);
    words.for_each(|word| stack.extend_from_slice(&word.to_le_bytes()));
    stack.resize((texts_start - start) as usize, 0);
    stack.extend_from_slice(&facts.random);
    for text in texts() {
        stack.extend_from_slice(text);
        stack.push(0);
    }
    Some(stack)
}

impl Facts<'_> {
    fn words(&self, random: u64, name: u64) -> [u64; 34] {
        const TICKS_PER_SECOND: u64 = 100;
        let facts = [
            (3, self.headers),
            (4, self.header_size.into()),
            (5, self.header_count.into()),
            (7, self.base),
            (9, self.entry),
            (6, crate::memory::PAGE),
            (25, random),
            (16, 0),
            (17, TICKS_PER_SECOND),
            (11, self.who.user.real.into()),
            (12, self.who.user.effective.into()),
            (13, self.who.group.real.into()),
            (14, self.who.group.effective.into()),
            (23, self.who.has_gained().into()),
            (8, 0),
            (31, name),
            (0, 0),
        ];
        let mut words = [0; 34];
        words.as_chunks_mut().0.iter_mut().zip(facts).for_each(|(pair, (number, value))| *pair = [number, value]);
        words
    }
}
