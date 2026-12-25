use crate::{Disk, SECTOR, Sector, has_boot_signature, u32_at, u64_at};

const MOST: usize = 16;
const MBR_ENTRIES: core::ops::Range<usize> = 0x1BE..0x1FE;
const MBR_ENTRY: usize = 16;
const UNUSED: u8 = 0x00;
pub const GPT: u8 = 0xEE;

const GPT_HEADER: u64 = 1;
const GPT_SIGNATURE: &[u8] = b"EFI PART";
const LEAST_GPT_ENTRY: usize = 128;
const MOST_GPT_ENTRIES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    None,
    Mbr,
    Gpt,
}

#[derive(Clone, Copy, Debug)]
pub struct Partition {
    pub start: u64,
    pub sectors: u64,
    pub kind: u8,
}

impl Partition {
    pub fn is_inside(&self, sectors: u64) -> bool {
        self.sectors != 0 && self.start.checked_add(self.sectors).is_some_and(|end| end <= sectors)
    }
}

pub struct Table {
    pub scheme: Scheme,
    partitions: [Partition; MOST],
    len: usize,
}

impl Table {
    fn new(scheme: Scheme) -> Self {
        Self { scheme, partitions: [Partition { start: 0, sectors: 0, kind: UNUSED }; MOST], len: 0 }
    }

    pub fn partitions(&self) -> &[Partition] {
        &self.partitions[..self.len]
    }

    fn add(&mut self, partition: Partition) {
        if let Some(place) = self.partitions.get_mut(self.len) {
            *place = partition;
            self.len += 1;
        }
    }

    fn add_from_gpt(&mut self, disk: &impl Disk, accepts: impl Fn(&Partition) -> bool) -> Option<()> {
        let header = disk.sector(GPT_HEADER)?;
        let (first, count, size) = (u64_at(&header, 72), u32_at(&header, 80), u32_at(&header, 84) as usize);
        if !header.starts_with(GPT_SIGNATURE)
            || !(LEAST_GPT_ENTRY..=SECTOR).contains(&size)
            || !SECTOR.is_multiple_of(size)
        {
            return None;
        }
        let count = MOST_GPT_ENTRIES.min(count as usize);
        for (index, sector) in (0..count.div_ceil(SECTOR / size)).zip(first..) {
            let entries = disk.sector(sector)?;
            for entry in entries.chunks_exact(size).take(count - index * (SECTOR / size)) {
                let (start, last) = (u64_at(entry, 32), u64_at(entry, 40));
                let is_used = entry[..16].iter().any(|&byte| byte != 0) && last >= start;
                let partition = Partition { start, sectors: last.wrapping_sub(start).wrapping_add(1), kind: GPT };
                if is_used && accepts(&partition) {
                    self.add(partition);
                }
            }
        }
        Some(())
    }
}

fn mbr_partitions(sector: &Sector) -> impl Iterator<Item = Partition> {
    sector[MBR_ENTRIES].as_chunks::<MBR_ENTRY>().0.iter().map(|entry| Partition {
        start: u32_at(entry, 8).into(),
        sectors: u32_at(entry, 12).into(),
        kind: entry[4],
    })
}

pub fn scan(disk: &impl Disk, accepts: impl Fn(&Partition) -> bool) -> Table {
    let Some(first) = disk.sector(0).filter(has_boot_signature) else { return Table::new(Scheme::None) };
    if mbr_partitions(&first).any(|partition| partition.kind == GPT) {
        let mut table = Table::new(Scheme::Gpt);
        table.add_from_gpt(disk, accepts);
        return table;
    }
    let mut table = Table::new(Scheme::Mbr);
    mbr_partitions(&first)
        .filter(|partition| partition.kind != UNUSED && partition.sectors != 0 && accepts(partition))
        .for_each(|partition| table.add(partition));
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_disk::TestDisk;
    use testkit::{Fold, Recording, Rng};

    fn made_up_disk(rng: &mut Rng, sectors: u64) -> TestDisk {
        let disk = TestDisk::new(40);
        let number =
            |rng: &mut Rng| if rng.below(8) == 0 { rng.next_u64() } else { rng.below(sectors as u32 * 5 / 4) as u64 };
        let mut data = disk.data.borrow_mut();
        let is_gpt = rng.below(2) == 0;
        for entry in data[MBR_ENTRIES].as_chunks_mut::<MBR_ENTRY>().0 {
            entry[4] = if is_gpt && rng.below(2) == 0 { GPT } else { rng.below(4) as u8 };
            entry[8..12].copy_from_slice(&(number(rng) as u32).to_le_bytes());
            entry[12..16].copy_from_slice(&(number(rng) as u32).to_le_bytes());
        }
        if rng.below(16) != 0 {
            data[510..512].copy_from_slice(&[0x55, 0xAA]);
        }
        let header = &mut data[SECTOR..2 * SECTOR];
        header[..8].copy_from_slice(if rng.below(16) == 0 { b"EFI PARS" } else { GPT_SIGNATURE });
        let sizes = [128u32, 256, 512, 128, 128, 64, 192, 1024];
        let first = 2 + rng.below(3) as u64;
        header[72..80].copy_from_slice(&first.to_le_bytes());
        header[80..84].copy_from_slice(&(rng.below(150) as u32).to_le_bytes());
        header[84..88].copy_from_slice(&sizes[rng.below(8)].to_le_bytes());
        for entry in data[2 * SECTOR..].as_chunks_mut::<LEAST_GPT_ENTRY>().0 {
            if rng.below(4) == 0 {
                entry[rng.below(16)] = 1 + rng.below(255) as u8;
                let start = number(rng);
                let end = if rng.below(4) == 0 { number(rng) } else { start.wrapping_add(rng.below(1000) as u64) };
                entry[32..40].copy_from_slice(&start.to_le_bytes());
                entry[40..48].copy_from_slice(&end.to_le_bytes());
            }
        }
        drop(data);
        disk
    }

    #[test]
    fn tables_read_as_in_the_c() {
        let mut recording = Recording::open("partitions");
        let mut rng = Rng::new(36);
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..200 {
                let sectors = 1000 + rng.below(100_000) as u64;
                let disk = made_up_disk(&mut rng, sectors);
                let table = scan(&disk, |partition| partition.is_inside(sectors));
                fold.number(table.scheme as i64);
                fold.number(table.partitions().len() as i64);
                for partition in table.partitions() {
                    fold.number(partition.start as i64);
                    fold.number(partition.sectors as i64);
                    fold.number(partition.kind);
                }
            }
            recording.check_fold(&alloc::format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
