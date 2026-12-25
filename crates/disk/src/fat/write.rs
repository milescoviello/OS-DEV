use super::*;
use crate::journal::Journal;

const FREE: u32 = 0;
const LAST: u32 = END_OF_CHAIN;
pub(super) const IS_FILE: u8 = 0x20;
const MOST_IN_ONE_CHANGE: usize = 24;

#[derive(Clone, Copy, Default)]
pub struct Stamp {
    pub date: u16,
    pub time: u16,
}

impl Stamp {
    pub fn new([year, month, day, hour, minute, second]: [i32; 6]) -> Self {
        let year = (year - 1980).clamp(0, 127);
        Self {
            date: (year << 9 | (month & 15) << 5 | day & 31) as u16,
            time: ((hour & 31) << 11 | (minute & 63) << 5 | (second / 2) & 31) as u16,
        }
    }
}

pub(super) fn new_entry(name: &RawName, attributes: u8, first_cluster: u32, size: u32, stamp: Stamp) -> [u8; ENTRY] {
    let mut entry = [0; ENTRY];
    entry[..NAME].copy_from_slice(name);
    entry[11] = attributes;
    entry[20..22].copy_from_slice(&((first_cluster >> 16) as u16).to_le_bytes());
    entry[26..28].copy_from_slice(&(first_cluster as u16).to_le_bytes());
    entry[28..].copy_from_slice(&size.to_le_bytes());
    for (at, value) in [(14, stamp.time), (16, stamp.date), (18, stamp.date), (22, stamp.time), (24, stamp.date)] {
        entry[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    entry
}

/// The one task that changes the volume. File contents go straight to clusters that are not in use yet. What makes them
/// part of the volume goes through the journal, as long as it fits.
pub struct Writer<D> {
    volume: Volume<Journal<D>>,
    first_maybe_free: u32,
}

struct Slot {
    sector: u64,
    content: Sector,
    index: usize,
}

impl Slot {
    fn entry(&mut self) -> &mut [u8; ENTRY] {
        &mut self.content.as_chunks_mut::<ENTRY>().0[self.index]
    }
}

struct Place<'a> {
    directory: u32,
    name: &'a [u8],
}

impl<D: Disk> Writer<D> {
    pub fn new(volume: Volume<Journal<D>>) -> Self {
        Self { volume, first_maybe_free: FIRST_CLUSTER }
    }

    pub fn journal(&self) -> &Journal<D> {
        &self.volume.disk
    }

    pub fn volume(&self) -> &Volume<Journal<D>> {
        &self.volume
    }

    fn disk(&self) -> &D {
        self.volume.disk.disk()
    }

    fn place<'a>(&self, directory: u32, path: &'a [u8]) -> Option<Place<'a>> {
        let split = path.iter().rposition(|&byte| byte == b'/').map_or(0, |last| last + 1);
        let (parent, name) = path.split_at(split);
        let parent = self.volume.find_from(directory, parent).filter(|_| !name.is_empty())?;
        Some(Place { directory: parent.first_cluster, name })
    }

    fn set_link(&self, cluster: u32, value: u32) -> Option<()> {
        let first = self.volume.link_sector(cluster)?;
        let at = (cluster % LINKS_PER_SECTOR) as usize * LINK;
        for copy in 0..self.volume.copies {
            let sector = first.checked_add(u64::from(copy) * u64::from(self.volume.sectors_per_copy))?;
            let mut links = self.volume.disk.sector(sector)?;
            let kept = u32_at(&links, at) & !NEXT_CLUSTER;
            links[at..at + LINK].copy_from_slice(&(kept | value & NEXT_CLUSTER).to_le_bytes());
            self.volume.disk.write(sector, &links)?;
        }
        Some(())
    }

    fn take_cluster(&mut self) -> Option<u32> {
        let span = if self.volume.clusters == 0 { self.volume.most_links } else { self.volume.clusters };
        let start = self.first_maybe_free - FIRST_CLUSTER;
        let mut known: Option<(u64, Sector)> = None;
        for index in 0..span {
            let cluster = FIRST_CLUSTER + ((u64::from(start) + u64::from(index)) % u64::from(span)) as u32;
            let at = self.volume.link_sector(cluster)?;
            let (_, links) = match &known {
                Some(known) if known.0 == at => known,
                _ => known.insert((at, self.volume.disk.sector(at)?)),
            };
            if u32_at(links, (cluster % LINKS_PER_SECTOR) as usize * LINK) & NEXT_CLUSTER == FREE {
                self.set_link(cluster, LAST)?;
                self.first_maybe_free = cluster + 1;
                return Some(cluster);
            }
        }
        None
    }

    fn free_chain(&mut self, first: u32) -> Option<()> {
        let mut next = Some(first);
        while let Some(cluster) = next.filter(|&cluster| self.volume.holds(cluster)) {
            // The chain can lead round in a circle, but then the way back leads to a cluster that is free by now.
            next = self.volume.chain(cluster).nth(1);
            self.set_link(cluster, FREE)?;
            self.first_maybe_free = self.first_maybe_free.min(cluster);
        }
        Some(())
    }

    fn fill_cluster(&self, cluster: u32, data: &[u8]) -> Option<()> {
        let mut parts = data.chunks(SECTOR);
        for sector in self.volume.sectors_of(cluster) {
            let mut content = [0; SECTOR];
            let part = parts.next().unwrap_or_default();
            content[..part.len()].copy_from_slice(part);
            self.disk().write(sector?, &content)?;
        }
        Some(())
    }

    fn slot(&self, directory: u32, is_wanted: impl Fn(&[u8; ENTRY]) -> bool) -> Option<Slot> {
        for sector in self.volume.chain(directory).flat_map(|cluster| self.volume.sectors_of(cluster)) {
            let sector = sector?;
            let content = self.volume.disk.sector(sector)?;
            if let Some(index) = content.as_chunks::<ENTRY>().0.iter().position(&is_wanted) {
                return Some(Slot { sector, content, index });
            }
        }
        None
    }

    fn slot_of(&self, place: &Place) -> Option<Slot> {
        let name = raw_name(place.name);
        self.slot(place.directory, |raw| {
            let is_used = ![NO_MORE_ENTRIES, DELETED].contains(&raw[0]) && raw[11] & IS_LABEL_OR_LONG_NAME == 0;
            is_used && raw.starts_with(&name)
        })
    }

    fn write_slot(&self, slot: &Slot) -> Option<()> {
        self.volume.disk.write(slot.sector, &slot.content)
    }

    fn add_entry(&mut self, directory: u32, entry: &[u8; ENTRY]) -> Option<()> {
        if let Some(mut slot) = self.slot(directory, |raw| [NO_MORE_ENTRIES, DELETED].contains(&raw[0])) {
            *slot.entry() = *entry;
            return self.write_slot(&slot);
        }
        let last = self.volume.chain(directory).last()?;
        let cluster = self.take_cluster()?;
        self.fill_cluster(cluster, entry)?;
        self.set_link(last, cluster)
    }

    /// Everything that `change` writes takes effect at once, or nothing does. Large changes go without the journal.
    fn change<T>(&mut self, is_small: bool, change: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if !is_small {
            return change(self);
        }
        self.journal().begin();
        let result = change(self);
        if result.is_none() {
            self.journal().abort();
            self.first_maybe_free = FIRST_CLUSTER;
            return None;
        }
        self.journal().commit()?;
        result
    }

    fn most_clusters(&self) -> usize {
        MOST_IN_ONE_CHANGE.min((crate::journal::MOST_SECTORS - 6) / self.volume.copies.max(1) as usize)
    }

    /// The old content stays in its clusters until the entry leads to the new ones. Without the journal a crash can
    /// leave clusters that no file has, but the file always has its old or its new content.
    pub fn write(&mut self, directory: u32, path: &[u8], data: &[u8], stamp: Stamp) -> Option<()> {
        let size = u32::try_from(data.len()).ok()?;
        let place = self.place(directory, path)?;
        let mut slot = self.slot_of(&place);
        let before = slot.as_mut().map(|slot| Entry(*slot.entry()));
        if before.as_ref().is_some_and(Entry::is_directory) {
            return None;
        }
        let old = before.map(|entry| entry.first_cluster());
        let cluster_size = self.volume.sectors_per_cluster as usize * SECTOR;
        let count = data.len().div_ceil(cluster_size).max(1);
        let most = self.most_clusters();
        let old_count = old.map_or(0, |first| self.volume.chain(first).take(most).count());
        self.change(count + old_count <= most, |writer| {
            let mut first = None;
            let result = writer.write_chain(data, count, cluster_size, &mut first).and_then(|()| {
                let entry = new_entry(&raw_name(place.name), IS_FILE, first?, size, stamp);
                let Some(slot) = &mut slot else { return writer.add_entry(place.directory, &entry) };
                *slot.entry() = entry;
                writer.write_slot(slot)
            });
            if let Some(unused) = if result.is_some() { old } else { first } {
                writer.free_chain(unused);
            }
            result
        })
    }

    fn write_chain(&mut self, data: &[u8], count: usize, size: usize, first: &mut Option<u32>) -> Option<()> {
        let mut last = None;
        let mut parts = data.chunks(size);
        for _ in 0..count {
            let cluster = self.take_cluster()?;
            match last.replace(cluster) {
                Some(last) => self.set_link(last, cluster)?,
                None => *first = Some(cluster),
            }
            self.fill_cluster(cluster, parts.next().unwrap_or_default())?;
        }
        Some(())
    }

    pub fn make_directory(&mut self, directory: u32, path: &[u8], stamp: Stamp) -> Option<()> {
        let place = self.place(directory, path)?;
        if self.volume.find_from(place.directory, place.name).is_some() {
            return None;
        }
        self.change(true, |writer| {
            let cluster = writer.take_cluster()?;
            let parent = if place.directory == writer.volume.root { 0 } else { place.directory };
            let own = new_entry(b".          ", IS_DIRECTORY, cluster, 0, Stamp::default());
            let up = new_entry(&PARENT, IS_DIRECTORY, parent, 0, Stamp::default());
            writer.fill_cluster(cluster, [own, up].as_flattened())?;
            let entry = new_entry(&raw_name(place.name), IS_DIRECTORY, cluster, 0, stamp);
            writer.add_entry(place.directory, &entry)
        })
    }

    pub fn remove(&mut self, directory: u32, path: &[u8]) -> Option<()> {
        let place = self.place(directory, path)?;
        let mut slot = self.slot_of(&place)?;
        let entry = Entry(*slot.entry());
        let first = entry.first_cluster();
        let mut is_empty = true;
        if entry.is_directory() {
            self.volume.list_directory(first, |_| {
                is_empty = false;
                false
            });
        }
        if !is_empty {
            return None;
        }
        let most = self.most_clusters();
        let is_small = self.volume.chain(first).take(most + 1).count() <= most;
        self.change(is_small, |writer| {
            writer.free_chain(first)?;
            slot.entry()[0] = DELETED;
            writer.write_slot(&slot)
        })
    }

    pub fn rename(&mut self, directory: u32, path: &[u8], name: &[u8]) -> Option<()> {
        let mut parts = name.splitn(2, |&byte| byte == b'.');
        let (base, extension) = (parts.next()?, parts.next().unwrap_or_default());
        let place = self.place(directory, path)?;
        let is_short = (1..=8).contains(&base.len()) && extension.len() <= 3 && !name.contains(&b'/');
        if !is_short || self.volume.find_from(place.directory, name).is_some() {
            return None;
        }
        let mut slot = self.slot_of(&place)?;
        slot.entry()[..NAME].copy_from_slice(&raw_name(name));
        self.write_slot(&slot)
    }

    pub fn free_and_total_bytes(&self) -> (u64, u64) {
        let volume = &self.volume;
        let size = u64::from(volume.sectors_per_cluster) * SECTOR as u64;
        let end = volume.clusters + FIRST_CLUSTER;
        let mut free = 0;
        for start in (0..end).step_by(LINKS_PER_SECTOR as usize) {
            let Some(links) = volume.link_sector(start).and_then(|at| volume.disk.sector(at)) else { break };
            let links = (start..end).zip(links.as_chunks::<LINK>().0).filter(|&(cluster, _)| cluster >= FIRST_CLUSTER);
            free += links.filter(|(_, link)| u32::from_le_bytes(**link) & NEXT_CLUSTER == FREE).count() as u64;
        }
        (free * size, u64::from(volume.clusters) * size)
    }
}
