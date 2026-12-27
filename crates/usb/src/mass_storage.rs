use crate::Data;

pub const SECTOR: usize = 512;

const COMMAND_SIGNATURE: [u8; 4] = *b"USBC";
const STATUS_SIGNATURE: [u8; 4] = *b"USBS";
const COMMAND: usize = 31;
const STATUS: usize = 13;
const FROM_DEVICE: u8 = 0x80;
const TRIES: usize = 2;

const TEST_UNIT_READY: [u8; 6] = [0; 6];
const INQUIRY: u8 = 0x12;
const INQUIRY_LEN: usize = 36;
const READ_CAPACITY: [u8; 10] = [0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const READ: u8 = 0x28;
const WRITE: u8 = 0x2A;

pub trait Pipe {
    const MOST_DATA: usize;

    fn send(&mut self, data: &[u8]) -> Option<usize>;
    fn receive(&mut self, out: &mut [u8]) -> Option<usize>;
    fn recover(&mut self);
}

pub struct Storage<P> {
    pipe: P,
    tag: u32,
    pub blocks: u64,
    pub block_size: u32,
}

impl<P: Pipe> Storage<P> {
    pub fn open(pipe: P) -> Option<Self> {
        let mut storage = Self { pipe, tag: 0, blocks: 0, block_size: 0 };
        // The first command after a reset fails and says so, which is what this one is for.
        storage.run(&TEST_UNIT_READY, Data::None);
        let mut answer = [0; 8];
        if storage.run(&READ_CAPACITY, Data::FromDevice(&mut answer))? < answer.len() {
            return None;
        }
        let [a, b, c, d, e, f, g, h] = answer;
        storage.blocks = u64::from(u32::from_be_bytes([a, b, c, d])) + 1;
        storage.block_size = u32::from_be_bytes([e, f, g, h]);
        (storage.block_size != 0).then_some(storage)
    }

    /// Returns how much of the data moved. The device and the controller each have a count, and the lower one is right:
    /// what the controller saw arrive can be padding.
    fn try_once(&mut self, command: &[u8], data: &mut Data) -> Option<usize> {
        self.tag = self.tag.wrapping_add(1);
        let (tag, len) = (self.tag.to_le_bytes(), data.len());
        let mut packet = [0; COMMAND];
        packet[..4].copy_from_slice(&COMMAND_SIGNATURE);
        packet[4..8].copy_from_slice(&tag);
        packet[8..12].copy_from_slice(&(len as u32).to_le_bytes());
        packet[12] = if data.is_from_device() { FROM_DEVICE } else { 0 };
        packet[14] = command.len() as u8;
        packet[15..15 + command.len()].copy_from_slice(command);
        self.pipe.send(&packet).filter(|&sent| sent == COMMAND)?;

        let moved = match data {
            Data::None => 0,
            Data::FromDevice(out) => self.pipe.receive(out)?,
            Data::ToDevice(data) => self.pipe.send(data)?,
        };
        let mut status = [0; STATUS];
        self.pipe.receive(&mut status).filter(|&len| len == STATUS)?;
        let is_answer = status.starts_with(&STATUS_SIGNATURE) && status[4..8] == tag && status[12] == 0;
        let missing = u32::from_le_bytes([status[8], status[9], status[10], status[11]]) as usize;
        is_answer.then(|| moved.min(len.saturating_sub(missing)))
    }

    fn run(&mut self, command: &[u8], mut data: Data) -> Option<usize> {
        assert!(command.len() <= 16 && data.len() <= P::MOST_DATA);
        for attempt in 0..TRIES {
            if attempt != 0 {
                self.pipe.recover();
            }
            if let Some(moved) = self.try_once(command, &mut data) {
                return Some(moved);
            }
        }
        None
    }

    pub fn pipe(&self) -> &P {
        &self.pipe
    }

    pub fn vendor_and_product(&mut self) -> Option<[u8; 24]> {
        let mut answer = [0; INQUIRY_LEN];
        let command = [INQUIRY, 0, 0, 0, INQUIRY_LEN as u8, 0];
        let len = self.run(&command, Data::FromDevice(&mut answer))?;
        let mut name = [0; 24];
        name.copy_from_slice(&answer[8..32]);
        (len >= 32).then_some(name)
    }

    fn can_move(&self, first: u64, len: usize) -> bool {
        let end = first.checked_add((len / SECTOR) as u64);
        self.block_size as usize == SECTOR
            && len != 0
            && len.is_multiple_of(SECTOR)
            && end.is_some_and(|end| end <= self.blocks)
    }

    fn sectors(operation: u8, first: u64, len: usize) -> [u8; 10] {
        let [a, b, c, d] = (first as u32).to_be_bytes();
        let [high, low] = ((len / SECTOR) as u16).to_be_bytes();
        [operation, 0, a, b, c, d, 0, high, low, 0]
    }

    pub fn read(&mut self, first: u64, out: &mut [u8]) -> Option<()> {
        if !self.can_move(first, out.len()) {
            return None;
        }
        for (part, first) in out.chunks_mut(P::MOST_DATA).zip((first..).step_by(P::MOST_DATA / SECTOR)) {
            let len = part.len();
            self.run(&Self::sectors(READ, first, len), Data::FromDevice(part)).filter(|&moved| moved == len)?;
        }
        Some(())
    }

    pub fn write(&mut self, first: u64, data: &[u8]) -> Option<()> {
        if !self.can_move(first, data.len()) {
            return None;
        }
        for (part, first) in data.chunks(P::MOST_DATA).zip((first..).step_by(P::MOST_DATA / SECTOR)) {
            let len = part.len();
            self.run(&Self::sectors(WRITE, first, len), Data::ToDevice(part)).filter(|&moved| moved == len)?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    const BLOCKS: usize = 64;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Fault {
        None,
        WrongSignature,
        WrongTag,
        Status(u8),
        ShortStatus,
        ShortData(usize),
        ArrivesPadded(usize),
        MissesMore(u32),
        FailsOnce,
        StallsUntilRecovered,
    }

    struct Device {
        disk: Vec<u8>,
        block_size: u32,
        fault: Fault,
        packet: Option<Vec<u8>>,
        packets: Vec<Vec<u8>>,
        missing: u32,
        has_data: bool,
        recovered: usize,
    }

    impl Device {
        fn new(fault: Fault) -> Self {
            let disk = (0..BLOCKS * SECTOR).map(|i| (i * 31 + (i >> 9) * 7) as u8).collect();
            Self {
                disk,
                block_size: SECTOR as u32,
                fault,
                packet: None,
                packets: Vec::new(),
                missing: 0,
                has_data: false,
                recovered: 0,
            }
        }

        fn data_len(&self) -> usize {
            let packet = self.packet.as_ref().unwrap();
            u32::from_le_bytes(packet[8..12].try_into().unwrap()) as usize
        }

        fn fails(&mut self) -> bool {
            match self.fault {
                Fault::FailsOnce => {
                    self.fault = Fault::None;
                    true
                }
                fault => fault == Fault::StallsUntilRecovered,
            }
        }

        fn sectors(&self) -> core::ops::Range<usize> {
            let command = &self.packet.as_ref().unwrap()[15..];
            let first = u32::from_be_bytes(command[2..6].try_into().unwrap()) as usize;
            let count = usize::from(u16::from_be_bytes([command[7], command[8]]));
            assert_eq!(count * SECTOR, self.data_len());
            first * SECTOR..(first + count) * SECTOR
        }

        fn status(&mut self) -> Vec<u8> {
            let packet = self.packet.take().unwrap();
            let mut status = STATUS_SIGNATURE.to_vec();
            status.extend(&packet[4..8]);
            status.extend(self.missing.to_le_bytes());
            status.push(0);
            match self.fault {
                Fault::WrongSignature => status[0] = 0,
                Fault::WrongTag => status[4] = status[4].wrapping_add(1),
                Fault::Status(code) => status[12] = code,
                Fault::ShortStatus => status.truncate(12),
                Fault::MissesMore(more) => status[8..12].copy_from_slice(&(self.missing + more).to_le_bytes()),
                _ => {}
            }
            status
        }
    }

    impl Pipe for Device {
        const MOST_DATA: usize = 8 * SECTOR;

        fn send(&mut self, data: &[u8]) -> Option<usize> {
            if self.fails() {
                return None;
            }
            if self.packet.is_none() {
                assert_eq!((data.len(), &data[..4]), (COMMAND, &COMMAND_SIGNATURE[..]));
                self.packet = Some(data.to_vec());
                self.packets.push(data.to_vec());
                (self.missing, self.has_data) = (0, self.data_len() != 0);
                return Some(data.len());
            }
            let range = self.sectors();
            self.disk[range].copy_from_slice(data);
            self.has_data = false;
            Some(data.len())
        }

        fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
            if self.fails() {
                return None;
            }
            if !self.has_data {
                let status = self.status();
                out[..status.len()].copy_from_slice(&status);
                return Some(status.len());
            }
            self.has_data = false;
            let answer = match self.packet.as_ref().unwrap()[15] {
                INQUIRY => [&[0; 8][..], b"MAKER   TEST DISK       ", &[0; 4]].concat(),
                READ => self.disk[self.sectors()].to_vec(),
                _ => [(BLOCKS as u32 - 1).to_be_bytes(), self.block_size.to_be_bytes()].concat(),
            };
            let len = match self.fault {
                Fault::ShortData(less) => answer.len().saturating_sub(less),
                _ => answer.len(),
            };
            self.missing = (out.len() - len) as u32;
            out[..len].copy_from_slice(&answer[..len]);
            match self.fault {
                Fault::ArrivesPadded(more) => Some(len + more),
                _ => Some(len),
            }
        }

        fn recover(&mut self) {
            self.recovered += 1;
            self.packet = None;
            if self.fault == Fault::StallsUntilRecovered {
                self.fault = Fault::None;
            }
        }
    }

    fn open(fault: Fault) -> Option<Storage<Device>> {
        Storage::open(Device::new(fault))
    }

    #[test]
    fn sectors_move_in_commands_that_the_pipe_can_carry() {
        let mut storage = open(Fault::None).unwrap();
        assert_eq!((storage.blocks, storage.block_size), (BLOCKS as u64, SECTOR as u32));
        assert_eq!(&storage.vendor_and_product().unwrap(), b"MAKER   TEST DISK       ");
        storage.pipe.packets.clear();
        let mut out = [0; 20 * SECTOR];
        storage.read(3, &mut out).unwrap();
        assert_eq!(out[..], storage.pipe.disk[3 * SECTOR..23 * SECTOR]);
        let commands: Vec<_> = storage.pipe.packets.iter().map(|packet| packet[15..].to_vec()).collect();
        let expected = [(3, 8), (11, 8), (19, 4)]
            .map(|(first, count)| [READ, 0, 0, 0, 0, first, 0, 0, count, 0, 0, 0, 0, 0, 0, 0].to_vec());
        assert_eq!(commands, expected);
        let tags: Vec<_> = storage.pipe.packets.iter().map(|packet| packet[4]).collect();
        assert!(tags.windows(2).all(|pair| pair[1] == pair[0] + 1));

        let data: Vec<u8> = (0..10 * SECTOR).map(|i| (i * 13) as u8 ^ 0xA5).collect();
        let before = storage.pipe.disk[8 * SECTOR..9 * SECTOR].to_vec();
        storage.write(9, &data).unwrap();
        assert_eq!(storage.pipe.disk[9 * SECTOR..19 * SECTOR], data);
        assert_eq!(storage.pipe.disk[8 * SECTOR..9 * SECTOR], before);
        assert_eq!(storage.pipe.recovered, 0);
    }

    #[test]
    fn nothing_is_asked_for_outside_the_disk() {
        let mut storage = open(Fault::None).unwrap();
        storage.pipe.packets.clear();
        let mut two = [0; 2 * SECTOR];
        for first in [BLOCKS as u64, BLOCKS as u64 - 1, u64::from(u32::MAX), u64::MAX] {
            assert_eq!(storage.read(first, &mut two), None);
            assert_eq!(storage.write(first, &two), None);
        }
        assert_eq!(storage.read(0, &mut []), None);
        assert_eq!(storage.read(0, &mut two[..100]), None);
        assert!(storage.pipe.packets.is_empty());
        for size in [0, 4096] {
            let mut device = Device::new(Fault::None);
            device.block_size = size;
            assert!(Storage::open(device).is_none_or(|mut storage| storage.read(0, &mut two).is_none()));
        }
    }

    #[test]
    fn a_wrong_answer_is_an_error() {
        for fault in [Fault::WrongSignature, Fault::WrongTag, Fault::Status(1), Fault::Status(2), Fault::ShortStatus] {
            assert!(open(fault).is_none(), "{fault:?}");
        }
        let mut sector = [0; SECTOR];
        for fault in [Fault::ShortData(16), Fault::MissesMore(128)] {
            let mut storage = open(Fault::None).unwrap();
            storage.pipe.fault = fault;
            assert_eq!(storage.read(0, &mut sector), None, "{fault:?}");
        }
        let mut storage = open(Fault::None).unwrap();
        storage.pipe.fault = Fault::MissesMore(128);
        assert_eq!(storage.write(0, &sector), None);
        storage.pipe.fault = Fault::ArrivesPadded(64);
        assert_eq!(storage.read(0, &mut sector), Some(()));
    }

    #[test]
    fn a_failed_command_is_tried_once_more_after_a_recovery() {
        for fault in [Fault::FailsOnce, Fault::StallsUntilRecovered] {
            let mut storage = open(Fault::None).unwrap();
            storage.pipe.fault = fault;
            let mut sector = [0; SECTOR];
            assert_eq!(storage.read(5, &mut sector), Some(()), "{fault:?}");
            assert_eq!(sector[..], storage.pipe.disk[5 * SECTOR..6 * SECTOR]);
            assert_eq!(storage.pipe.recovered, 1);
        }
        let mut storage = open(Fault::None).unwrap();
        storage.pipe.fault = Fault::Status(1);
        storage.pipe.packets.clear();
        assert_eq!(storage.read(5, &mut [0; SECTOR]), None);
        assert_eq!(storage.pipe.packets.len(), TRIES);
    }
}
