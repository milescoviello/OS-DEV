use super::InodeNumber;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Directory,
    Symlink,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Child {
    pub number: InodeNumber,
    pub kind: Kind,
}

#[derive(Clone, Copy)]
pub struct NameIn<'a> {
    pub volume: u32,
    pub directory: InodeNumber,
    pub name: &'a [u8],
}

/// Where a driver keeps what it found, because every path leads through the same few directories.
pub trait KnownNames: Sync {
    fn get(&self, name: NameIn) -> Option<Option<Child>>;
    /// A change can come between the look at the disk and this, so `is_true` is asked while nobody can forget the name.
    fn keep(&self, name: NameIn, child: Option<Child>, is_true: &dyn Fn() -> bool);
    fn forget(&self, name: NameIn);
}

pub(super) struct Nothing;

impl KnownNames for Nothing {
    fn get(&self, _: NameIn) -> Option<Option<Child>> {
        None
    }

    fn keep(&self, _: NameIn, _: Option<Child>, _: &dyn Fn() -> bool) {}

    fn forget(&self, _: NameIn) {}
}
