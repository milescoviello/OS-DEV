mod boot;
mod card;
mod copying;
mod link;
mod registers;
mod requests;
mod rings;
mod setup;
mod traffic;

use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering::*};

use ::wifi::Address;
use ::wifi::firmware::Firmware;
use ::wifi::frames::Security;
use ::wifi::networks::Networks;

use card::{Card, Failure, Result};
use link::Link;
use registers::Registers;
use requests::{Request, Wanted};
use setup::Storage;

use crate::lock::TaskLock;
use crate::once::Once;
use crate::pci::{self, Device};
use crate::task::Task;
use crate::task::new::Plan;
use crate::{cards, files, log, net, task, timer};

pub use requests::ask;
pub use traffic::{receive, send};

const INTEL: u16 = 0x8086;
const CARDS: [u16; 2] = [0x08B1, 0x08B2];
const FIRMWARE: &[u8] = b"/disk2/lib/firmware/iwlwifi-7260-17.ucode";

struct State {
    says: &'static str,
    address: Address,
    joined: Option<(Vec<u8>, i8)>,
    networks: Networks,
}

static STATE: TaskLock<State> = TaskLock::new(State {
    says: "there is no wireless card",
    address: [0; 6],
    joined: None,
    networks: Networks::new(),
});
static TASK: AtomicPtr<Task> = AtomicPtr::new(null_mut());
static TELL: Once<fn()> = Once::new();
static IS_JOINED: AtomicBool = AtomicBool::new(false);

fn say(what: &'static str) {
    STATE.lock().says = what;
}

fn wake() {
    let task = TASK.load(Acquire);
    if !task.is_null() {
        // SAFETY: the task of the card is only set while it runs.
        unsafe { task::wake(task) };
    }
}

pub fn is_there() -> bool {
    !TASK.load(Acquire).is_null()
}

pub fn is_joined() -> bool {
    IS_JOINED.load(Relaxed)
}

pub fn address() -> Address {
    STATE.lock().address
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

struct Driver<'a> {
    card: Card,
    device: Device,
    firmware: Firmware<'a>,
    storage: Storage,
    wanted: Option<Wanted>,
}

impl Driver<'_> {
    fn scan(&mut self) -> Result<()> {
        say("looks for networks");
        let mut networks = Networks::new();
        setup::scan(&mut self.card, &self.firmware, &self.storage.channels, &mut networks)?;
        STATE.lock().networks = networks;
        say("is not connected");
        Ok(())
    }

    fn take_request(&mut self) -> Result<bool> {
        match requests::take() {
            None => return Ok(false),
            Some(Request::Scan) => self.scan()?,
            Some(Request::Join(wanted)) => self.wanted = Some(wanted),
            Some(Request::Leave) => self.wanted = None,
        }
        Ok(true)
    }

    fn join(&mut self) -> Result<Option<Link>> {
        let Some(wanted) = &self.wanted else { return Ok(None) };
        let network = STATE.lock().networks.best_named(&wanted.name).cloned().ok_or(Failure::NotHeard)?;
        say("connects");
        Link::join(&mut self.card, &self.firmware, &self.storage, &network, wanted.key).map(Some)
    }

    /// A request ends the connection, because the card has to start over for another one.
    fn stay(&mut self, link: &mut Link) -> Result<()> {
        const SIGNAL_EVERY_MS: u64 = 1000;
        const GAP_EVERY_MS: u64 = 20;
        let mut next_look = 0;
        while !requests::is_waiting() {
            self.card.look()?;
            while let Some(event) = self.card.next_event() {
                link.handle(&mut self.card, &event, &mut traffic::hand_over)?;
            }
            while link.may_send(&mut self.card)?
                && let Some(packet) = traffic::next_to_send()
            {
                link.send(&mut self.card, &packet)?;
            }
            if timer::ms() >= next_look {
                next_look = timer::ms() + SIGNAL_EVERY_MS;
                if let Some((_, signal)) = &mut STATE.lock().joined {
                    *signal = link.signal();
                }
            }
            let has_gaps = link.look_at_gaps(&mut self.card, &mut traffic::hand_over)?;
            self.card.sleep_until_news(if has_gaps { GAP_EVERY_MS } else { SIGNAL_EVERY_MS });
        }
        link.leave(&mut self.card);
        Ok(())
    }

    fn serve(&mut self) -> Result<()> {
        const IDLE_MS: u64 = 1000;
        self.scan()?;
        loop {
            if self.take_request()? {
                continue;
            }
            let Some(mut link) = self.join()? else {
                task::sleep_until_woken(IDLE_MS);
                continue;
            };
            let name = self.wanted.as_ref().map_or(Vec::new(), |wanted| wanted.name.clone());
            let (mode, width) = link.mode();
            log!("[wifi] connected to '{}' with {mode} at {width} MHz", name.escape_ascii());
            STATE.lock().joined = Some((name, link.signal()));
            say("is connected");
            IS_JOINED.store(true, Relaxed);
            let result = self.stay(&mut link);
            IS_JOINED.store(false, Relaxed);
            STATE.lock().joined = None;
            return result;
        }
    }

    /// A network that starts again itself can refuse the right password, and nobody may be near this machine to repeat it.
    fn run(&mut self) -> ! {
        const AGAIN_AFTER_MS: u64 = 5000;
        const LATER_MS: u64 = 60_000;
        loop {
            let result = self.serve();
            boot::power_down(&self.card);
            traffic::forget();
            if let Err(failure) = result {
                log!("[wifi] {failure}");
                say(match failure {
                    Failure::WrongPassword => "is not connected: the password is wrong",
                    Failure::Unsafe => "is not connected: only open networks and WPA2 with a password work",
                    Failure::RefusedByNetwork(_) => "is not connected: the network does not let this machine in",
                    _ => "lost the connection and tries again",
                });
                let is_refused =
                    matches!(failure, Failure::WrongPassword | Failure::Unsafe | Failure::RefusedByNetwork(_));
                task::sleep_until_woken(if is_refused { LATER_MS } else { AGAIN_AFTER_MS });
            }
            self.storage = start_until_it_works(&mut self.card, self.device, &self.firmware);
        }
    }
}

fn start_until_it_works(card: &mut Card, device: Device, firmware: &Firmware) -> Storage {
    const LONGEST_WAIT_MS: u64 = 60_000;
    let mut wait_ms = 1000;
    loop {
        match setup::start(card, device, firmware) {
            Ok(storage) => return storage,
            Err(failure) => log!("[wifi] {failure}, so it is switched off and on"),
        }
        say("does not start, and is tried again");
        boot::power_down(card);
        device.switch_off_and_on();
        task::sleep_ms(wait_ms);
        wait_ms = LONGEST_WAIT_MS.min(wait_ms * 2);
    }
}

fn start_card(device: Device) -> Result<()> {
    device.enable_registers();
    let start = device.memory_64(0).ok_or(Failure::Stuck("have registers"))?;
    // SAFETY: the card says that its registers are there, and it gets only addresses of buffers that stay.
    let registers = unsafe { Registers::new(start) };
    let mut card = Card::new(registers, device).ok_or(Failure::NoMemory)?;
    let Some(file) = read_firmware() else {
        say("the firmware is missing");
        log!("[wifi] an Intel 7260, but no firmware for it at {}", FIRMWARE.escape_ascii());
        return Ok(());
    };
    say("starts");
    let firmware = Firmware::read(&file).ok_or(Failure::Stuck("have a firmware file that is whole"))?;
    let storage = start_until_it_works(&mut card, device, &firmware);
    let [a, b, c, d, e, f] = storage.address;
    let count = storage.channels.len();
    log!("[wifi] Intel 7260 up, address {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}, {count} channels");
    STATE.lock().address = storage.address;
    Driver { card, device, firmware, storage, wanted: None }.run()
}

fn serve() {
    let Some(device) = CARDS.into_iter().find_map(|id| pci::find(INTEL, id)) else { return };
    TASK.store(task::current(), Release);
    if let Err(failure) = start_card(device) {
        log!("[wifi] {failure}");
        say("has stopped, and the log says why");
        device.keep_from_memory();
    }
    TASK.store(null_mut(), Release);
}

/// The cable is faster, so it is used whenever it is plugged in.
fn choose_card() {
    const EVERY_MS: u64 = 500;
    let mut has_address = true;
    loop {
        let is_other = cards::use_wifi(is_joined() && (requests::is_preferred() || !cards::has_cable()));
        if is_other || !has_address {
            has_address = net::lease::start_over().is_some();
            if has_address && let Some(tell) = TELL.done() {
                tell();
            }
        }
        task::sleep_ms(EVERY_MS);
    }
}

pub fn start(has_new_address: fn()) {
    const STACK_SIZE: u64 = 256 << 10;
    let plan = || Plan { stack_size: STACK_SIZE, ..Plan::KERNEL };
    if CARDS.into_iter().all(|id| pci::find(INTEL, id).is_none()) {
        return;
    }
    TELL.get(|| has_new_address);
    if !task::new::spawn(serve, plan()) || !task::new::spawn(choose_card, plan()) {
        log!("[wifi] no memory for its tasks");
    }
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let mut state = STATE.lock();
    match &state.joined {
        Some((name, signal)) => writeln!(out, "Wi-Fi: {} to {} at {signal} dBm", state.says, name.escape_ascii())?,
        None => writeln!(out, "Wi-Fi: {}", state.says)?,
    }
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
