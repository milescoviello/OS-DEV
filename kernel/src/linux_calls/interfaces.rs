use net::{Address, Mac};

use super::Arguments;
use super::addresses::{InternetAddress, internet_address};
use super::errors::*;
use crate::{cards, net as network, user};

const NAME: u64 = 0x8910;
const LIST: u64 = 0x8912;
const FLAGS: u64 = 0x8913;
const ADDRESS: u64 = 0x8915;
const BROADCAST: u64 = 0x8919;
const MASK: u64 = 0x891B;
const LARGEST_PACKET: u64 = 0x8921;
const HARDWARE_ADDRESS: u64 = 0x8927;
const INDEX: u64 = 0x8933;

const LONGEST_NAME: usize = 16;
const REQUEST_SIZE: usize = 40;

type Request = [u8; REQUEST_SIZE];

struct Interface {
    name: &'static [u8],
    index: u32,
    flags: u16,
    address: Address,
    mask: Address,
    largest_packet: u32,
    kind: u16,
    hardware: Mac,
}

fn all() -> impl Iterator<Item = Interface> {
    const IS_UP: u16 = 0x41;
    const IS_LOOPBACK: u16 = 0x08;
    const BROADCASTS: u16 = 0x1002;
    const ETHERNET: u16 = 1;
    const LOOPBACK: u16 = 772;
    let inside = Interface {
        name: b"lo",
        index: 1,
        flags: IS_UP | IS_LOOPBACK,
        address: Address([127, 0, 0, 1]),
        mask: Address([255, 0, 0, 0]),
        largest_packet: 65_536,
        kind: LOOPBACK,
        hardware: [0; 6],
    };
    let card = cards::is_there().then(|| Interface {
        name: b"eth0",
        index: 2,
        flags: IS_UP | BROADCASTS,
        address: network::own_address(),
        mask: network::mask(),
        largest_packet: 1500,
        kind: ETHERNET,
        hardware: network::mac(),
    });
    [inside].into_iter().chain(card)
}

impl Interface {
    fn has_address(&self) -> bool {
        self.address != Address::NONE
    }

    fn request(&self, content: &[u8]) -> Request {
        let mut request = [0; REQUEST_SIZE];
        request[..self.name.len()].copy_from_slice(self.name);
        request[LONGEST_NAME..LONGEST_NAME + content.len()].copy_from_slice(content);
        request
    }

    fn broadcast(&self) -> Address {
        let ones = self.address.0.iter().zip(self.mask.0);
        let mut bytes = [0; 4];
        bytes.iter_mut().zip(ones).for_each(|(byte, (own, mask))| *byte = own | !mask);
        Address(bytes)
    }

    fn answer(&self, request: u64) -> Request {
        let place = |address: Address| -> InternetAddress { internet_address((address, 0)) };
        match request {
            FLAGS => self.request(&self.flags.to_le_bytes()),
            ADDRESS => self.request(&place(self.address)),
            BROADCAST => self.request(&place(self.broadcast())),
            MASK => self.request(&place(self.mask)),
            LARGEST_PACKET => self.request(&self.largest_packet.to_le_bytes()),
            HARDWARE_ADDRESS => self.request(&[&self.kind.to_le_bytes()[..], &self.hardware].concat()),
            _ => self.request(&self.index.to_le_bytes()),
        }
    }
}

fn list(a: &Arguments) -> Result<(), Errno> {
    let [room, start]: [u64; 2] = a.read(2)?;
    let room = room as u32 as usize / REQUEST_SIZE;
    let mut count = 0;
    for interface in all().filter(Interface::has_address) {
        if start != 0 && count < room {
            let request = interface.request(&internet_address((interface.address, 0)));
            user::write(start + (count * REQUEST_SIZE) as u64, &request).then_some(()).ok_or(EFAULT)?;
        }
        count += usize::from(start == 0 || count < room);
    }
    a.write(2, (count * REQUEST_SIZE) as i32)
}

pub fn control(a: &Arguments, request: u64) -> Result<(), Errno> {
    if request == LIST {
        return list(a);
    }
    if ![NAME, FLAGS, ADDRESS, BROADCAST, MASK, LARGEST_PACKET, HARDWARE_ADDRESS, INDEX].contains(&request) {
        return Err(ENOTTY);
    }
    let asked: Request = a.read(2)?;
    let (name, content) = asked.split_at(LONGEST_NAME);
    let name = name.split(|&byte| byte == 0).next().unwrap_or(name);
    let index = u32::from_le_bytes([content[0], content[1], content[2], content[3]]);
    let is_it = |interface: &Interface| if request == NAME { interface.index == index } else { interface.name == name };
    let interface = all().find(is_it).ok_or(ENODEV)?;
    if [ADDRESS, BROADCAST, MASK].contains(&request) && !interface.has_address() {
        return Err(EADDRNOTAVAIL);
    }
    a.write(2, interface.answer(request))
}
