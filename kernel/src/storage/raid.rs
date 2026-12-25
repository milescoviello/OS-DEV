use capi::export;
use disk::raid::{Array, Layout};
use disk::{Disk, SECTOR, Sector};

use super::{Device, MOST_DEVICES, scratch_devices};
use crate::log;

const AT: u64 = 64;
const LINEAR_SECTORS: [u64; MOST_DEVICES] = [128; MOST_DEVICES];

type Member = &'static Device;

fn pattern(seed: usize) -> Sector {
    core::array::from_fn(|index| (index * 13 + seed * 29 + 5) as u8)
}

fn array<'a>(members: &'a [Member], layout: Layout<'a>) -> Array<'a, Member> {
    Array { members, layout, failed: None }
}

fn holds(disk: &impl Disk, at: u64, expected: &Sector) -> bool {
    disk.sector(at).as_ref() == Some(expected)
}

fn mirror_works(members: &[Member]) -> bool {
    let mut mirror = array(&members[..2], Layout::Mirror);
    let is_on_both =
        mirror.write(AT, &pattern(0)).is_some() && members[..2].iter().all(|disk| holds(disk, AT, &pattern(0)));
    mirror.failed = Some(0);
    is_on_both && mirror.read(AT) == Some(pattern(0))
}

fn stripe_works(members: &[Member]) -> bool {
    let stripe = array(members, Layout::Stripe);
    let first = AT * members.len() as u64;
    let sectors = || (first..).zip(0..members.len());
    sectors().all(|(at, seed)| stripe.write(at, &pattern(seed)).is_some())
        && members.iter().enumerate().all(|(seed, disk)| holds(disk, AT, &pattern(seed)))
        && sectors().all(|(at, seed)| stripe.read(at) == Some(pattern(seed)))
}

fn parity_works(members: &[Member]) -> bool {
    let mut parity = array(members, Layout::Parity);
    let data_members = members.len() - 1;
    let first = AT * data_members as u64;
    let sectors = || (first..).zip(0..data_members);
    let parity_member = AT as usize % members.len();
    let mut mixed = [0; SECTOR];
    for seed in 0..data_members {
        mixed.iter_mut().zip(pattern(seed)).for_each(|(byte, other)| *byte ^= other);
    }
    let is_written = members.iter().all(|disk| disk.write(AT, &[0; SECTOR]).is_some())
        && sectors().all(|(at, seed)| parity.write(at, &pattern(seed)).is_some())
        && sectors().all(|(at, seed)| parity.read(at) == Some(pattern(seed)))
        && holds(&members[parity_member], AT, &mixed);
    parity.failed = Some(usize::from(parity_member == 0));
    let survives = parity.read(first) == Some(pattern(0));
    let takes_writes = parity.write(first, &pattern(9)).is_some() && parity.read(first) == Some(pattern(9));
    is_written && survives && takes_writes
}

fn linear_works(members: &[Member]) -> bool {
    let linear = array(members, Layout::Linear { sectors: &LINEAR_SECTORS[..members.len()] });
    let on_second = LINEAR_SECTORS[0] + AT;
    linear.write(AT, &pattern(1)).is_some()
        && linear.write(on_second, &pattern(2)).is_some()
        && holds(&members[0], AT, &pattern(1))
        && holds(&members[1], AT, &pattern(2))
        && linear.read(on_second) == Some(pattern(2))
}

fn self_test() {
    let mut found = scratch_devices();
    let places: [Option<Member>; MOST_DEVICES] = core::array::from_fn(|_| found.next());
    let count = places.iter().flatten().count();
    let Some(first) = places[0].filter(|_| count >= 2) else {
        return log!("[dm] RAID self-test skipped (need >= 2 non-boot writable disks)");
    };
    let members = places.map(|place| place.unwrap_or(first));
    let members = &members[..count];
    let saved: [Option<Sector>; MOST_DEVICES] = core::array::from_fn(|index| members.get(index)?.sector(AT));
    if saved.iter().flatten().count() < count {
        return log!("[dm] RAID self-test: scratch save failed");
    }
    let report = |name: &str, works: bool, what: core::fmt::Arguments| match works {
        true => log!("[ ok ] dm {name} OK ({what})"),
        false => log!("[dm] {name} FAILED"),
    };
    report("RAID-1 mirror", mirror_works(members), format_args!("fan-out + read survives member failure"));
    report("RAID-0 stripe", stripe_works(members), format_args!("{count} members, round-robin distribution"));
    if count >= 3 {
        let what = format_args!("{count} members, single-disk fault reconstructed, degraded write recomputes parity");
        report("RAID-5 parity", parity_works(members), what);
    }
    report("linear LV", linear_works(members), format_args!("{count} members, one address space across them"));
    for (disk, saved) in members.iter().zip(saved.iter().flatten()) {
        disk.write(AT, saved);
    }
    log!("[dm] RAID self-test complete ({count} members)");
}

export! {
    fn dm_selftest() { self_test() }
}
