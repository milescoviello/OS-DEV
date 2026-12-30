use net::Address;
use net::tftp::{self, FULL_BLOCK, LARGEST_REQUEST, Message};

use super::datagrams::{self, unused_port};
use super::wait;

const BLOCK_TRIES: u32 = 6;
const BLOCK_MS: u64 = 1000;

pub fn fetch_file(server: Address, name: &[u8], out: &mut [u8]) -> Option<usize> {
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
