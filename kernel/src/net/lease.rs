use core::sync::atomic::{AtomicBool, Ordering::*};

use net::Address;
use net::dhcp::{CLIENT_PORT, Kind, LARGEST_MESSAGE, Lease, Question, SERVER_PORT, read_message, write_message};
use net::wire::{Frame, Marks, Route};

use super::neighbours::Neighbours;
use super::{has_lease, mac, random_number, wait, with};
use crate::lock::TaskLock;
use crate::log;
use crate::task::sleep_ms;
use crate::{cards, files};

const TRIES: u32 = 4;
const EACH_MS: u64 = 1500;
/// Two ends of a cable need up to 3 s to agree on a speed.
const TIME_FOR_CABLE_MS: u64 = 3500;
const KEPT_ADDRESS: &[u8] = b"/disk2/etc/osdev/address";

fn ask(transaction: u32, question: Question) -> Option<Lease> {
    let mut message = [0; LARGEST_MESSAGE];
    let len = write_message(&mut message, mac(), transaction, question);
    let route =
        Route { marks: Marks::USUAL, own_mac: mac(), own: Address::NONE, mac: [0xFF; 6], to: Address::EVERYONE };
    (0..TRIES).find_map(|_| {
        with(|network, _| {
            let number = network.wire.next_number();
            if let Some(frame) = Frame::udp(&route, number, CLIENT_PORT, SERVER_PORT, &message[..len]) {
                network.wire.send(Address::EVERYONE, &frame);
            }
        });
        wait(EACH_MS, |network, _| {
            let lease = read_message(&network.take_datagram(CLIENT_PORT)?.data, transaction)?;
            match question {
                Question::Address { .. } => lease.kind == Kind::Offer,
                Question::Offered(_) | Question::MayKeep(_) => matches!(lease.kind, Kind::Confirmed | Kind::Refused),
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
        keep_address(own);
    }
}

/// A look at a disk that is not there yet would settle that there is none.
static HAS_DISKS: AtomicBool = AtomicBool::new(false);

pub fn has_disks() -> bool {
    HAS_DISKS.load(Acquire)
}

pub fn disks_are_there() {
    HAS_DISKS.store(true, Release);
    let own = with(|network, _| network.wire.settings.is_leased.then_some(network.wire.settings.own));
    own.into_iter().for_each(keep_address);
}

fn keep_address(own: Address) {
    if has_disks() && kept_address() != Some(own) {
        // Only the development disk has the directory.
        let _ = files::write(KEPT_ADDRESS, &own.0);
    }
}

fn kept_address() -> Option<Address> {
    if !has_disks() {
        return None;
    }
    let mut address = [0; 4];
    let len = files::read_once(KEPT_ADDRESS, &mut address).ok()?;
    (len == address.len()).then_some(Address(address))
}

fn renew() -> Option<Lease> {
    let settings = with(|network, _| network.wire.settings);
    let own = settings.is_leased.then_some(settings.own);
    if let Some(own) = own {
        let answer = ask(random_number(), Question::MayKeep(own))?;
        if answer.kind == Kind::Confirmed {
            let lease = Lease { address: own, ..answer };
            let (router, mask, name_server) = (settings.gateway, settings.mask, settings.name_server);
            let before = Lease { router: Some(router), mask: Some(mask), name_server: Some(name_server), ..lease };
            use_lease(&lease, &before);
            return Some(lease);
        }
        log!("[net] the router takes the address {own} back");
    }
    let transaction = random_number();
    let offer = ask(transaction, Question::Address { before: own.or_else(kept_address) })?;
    let lease = ask(transaction, Question::Offered(&offer)).filter(|lease| lease.kind == Kind::Confirmed)?;
    use_lease(&lease, &offer);
    Some(lease)
}

static TURN: TaskLock<()> = TaskLock::new(());

pub fn get() -> Option<()> {
    if !cards::is_connected_within(TIME_FOR_CABLE_MS) {
        return None;
    }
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
            if cards::is_connected() {
                sleep_ms(TRY_AGAIN_MS);
            }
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
