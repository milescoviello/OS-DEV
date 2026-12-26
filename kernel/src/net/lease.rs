use net::Address;
use net::dhcp::{CLIENT_PORT, Kind, LARGEST_MESSAGE, Lease, SERVER_PORT, read_message, write_message};
use net::wire::{Frame, Route};

use super::neighbours::Neighbours;
use super::{has_lease, mac, random_number, wait, with};
use crate::lock::TaskLock;
use crate::log;
use crate::task::sleep_ms;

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
    let (is_new, own, mask, gateway, name_server) = with(|network, _| {
        let settings = &mut network.wire.settings;
        let is_new = !settings.is_leased || settings.own != lease.address;
        settings.own = lease.address;
        settings.gateway = router.unwrap_or(Address([a, b, c, 1]));
        settings.mask = lease.mask.or(offer.mask).unwrap_or(settings.mask);
        settings.name_server = lease.name_server.or(offer.name_server).unwrap_or(settings.name_server);
        settings.is_leased = true;
        (is_new, settings.own, settings.mask, settings.gateway, settings.name_server)
    });
    if is_new {
        log!("[net] lease: ip {own}/{mask}  gw {gateway}  dns {name_server}");
    }
}

fn renew() -> Option<Lease> {
    let transaction = random_number();
    let offer = ask(transaction, None)?;
    let lease = ask(transaction, Some(&offer)).filter(|lease| lease.kind == Kind::Confirmed)?;
    use_lease(&lease, &offer);
    Some(lease)
}

static TURN: TaskLock<()> = TaskLock::new(());

pub fn get() -> Option<()> {
    let _turn = TURN.lock();
    if !has_lease() {
        renew()?;
    }
    Some(())
}

/// Another card has another address, and what is known about the neighbours may be about another network.
pub fn start_over() -> Option<()> {
    let _turn = TURN.lock();
    with(|network, _| {
        network.wire.settings.is_leased = false;
        network.wire.neighbours = Neighbours::new();
    });
    renew().map(|_| ())
}

/// A router that starts after the machine has no address for it yet, and one that gave an address wants to be asked again
/// before the time of the lease is over.
pub fn keep(came_late: fn()) {
    const TRY_AGAIN_MS: u64 = 5_000;
    const LONGEST_S: u32 = 24 * 60 * 60;
    const SHORTEST_S: u32 = 120;
    if !has_lease() {
        while get().is_none() {
            sleep_ms(TRY_AGAIN_MS);
        }
        came_late();
    }
    let mut seconds = SHORTEST_S;
    loop {
        sleep_ms(u64::from(seconds / 2) * 1000);
        let lease = renew();
        seconds = lease.and_then(|lease| lease.seconds).unwrap_or(SHORTEST_S).clamp(SHORTEST_S, LONGEST_S);
    }
}
