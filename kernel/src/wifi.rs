mod boot;
mod card;
mod copying;
mod registers;
mod rings;
mod setup;

use alloc::vec::Vec;
use core::fmt::{self, Write};

use ::wifi::Address;
use ::wifi::firmware::Firmware;
use ::wifi::frames::Security;
use ::wifi::networks::Networks;

use card::{Card, Failure, Result};
use registers::Registers;

use crate::lock::TaskLock;
use crate::pci::{self, Device};
use crate::task::new::Plan;
use crate::{files, log, task};

const INTEL: u16 = 0x8086;
const CARDS: [u16; 2] = [0x08B1, 0x08B2];
const FIRMWARE: &[u8] = b"/disk2/lib/firmware/iwlwifi-7260-17.ucode";

struct State {
    says: &'static str,
    address: Address,
    networks: Networks,
}

static STATE: TaskLock<State> =
    TaskLock::new(State { says: "there is no wireless card", address: [0; 6], networks: Networks::new() });

fn say(what: &'static str) {
    STATE.lock().says = what;
}

fn read_firmware() -> Option<Vec<u8>> {
    let (status, path) = files::status(FIRMWARE, true).ok()?;
    let mut file = Vec::new();
    file.try_reserve_exact(status.size as usize).ok()?;
    file.resize(status.size as usize, 0);
    let mut done = 0;
    while done < file.len() {
        done += files::read_at(&path, done as u64, &mut file[done..]).ok().filter(|&len| len > 0)?;
    }
    Some(file)
}

fn run(device: Device) -> Result<()> {
    device.enable_registers();
    let start = device.memory_64(0).ok_or(Failure::Stuck("have registers"))?;
    // SAFETY: the card says that its registers are there, and it gets only addresses of buffers that stay.
    let registers = unsafe { Registers::new(start) };
    let mut card = Card::new(registers).ok_or(Failure::NoMemory)?;
    let Some(file) = read_firmware() else {
        say("the firmware is missing");
        log!("[wifi] an Intel 7260, but no firmware for it at {}", FIRMWARE.escape_ascii());
        return Ok(());
    };
    say("starts");
    let firmware = Firmware::read(&file).ok_or(Failure::Stuck("have a firmware file that is whole"))?;
    let storage = setup::start(&mut card, device, &firmware)?;
    let [a, b, c, d, e, f] = storage.address;
    let count = storage.channels.len();
    log!("[wifi] Intel 7260 up, address {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}, {count} channels");
    STATE.lock().address = storage.address;
    say("looks for networks");
    let mut networks = Networks::new();
    setup::scan(&mut card, &firmware, &storage.channels, &mut networks)?;
    log!("[wifi] {} networks", networks.strongest_first().len());
    STATE.lock().networks = networks;
    say("is not connected");
    boot::power_down(&card);
    Ok(())
}

fn serve() {
    let Some(device) = CARDS.into_iter().find_map(|id| pci::find(INTEL, id)) else { return };
    if let Err(failure) = run(device) {
        log!("[wifi] {failure}");
        say("has stopped, and the log says why");
        device.keep_from_memory();
    }
}

pub fn start() {
    const STACK_SIZE: u64 = 256 << 10;
    if !task::new::spawn(serve, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }) {
        log!("[wifi] no memory for its task");
    }
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let mut state = STATE.lock();
    writeln!(out, "Wi-Fi: {}", state.says)?;
    for network in state.networks.strongest_first() {
        let security = match network.security {
            Security::Open => "open",
            Security::Wpa2 => "WPA2",
            Security::Other => "other",
        };
        let name = network.name.escape_ascii();
        writeln!(out, "{:4} dBm  channel {:3}  {security:5}  {name}", network.signal, network.channel)?;
    }
    Ok(())
}
