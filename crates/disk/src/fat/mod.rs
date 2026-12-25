#[cfg(test)]
mod change_tests;
#[cfg(test)]
mod tests;
mod write;

pub use write::{Stamp, Writer};

use crate::{Disk, SECTOR, Sector, has_boot_signature, u16_at, u32_at};

const FIRST_CLUSTER: u32 = 2;
const END_OF_CHAIN: u32 = 0x0FFF_FFF8;
const NEXT_CLUSTER: u32 = 0x0FFF_FFFF;
const LINKS_PER_SECTOR: u32 = (SECTOR / LINK) as u32;
const LINK: usize = 4;
const MOST_SECTORS_PER_CLUSTER: u8 = 128;
const SECTORS_AT_ONCE: usize = 128;

const ENTRY: usize = 32;
const NAME: usize = 11;
const NO_MORE_ENTRIES: u8 = 0x00;
const DELETED: u8 = 0xE5;
const IS_LABEL_OR_LONG_NAME: u8 = 0x08;
const IS_DIRECTORY: u8 = 0x10;

type RawName = [u8; NAME];
const PARENT: RawName = *b"..         ";

#[derive(Clone, Copy)]
pub struct Entry([u8; ENTRY]);

impl Entry {
    pub fn is_directory(&self) -> bool {
        self.0[11] & IS_DIRECTORY != 0
    }

    pub fn size(&self) -> u32 {
        u32_at(&self.0, 28)
    }

    pub fn date_and_time(&self) -> (u16, u16) {
        (u16_at(&self.0, 24), u16_at(&self.0, 22))
    }

    pub fn first_cluster(&self) -> u32 {
        u32::from(u16_at(&self.0, 20)) << 16 | u32::from(u16_at(&self.0, 26))
    }

    pub fn name(&self) -> Name {
        let mut name = Name { bytes: [0; NAME + 1], len: 0 };
        let (base, extension) = self.0[..NAME].split_at(8);
        let until_space = |part: &'_ [u8]| part.iter().take_while(|&&byte| byte != b' ').count();
        name.add(&base[..until_space(base)]);
        if extension[0] != b' ' {
            name.add(b".");
            name.add(&extension[..until_space(extension)]);
        }
        name
    }
}

pub struct Name {
    bytes: [u8; NAME + 1],
    len: usize,
}

impl Name {
    fn add(&mut self, part: &[u8]) {
        self.bytes[self.len..self.len + part.len()].copy_from_slice(part);
        self.len += part.len();
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

fn raw_name(name: &[u8]) -> RawName {
    let mut raw = [b' '; NAME];
    let mut parts = name.splitn(2, |&byte| byte == b'.');
    for range in [0..8, 8..NAME] {
        let part = parts.next().unwrap_or_default();
        raw[range].iter_mut().zip(part).for_each(|(to, byte)| *to = byte.to_ascii_uppercase());
    }
    raw
}

#[derive(Clone, Copy)]
pub struct Found {
    pub first_cluster: u32,
    pub size: u32,
    pub is_directory: bool,
}

pub struct Volume<D> {
    disk: D,
    links: u64,
    data: u64,
    sectors_per_cluster: u32,
    root: u32,
    clusters: u32,
    most_links: u32,
    copies: u32,
    sectors_per_copy: u32,
    end: u64,
}

impl<D: Disk> Volume<D> {
    pub fn open(disk: D, start: u64) -> Option<Self> {
        let first = disk.sector(start).filter(has_boot_signature)?;
        let sectors_per_cluster = first[13];
        let (reserved, copies) = (u16_at(&first, 14), first[16]);
        let (sectors_per_copy, root) = (u32_at(&first, 36), u32_at(&first, 44));
        let is_fat32 = usize::from(u16_at(&first, 11)) == SECTOR
            && (1..=MOST_SECTORS_PER_CLUSTER).contains(&sectors_per_cluster)
            && sectors_per_copy != 0
            && copies != 0
            && root >= FIRST_CLUSTER;
        if !is_fat32 {
            return None;
        }
        let sectors = Some(u32::from(u16_at(&first, 19))).filter(|&few| few != 0).unwrap_or(u32_at(&first, 32));
        let before_data = u64::from(reserved) + u64::from(copies) * u64::from(sectors_per_copy);
        let clusters = u64::from(sectors).saturating_sub(before_data) / u64::from(sectors_per_cluster);
        let links = start.checked_add(reserved.into())?;
        let most_links = sectors_per_copy.saturating_mul(LINKS_PER_SECTOR);
        Some(Self {
            links,
            data: start.checked_add(before_data)?,
            sectors_per_cluster: sectors_per_cluster.into(),
            root,
            clusters: (clusters as u32).min(most_links - FIRST_CLUSTER),
            most_links,
            copies: copies.into(),
            sectors_per_copy,
            end: start.checked_add(sectors.into())?,
            disk,
        })
    }

    pub fn root(&self) -> u32 {
        self.root
    }

    /// The first sector after the volume.
    pub fn end(&self) -> u64 {
        self.end
    }

    fn holds(&self, cluster: u32) -> bool {
        (FIRST_CLUSTER..END_OF_CHAIN).contains(&cluster)
            && (self.clusters == 0 || cluster < self.clusters + FIRST_CLUSTER)
    }

    fn link_sector(&self, cluster: u32) -> Option<u64> {
        self.links.checked_add((cluster / LINKS_PER_SECTOR).into())
    }

    /// A damaged table can lead round in a circle, so the chain ends after as many steps as there are clusters.
    fn chain(&self, first: u32) -> impl Iterator<Item = u32> {
        let most = if self.clusters == 0 { self.most_links } else { self.clusters };
        let (mut last, mut links): (Option<u32>, Option<(u64, Sector)>) = (None, None);
        let mut next = move |cluster: u32| {
            let at = self.link_sector(cluster)?;
            let known = links.take().filter(|known| known.0 == at);
            let (_, sector) = links.insert(known.or_else(|| Some((at, self.disk.sector(at)?)))?);
            Some(u32_at(sector, (cluster % LINKS_PER_SECTOR) as usize * LINK) & NEXT_CLUSTER)
        };
        let step = move || {
            let cluster = last.map_or(Some(first), &mut next).filter(|&cluster| self.holds(cluster));
            last = cluster;
            cluster
        };
        core::iter::from_fn(step).take(most as usize + 3)
    }

    fn sectors_of(&self, cluster: u32) -> impl Iterator<Item = Option<u64>> {
        let first = self.first_sector(cluster);
        (0..u64::from(self.sectors_per_cluster)).map(move |index| first?.checked_add(index))
    }

    fn first_sector(&self, cluster: u32) -> Option<u64> {
        self.data.checked_add(u64::from(cluster - FIRST_CLUSTER) * u64::from(self.sectors_per_cluster))
    }

    fn look<T>(&self, directory: u32, mut wanted: impl FnMut(Entry) -> Option<T>) -> Option<T> {
        for sector in self.chain(directory).flat_map(|cluster| self.sectors_of(cluster)) {
            let entries = self.disk.sector(sector?)?;
            for raw in entries.as_chunks::<ENTRY>().0 {
                let entry = match raw[0] {
                    NO_MORE_ENTRIES => return None,
                    DELETED => continue,
                    _ if raw[11] & IS_LABEL_OR_LONG_NAME != 0 => continue,
                    _ => Entry(*raw),
                };
                if let Some(found) = wanted(entry) {
                    return Some(found);
                }
            }
        }
        None
    }

    fn lookup(&self, directory: u32, name: &RawName) -> Option<Found> {
        self.look(directory, |entry| {
            entry.0.starts_with(name).then(|| Found {
                first_cluster: entry.first_cluster(),
                size: entry.size(),
                is_directory: entry.is_directory(),
            })
        })
    }

    pub fn find(&self, path: &[u8]) -> Option<Found> {
        self.find_from(self.root, path)
    }

    pub fn find_from(&self, directory: u32, path: &[u8]) -> Option<Found> {
        let start = if path.starts_with(b"/") { self.root } else { directory };
        let mut found = Found { first_cluster: start, size: 0, is_directory: true };
        for name in path.split(|&byte| byte == b'/') {
            if !found.is_directory {
                return None;
            }
            let directory = found.first_cluster;
            match name {
                b"" | b"." => {}
                b".." => {
                    if let Some(parent) = self.lookup(directory, &PARENT) {
                        let is_root = parent.first_cluster == 0;
                        found.first_cluster = if is_root { self.root } else { parent.first_cluster };
                    }
                }
                _ => found = self.lookup(directory, &raw_name(name))?,
            }
        }
        Some(found)
    }

    pub fn list(&self, path: &[u8], wants_more: impl FnMut(&Entry) -> bool) {
        if let Some(directory) = self.find(path).filter(|found| found.is_directory) {
            self.list_directory(directory.first_cluster, wants_more);
        }
    }

    pub fn list_directory(&self, first_cluster: u32, mut wants_more: impl FnMut(&Entry) -> bool) {
        self.look(first_cluster, |entry| {
            let is_link = matches!(entry.name().bytes(), b"." | b"..");
            (!is_link && !wants_more(&entry)).then_some(())
        });
    }

    pub fn read(&self, path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
        let file = self.find(path).filter(|found| !found.is_directory)?;
        self.read_file(&file, offset, out)
    }

    pub fn read_file(&self, file: &Found, offset: u64, out: &mut [u8]) -> Option<usize> {
        let rest = usize::try_from(u64::from(file.size).saturating_sub(offset)).ok()?;
        let len = rest.min(out.len());
        let cluster_size = u64::from(self.sectors_per_cluster) * SECTOR as u64;
        let mut clusters = self.chain(file.first_cluster).skip((offset / cluster_size) as usize).peekable();
        let mut before = (offset % cluster_size) as usize;
        let mut done = 0;
        while let Some(first) = clusters.next().filter(|_| done < len) {
            let mut count = 1;
            while clusters.next_if_eq(&(first + count)).is_some() {
                count += 1;
            }
            let run = (u64::from(count) * cluster_size) as usize - before;
            let part = run.min(len - done);
            let moved = self.read_run(self.first_sector(first), before, &mut out[done..done + part]);
            done += moved;
            before = 0;
            if moved < part {
                break;
            }
        }
        Some(done)
    }

    /// Whole sectors go straight to `out`, as many at a time as there are. Returns how much could be read.
    fn read_run(&self, first: Option<u64>, before: usize, out: &mut [u8]) -> usize {
        let Some(first) = first.and_then(|first| first.checked_add((before / SECTOR) as u64)) else { return 0 };
        let within = before % SECTOR;
        let head_len = if within == 0 { 0 } else { (SECTOR - within).min(out.len()) };
        let (head, rest) = out.split_at_mut(head_len);
        let whole = rest.len() / SECTOR * SECTOR;
        let (body, tail) = rest.split_at_mut(whole);
        let body_at = first + u64::from(head_len != 0);
        if head_len != 0 {
            let Some(sector) = self.disk.sector(first) else { return 0 };
            head.copy_from_slice(&sector[within..within + head_len]);
        }
        let mut done = head_len;
        for (part, at) in body.chunks_mut(SECTORS_AT_ONCE * SECTOR).zip((body_at..).step_by(SECTORS_AT_ONCE)) {
            if self.disk.read(at, part).is_none() {
                return done;
            }
            done += part.len();
        }
        if !tail.is_empty() {
            let Some(sector) = self.disk.sector(body_at + (whole / SECTOR) as u64) else { return done };
            tail.copy_from_slice(&sector[..tail.len()]);
            done += tail.len();
        }
        done
    }
}
