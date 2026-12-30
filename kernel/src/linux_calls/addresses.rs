use core::ffi::c_int;

use net::Address;

use super::Arguments;
use super::errors::*;
use crate::descriptors::options::ONLY_6;
use crate::descriptors::socket_programs as own;
use crate::net::Place;
use crate::user;

const NO_FAMILY: u16 = 0;
pub const INTERNET: u16 = 2;
pub const INTERNET_6: u16 = 10;
const LEN: usize = 16;
const LEN_6: usize = 28;
/// The last field came later, and Linux still takes addresses without it.
const LEAST_6: usize = 24;

pub type InternetAddress = [u8; LEN];

pub fn internet_address((Address([a, b, c, d]), port): Place) -> InternetAddress {
    let ([family, _], [high, low]) = (INTERNET.to_le_bytes(), port.to_be_bytes());
    [family, 0, high, low, a, b, c, d, 0, 0, 0, 0, 0, 0, 0, 0]
}

pub struct Shown {
    bytes: [u8; LEN_6],
    len: usize,
}

impl Shown {
    pub fn to_owner_of(number: c_int, place: Place) -> Self {
        let mut bytes = [0; LEN_6];
        if own::family(number) != Some(INTERNET_6.into()) {
            bytes[..LEN].copy_from_slice(&internet_address(place));
            return Self { bytes, len: LEN };
        }
        bytes[..2].copy_from_slice(&INTERNET_6.to_le_bytes());
        bytes[2..4].copy_from_slice(&place.1.to_be_bytes());
        bytes[8..24].copy_from_slice(&place.0.to_6());
        Self { bytes, len: LEN_6 }
    }

    pub fn write(&self, address: u64, room: usize) -> Result<c_int, Errno> {
        user::write(address, &self.bytes[..self.len.min(room)]).then_some(()).ok_or(EFAULT)?;
        Ok(self.len as c_int)
    }

    pub fn write_with_len(&self, a: &Arguments, at: usize) -> Result<(), Errno> {
        let room = usize::try_from(a.read::<c_int>(at + 1)?).map_err(|_| EINVAL)?;
        a.write(at + 1, self.write(a.word(at), room)?)
    }
}

pub fn least_len(family: c_int) -> usize {
    match u16::try_from(family) {
        Ok(INTERNET) => LEN,
        Ok(INTERNET_6) => LEAST_6,
        _ => size_of::<u16>(),
    }
}

pub fn read(number: c_int, address: u64, len: usize) -> Result<Option<Place>, Errno> {
    let own = own::family(number).ok_or(EBADF)?;
    let mut bytes = [0; LEN_6];
    let given = len.min(LEN_6);
    if len < size_of::<u16>() {
        return Err(EINVAL);
    }
    user::read(address, &mut bytes[..given]).then_some(()).ok_or(EFAULT)?;
    let [a, b, c, d, rest @ ..] = bytes;
    let (family, port) = (u16::from_le_bytes([a, b]), u16::from_be_bytes([c, d]));
    let family = if family == NO_FAMILY { own } else { family.into() };
    if family != own && (own, family) != (INTERNET_6.into(), INTERNET.into()) {
        return Err(EAFNOSUPPORT);
    }
    if given < least_len(family) {
        return Err(EINVAL);
    }
    let address = if family == c_int::from(INTERNET) {
        rest.first_chunk().map(|&address| Address(address)).filter(|address| !address.is_of_6())
    } else {
        rest[4..].first_chunk().and_then(|&address| Address::from_6(address))
    };
    let is_allowed = |address: &Address| address.is_of_6() || !own::is_flag_set(number, ONLY_6.0, ONLY_6.1);
    Ok(address.filter(is_allowed).map(|address| (address, port)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_the_port_the_other_way_round() {
        assert_eq!(internet_address((Address([10, 0, 2, 3]), 53))[..8], [2, 0, 0, 53, 10, 0, 2, 3]);
    }
}
