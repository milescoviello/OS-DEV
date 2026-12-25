use crate::{Disk, SECTOR, has_boot_signature, u16_at, u32_at};

const FIRST_CLUSTER: u32 = 2;
const END_OF_CHAIN: u32 = 0x0FFF_FFF8;
const NEXT_CLUSTER: u32 = 0x0FFF_FFFF;
const LINKS_PER_SECTOR: u32 = (SECTOR / LINK) as u32;
const LINK: usize = 4;
const MOST_SECTORS_PER_CLUSTER: u8 = 128;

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

    fn first_cluster(&self) -> u32 {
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
    first_cluster: u32,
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
            disk,
        })
    }

    fn holds(&self, cluster: u32) -> bool {
        (FIRST_CLUSTER..END_OF_CHAIN).contains(&cluster)
            && (self.clusters == 0 || cluster < self.clusters + FIRST_CLUSTER)
    }

    fn next(&self, cluster: u32) -> Option<u32> {
        let sector = self.disk.sector(self.links.checked_add((cluster / LINKS_PER_SECTOR).into())?)?;
        Some(u32_at(&sector, (cluster % LINKS_PER_SECTOR) as usize * LINK) & NEXT_CLUSTER)
    }

    /// A damaged table can lead round in a circle, so the chain ends after as many steps as there are clusters.
    fn chain(&self, first: u32) -> impl Iterator<Item = u32> {
        let most = if self.clusters == 0 { self.most_links } else { self.clusters };
        let mut last = None;
        let next = move || {
            let cluster = last.map_or(Some(first), |last| self.next(last)).filter(|&cluster| self.holds(cluster));
            last = cluster;
            cluster
        };
        core::iter::from_fn(next).take(most as usize + 3)
    }

    fn sectors_of(&self, cluster: u32) -> impl Iterator<Item = Option<u64>> {
        let before = u64::from(cluster - FIRST_CLUSTER) * u64::from(self.sectors_per_cluster);
        (0..u64::from(self.sectors_per_cluster)).map(move |index| self.data.checked_add(before + index))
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
        let mut found = Found { first_cluster: self.root, size: 0, is_directory: true };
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

    pub fn list(&self, path: &[u8], mut wants_more: impl FnMut(&Entry) -> bool) {
        let Some(directory) = self.find(path).filter(|found| found.is_directory) else { return };
        self.look(directory.first_cluster, |entry| {
            let is_link = matches!(entry.name().bytes(), b"." | b"..");
            (!is_link && !wants_more(&entry)).then_some(())
        });
    }

    pub fn read(&self, path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
        let file = self.find(path).filter(|found| !found.is_directory)?;
        let rest = usize::try_from(u64::from(file.size).saturating_sub(offset)).ok()?;
        let len = rest.min(out.len());
        let cluster_size = u64::from(self.sectors_per_cluster) * SECTOR as u64;
        let first_sector = offset % cluster_size / SECTOR as u64;
        let mut skipped = (offset % SECTOR as u64) as usize;
        let mut done = 0;
        let clusters = self.chain(file.first_cluster).skip((offset / cluster_size) as usize);
        for sector in clusters.flat_map(|cluster| self.sectors_of(cluster)).skip(first_sector as usize) {
            if done == len {
                break;
            }
            let Some(data) = sector.and_then(|sector| self.disk.sector(sector)) else { break };
            let part = (SECTOR - skipped).min(len - done);
            out[done..done + part].copy_from_slice(&data[skipped..skipped + part]);
            done += part;
            skipped = 0;
        }
        Some(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording};

    const ROOT: u32 = 2;
    const RESERVED: u64 = 32;
    const COPIES: u64 = 2;
    const NAMES: [&RawName; 8] = [
        b"HELLO   TXT",
        b"A          ",
        b"SUB        ",
        b"..         ",
        b".          ",
        b"README  MAR",
        b"LONGNAMEBIN",
        b"X       Y  ",
    ];

    /// Every sector follows from its number, so the C and this test read the same damaged volumes without an image.
    struct MadeUp {
        seed: u64,
        sectors_per_copy: u32,
        sectors_per_cluster: u8,
        sectors: u32,
    }

    impl MadeUp {
        fn new(seed: u64) -> Self {
            let mut made_up = Self { seed, sectors_per_copy: 0, sectors_per_cluster: 0, sectors: 0 };
            made_up.sectors_per_copy = 1 + (made_up.mix(1, 0) % 3) as u32;
            made_up.sectors_per_cluster = 1 << (made_up.mix(2, 0) % 4);
            made_up.sectors =
                if made_up.mix(3, 0).is_multiple_of(8) { 10 } else { 40 + (made_up.mix(4, 0) % 3000) as u32 };
            made_up
        }

        fn mix(&self, kind: u64, number: u64) -> u64 {
            let mut mixed = self.seed.wrapping_add(kind << 32).wrapping_add(number).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            mixed = (mixed ^ mixed >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
            mixed ^ mixed >> 31
        }

        fn entry(&self, number: u64, entry: &mut [u8]) {
            let mixed = self.mix(6, number);
            entry[..NAME].copy_from_slice(NAMES[(mixed % 8) as usize]);
            entry[11] = if mixed >> 8 & 3 == 0 || matches!(mixed % 8, 1..5) { IS_DIRECTORY } else { 0x20 };
            match mixed >> 16 & 31 {
                0 => entry[0] = NO_MORE_ENTRIES,
                1 | 2 => entry[0] = DELETED,
                3 => entry[11] = 0x0F,
                4 => entry[11] = 0x08,
                _ => {}
            }
            let cluster = if mixed >> 24 & 15 == 0 { 0 } else { ROOT + (mixed >> 32) as u32 % 40 };
            entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
            entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
            entry[28..32].copy_from_slice(&((mixed >> 40) as u32 % 9000).to_le_bytes());
        }

        fn link(&self, cluster: u64) -> u32 {
            let mixed = self.mix(5, cluster);
            match mixed % 8 {
                0 | 1 => 0x0FFF_FFFF,
                2 => ROOT + (mixed >> 32) as u32 % 60,
                _ => cluster as u32 + 1,
            }
        }
    }

    impl Disk for MadeUp {
        fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
            let data = RESERVED + COPIES * u64::from(self.sectors_per_copy);
            out.fill(0);
            match first {
                0 => {
                    out[11..13].copy_from_slice(&512u16.to_le_bytes());
                    out[13] = self.sectors_per_cluster;
                    out[14] = RESERVED as u8;
                    out[16] = COPIES as u8;
                    out[32..36].copy_from_slice(&self.sectors.to_le_bytes());
                    out[36..40].copy_from_slice(&self.sectors_per_copy.to_le_bytes());
                    out[44] = ROOT as u8;
                    out[510..].copy_from_slice(&[0x55, 0xAA]);
                }
                _ if !(RESERVED..2000).contains(&first) => return None,
                _ if first < data => {
                    let cluster = (first - RESERVED) * 128;
                    (cluster..).zip(out.as_chunks_mut::<LINK>().0).for_each(|(cluster, link)| {
                        *link = self.link(cluster).to_le_bytes();
                    });
                }
                _ => (first * 16..)
                    .zip(out.as_chunks_mut::<ENTRY>().0)
                    .for_each(|(number, entry)| self.entry(number, entry)),
            }
            Some(())
        }

        fn write(&self, _: u64, _: &[u8]) -> Option<()> {
            None
        }
    }

    #[test]
    fn damaged_volumes_read_as_in_the_c() {
        extern crate std;
        let mut recording = Recording::open("fat_volumes");
        for round in 0..20 {
            let mut fold = Fold::default();
            for seed in 0..100 {
                let volume = Volume::open(MadeUp::new(round * 100 + seed), 0).unwrap();
                for path in [
                    "",
                    "/",
                    "hello.txt",
                    "/Sub",
                    "sub/hello.txt",
                    "sub/../hello.txt",
                    "a/sub/",
                    "sub/./readme.markdown",
                    "nothing.txt",
                    "a/a/a/longnamexyz.bin",
                    "x.y/",
                    "x.y",
                    "hello.txt/.",
                    "a/../../sub",
                    "a//sub//x.y",
                ] {
                    let path = path.as_bytes();
                    let found = volume.find(path);
                    fold.number(found.map_or(-1, |found| i64::from(found.is_directory)));
                    fold.number(found.map_or(0, |found| i64::from(found.size)));
                    let mut left = 64;
                    volume.list(path, |entry| {
                        fold.bytes(entry.name().bytes());
                        fold.number(i64::from(entry.is_directory()));
                        fold.number(if entry.is_directory() { 0 } else { i64::from(entry.size()) });
                        left -= 1;
                        left > 0
                    });
                    let mut content = std::vec![0; 5000];
                    let len = volume.read(path, 0, &mut content);
                    fold.number(len.map_or(-1, |len| len as i64));
                    fold.bytes(&content);
                    let Some(len) = len else { continue };
                    for offset in [1, 511, 512, 700, 4096, 4999] {
                        let mut part = std::vec![0; 900];
                        let part_len = volume.read(path, offset as u64, &mut part).unwrap();
                        let expected = &content[offset.min(len)..len.min(offset + 900)];
                        assert!(part[..part_len].starts_with(expected));
                    }
                }
            }
            recording.check_fold(&std::format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
