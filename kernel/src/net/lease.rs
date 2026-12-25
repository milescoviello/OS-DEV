use core::ffi::c_int;

use capi::export;
use net::Address;
use net::dhcp::{CLIENT_PORT, Kind, LARGEST_MESSAGE, Lease, SERVER_PORT, read_message, write_message};
use net::wire::{Frame, Route};

use super::{mac, random_number, wait, with};
use crate::log;

const TRIES: u32 = 4;
const EACH_MS: u64 = 1500;

fn ask(transaction: u32, offer: Option<&Lease>) -> Option<Lease> {
    let mut message = [0; LARGEST_MESSAGE];
    let len = write_message(&mut message, mac(), transaction, offer);
    let route = Route { own_mac: mac(), own: Address::NONE, mac: [0xFF; 6], to: Address::EVERYONE };
    (0..TRIES).find_map(|_| {
        with(|network, _| {
            let number = network.wire.next_number();
            if let Some(frame) = Frame::udp(&route, number, CLIENT_PORT, SERVER_PORT, &message[..len]) {
                network.wire.send(Address::EVERYONE, &frame);
            }
        });
        wait(EACH_MS, |network, _| {
            let lease = read_message(&network.take_datagram(CLIENT_PORT)?.data, transaction)?;
            match offer {
                None => lease.kind == Kind::Offer,
                Some(_) => matches!(lease.kind, Kind::Confirmed | Kind::Refused),
            }
            .then_some(lease)
        })
    })
}

fn use_lease(lease: &Lease, offer: &Lease) {
    let Address([a, b, c, _]) = lease.address;
    let router = lease.router.or(offer.router);
    if router.is_none() {
        log!("[net] the lease names no router, so {a}.{b}.{c}.1 is taken for it");
    }
    let (own, mask, gateway, name_server) = with(|network, _| {
        let settings = &mut network.wire.settings;
        settings.own = lease.address;
        settings.gateway = router.unwrap_or(Address([a, b, c, 1]));
        settings.mask = lease.mask.or(offer.mask).unwrap_or(settings.mask);
        settings.name_server = lease.name_server.or(offer.name_server).unwrap_or(settings.name_server);
        settings.is_leased = true;
        (settings.own, settings.mask, settings.gateway, settings.name_server)
    });
    log!("[net] lease: ip {own}/{mask}  gw {gateway}  dns {name_server}");
}

pub fn get() -> Option<()> {
    let transaction = random_number();
    let offer = ask(transaction, None)?;
    let lease = ask(transaction, Some(&offer)).filter(|lease| lease.kind == Kind::Confirmed)?;
    use_lease(&lease, &offer);
    Some(())
}

export! {
    fn net_dhcp() -> c_int { if get().is_some() { 0 } else { -1 } }
}
