use capi::export;
use disk::SECTOR;

use super::ata::{self, Drive, FEATURES, HAS_DATA, HAS_FAILED, SECTOR_HIGH, SECTOR_MIDDLE, TURN};
use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;

const CD_SECTOR: usize = 2048;
const PER_CD_SECTOR: u64 = (CD_SECTOR / SECTOR) as u64;
const SIGNATURE: [u8; 2] = [0x14, 0xEB];
const PACKET: u8 = 0xA0;
const READ_CAPACITY: u8 = 0x25;
const READ: u8 = 0x28;
const VOLUME_DESCRIPTOR: u32 = 16;

type CdSector = [u8; CD_SECTOR];

#[derive(Clone, Copy)]
struct Disc {
    sectors: u32,
    sector_size: u32,
}

fn wait(drive: Drive) -> Option<u8> {
    drive.wait_while_busy()?;
    Some(drive.status()).filter(|status| status & HAS_FAILED == 0)
}

/// The caller has the turn. The drive says how much of its answer comes at a time, which can be more than was asked.
fn send(drive: Drive, packet: [u8; 12], out: &mut [u8]) -> Option<usize> {
    let [low, high] = (out.len() as u16).to_le_bytes();
    drive.select();
    drive.register(FEATURES).write(0);
    drive.register(SECTOR_MIDDLE).write(low);
    drive.register(SECTOR_HIGH).write(high);
    drive.command(PACKET);
    if wait(drive)? & HAS_DATA == 0 {
        return None;
    }
    drive.data().write_from(&packet);
    let mut len = 0;
    while wait(drive)? & HAS_DATA != 0 {
        let ready = u16::from_le_bytes(drive.signature());
        if ready == 0 {
            break;
        }
        for _ in 0..ready.div_ceil(2) {
            for byte in drive.data().read().to_le_bytes() {
                if let Some(place) = out.get_mut(len) {
                    *place = byte;
                    len += 1;
                }
            }
        }
    }
    Some(len)
}

fn find(drive: Drive) -> Option<Disc> {
    if ata::info(drive).is_some() {
        return None;
    }
    let _turn = TURN.lock();
    drive.identify()?;
    if drive.signature() != SIGNATURE {
        return None;
    }
    let mut answer = [0; 8];
    let len = send(drive, [READ_CAPACITY, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut answer)?;
    let [a, b, c, d, e, f, g, h] = answer;
    let (last, sector_size) = (u32::from_be_bytes([a, b, c, d]), u32::from_be_bytes([e, f, g, h]));
    let sectors = last.checked_add(1)?;
    (len == answer.len() && last != 0 && sector_size != 0).then_some(Disc { sectors, sector_size })
}

fn disc(drive: Drive) -> Option<Disc> {
    static DISCS: Once<[Option<Disc>; Drive::ALL.len()]> = Once::new();
    DISCS.get(|| Drive::ALL.map(find))[drive.index()]
}

pub fn sectors(drive: Drive) -> Option<u64> {
    disc(drive).map(|disc| u64::from(disc.sectors) * PER_CD_SECTOR)
}

fn read_sector(drive: Drive, at: u32, out: &mut CdSector) -> Option<()> {
    disc(drive)?;
    let _turn = TURN.lock();
    let [a, b, c, d] = at.to_be_bytes();
    let len = send(drive, [READ, 0, a, b, c, d, 0, 0, 1, 0, 0, 0], out)?;
    (len == CD_SECTOR).then_some(())
}

pub fn read(drive: Drive, first: u64, out: &mut [u8]) -> Option<()> {
    static LAST: TaskLock<CdSector> = TaskLock::new([0; CD_SECTOR]);
    let mut last = LAST.lock();
    let mut held = None;
    for (sector, out) in (first..).zip(out.as_chunks_mut::<SECTOR>().0) {
        let wanted = u32::try_from(sector / PER_CD_SECTOR).ok()?;
        if held != Some(wanted) {
            read_sector(drive, wanted, &mut last)?;
            held = Some(wanted);
        }
        let start = (sector % PER_CD_SECTOR) as usize * SECTOR;
        out.copy_from_slice(&last[start..start + SECTOR]);
    }
    Some(())
}

fn self_test() {
    let Some((drive, disc)) = Drive::ALL.into_iter().find_map(|drive| Some((drive, disc(drive)?))) else { return };
    let slot = drive.index();
    log!("[atapi] slot {slot}: ATAPI CD-ROM, {} sectors of {} bytes", disc.sectors, disc.sector_size);
    let mut start = [0; SECTOR];
    match read(drive, u64::from(VOLUME_DESCRIPTOR) * PER_CD_SECTOR, &mut start) {
        None => log!("[atapi] slot {slot}: PVD read FAILED"),
        Some(()) if start.starts_with(b"\x01CD001") => {
            log!("[atapi] slot {slot}: read PVD ok, CD001 found (ISO 9660 volume)");
        }
        Some(()) => log!("[atapi] slot {slot}: PVD read but no CD001 magic (byte0={})", start[0]),
    }
}

export! {
    fn atapi_selftest() { self_test() }
}
