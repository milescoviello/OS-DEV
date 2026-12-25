use core::ffi::{c_char, c_int, c_long, c_void};

use capi::export;
use capi::memory::{text, zeroed};
use net::Address;
use net::tftp::{self, FULL_BLOCK, LARGEST_REQUEST, Message};

use super::datagrams::{self, unused_port};
use super::{names, settings, wait};
use crate::timer::clock_chip;

const BLOCK_TRIES: u32 = 6;
const BLOCK_MS: u64 = 1000;

fn fetch_file(server: Address, name: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut request = [0; LARGEST_REQUEST];
    let len = tftp::write_request(&mut request, name)?;
    let own_port = unused_port();
    let (mut server_port, mut last, mut total, mut tries) = (None, 0u16, 0, 0);
    loop {
        match server_port {
            None => datagrams::send(server, tftp::PORT, own_port, &request[..len])?,
            Some(port) => datagrams::send(server, port, own_port, &tftp::acknowledge(last))?,
        }
        let datagram = wait(BLOCK_MS, |network, _| {
            let datagram = network.take_datagram(own_port)?;
            let is_ours = datagram.from == server && server_port.is_none_or(|port| port == datagram.from_port);
            is_ours.then_some(datagram)
        });
        let Some(datagram) = datagram else {
            tries += 1;
            if tries > BLOCK_TRIES {
                return None;
            }
            continue;
        };
        match tftp::read(&datagram.data) {
            Some(Message::Data { block, data }) if block == last.wrapping_add(1) => {
                out.get_mut(total..total + data.len())?.copy_from_slice(data);
                (total, last, tries) = (total + data.len(), block, 0);
                server_port = Some(datagram.from_port);
                if data.len() < FULL_BLOCK {
                    datagrams::send(server, datagram.from_port, own_port, &tftp::acknowledge(last))?;
                    return Some(total);
                }
            }
            Some(Message::Error) => return None,
            _ => {}
        }
    }
}

fn set_clock() -> Option<()> {
    const PORT: u16 = 123;
    const ASKS_AS_VERSION_4: u8 = 0x23;
    const SECONDS_SENT: usize = 40;
    const FROM_1900_TO_1970: u32 = 2_208_988_800;
    let mut question = [0; 48];
    question[0] = ASKS_AS_VERSION_4;
    let server = names::find(b"pool.ntp.org")?;
    let seconds = datagrams::ask(server, PORT, &question, 2, 2000, |answer| {
        let seconds = answer.get(SECONDS_SENT..).filter(|_| answer.len() >= question.len())?.first_chunk()?;
        u32::from_be_bytes(*seconds).checked_sub(FROM_1900_TO_1970)
    })?;
    clock_chip::set(seconds);
    Some(())
}

export! {
    fn net_sntp() -> c_int { if set_clock().is_some() { 0 } else { -1 } }
}

export! {
    unsafe fn net_tftp_get(name: *const c_char, out: *mut c_void, max: u32) -> c_long {
        let server = settings(|settings| settings.gateway);
        fetch_file(server, text(name), zeroed(out.cast(), max as usize)).map_or(-1, |len| len as c_long)
    }
}
