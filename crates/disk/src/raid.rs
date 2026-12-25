use crate::{Disk, SECTOR, Sector};

#[derive(Clone, Copy)]
pub enum Layout<'a> {
    Mirror,
    Stripe,
    Parity,
    Linear { sectors: &'a [u64] },
}

pub struct Array<'a, D> {
    pub members: &'a [D],
    pub layout: Layout<'a>,
    pub failed: Option<usize>,
}

struct Place {
    member: usize,
    parity: usize,
    at: u64,
}

fn mix(into: &mut Sector, other: &Sector) {
    into.iter_mut().zip(other).for_each(|(byte, other)| *byte ^= other);
}

impl<D: Disk> Array<'_, D> {
    fn works(&self, member: usize) -> bool {
        self.failed != Some(member)
    }

    fn member(&self, index: usize) -> Option<&D> {
        self.members.get(index).filter(|_| self.works(index))
    }

    /// The parity moves by one member with every stripe, so no member gets all the parity writes.
    fn place(&self, at: u64) -> Option<Place> {
        let count = self.members.len() as u64;
        let data_members = count.checked_sub(1).filter(|&members| members != 0)?;
        let (stripe, position) = (at / data_members, at % data_members);
        let parity = stripe % count;
        let member = position + u64::from(position >= parity);
        Some(Place { member: member as usize, parity: parity as usize, at: stripe })
    }

    fn mix_of_others(&self, at: u64, left_out: [usize; 2]) -> Option<Sector> {
        let mut mixed = [0; SECTOR];
        for index in (0..self.members.len()).filter(|index| !left_out.contains(index)) {
            mix(&mut mixed, &self.member(index)?.sector(at)?);
        }
        Some(mixed)
    }

    fn write_with_parity(&self, at: u64, data: &Sector) -> Option<()> {
        let place = self.place(at)?;
        let parity_member = self.member(place.parity);
        let Some(member) = self.member(place.member) else {
            let mut parity = self.mix_of_others(place.at, [place.member, place.parity])?;
            mix(&mut parity, data);
            return parity_member?.write(place.at, &parity);
        };
        let Some(parity_member) = parity_member else { return member.write(place.at, data) };
        let (old, mut parity) = (member.sector(place.at)?, parity_member.sector(place.at)?);
        mix(&mut parity, &old);
        mix(&mut parity, data);
        member.write(place.at, data)?;
        parity_member.write(place.at, &parity)
    }

    fn member_and_sector(&self, at: u64) -> Option<(&D, u64)> {
        match self.layout {
            Layout::Mirror => None,
            Layout::Stripe => {
                let count = self.members.len() as u64;
                Some((self.member(at.checked_rem(count)? as usize)?, at / count))
            }
            Layout::Parity => {
                let place = self.place(at)?;
                Some((self.member(place.member)?, place.at))
            }
            Layout::Linear { sectors } => {
                let mut rest = at;
                for (index, &sectors) in sectors.iter().enumerate() {
                    if rest < sectors {
                        return Some((self.member(index)?, rest));
                    }
                    rest -= sectors;
                }
                None
            }
        }
    }

    pub fn read(&self, at: u64) -> Option<Sector> {
        match self.layout {
            Layout::Mirror => (0..self.members.len()).find_map(|index| self.member(index)?.sector(at)),
            Layout::Parity if self.place(at).is_some_and(|place| !self.works(place.member)) => {
                let place = self.place(at)?;
                self.mix_of_others(place.at, [place.member; 2])
            }
            _ => {
                let (member, at) = self.member_and_sector(at)?;
                member.sector(at)
            }
        }
    }

    pub fn write(&self, at: u64, data: &Sector) -> Option<()> {
        match self.layout {
            Layout::Mirror => {
                let working = || (0..self.members.len()).filter_map(|index| self.member(index));
                let written = working().filter(|member| member.write(at, data).is_some()).count();
                (written != 0 && written == working().count()).then_some(())
            }
            Layout::Parity => self.write_with_parity(at, data),
            _ => {
                let (member, at) = self.member_and_sector(at)?;
                member.write(at, data)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_disk::TestDisk;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn arrays_put_the_same_bytes_on_the_same_disks_as_the_c() {
        const SECTORS: usize = 24;
        let mut recording = Recording::open("raid");
        let mut rng = Rng::new(5);
        let sizes = [SECTORS as u64, 10, 20, 24];
        for (name, layout, count) in [
            ("mirror", Layout::Mirror, 2),
            ("stripe", Layout::Stripe, 3),
            ("parity", Layout::Parity, 4),
            ("linear", Layout::Linear { sectors: &sizes }, 4),
        ] {
            let members: [TestDisk; 4] = core::array::from_fn(|_| TestDisk::new(SECTORS));
            let mut array = Array { members: &members[..count], layout, failed: None };
            let mut fold = Fold::default();
            for step in 0..4000 {
                if step == 2000 && matches!(layout, Layout::Mirror | Layout::Parity) {
                    array.failed = Some(1);
                }
                let at = rng.below(90) as u64;
                if rng.below(2) == 0 {
                    let data = core::array::from_fn(|_| rng.byte());
                    fold.number(i64::from(array.write(at, &data).is_some()));
                } else {
                    let data = array.read(at);
                    fold.number(i64::from(data.is_some()));
                    fold.bytes(&data.unwrap_or([0; SECTOR]));
                }
            }
            members.iter().for_each(|member| fold.bytes(&member.data.borrow()));
            recording.check_fold(name, &mut fold);
        }
        recording.finish();
    }
}
