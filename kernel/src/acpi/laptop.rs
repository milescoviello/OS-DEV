use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::*};

use acpi::{Data, Kind, State};

use super::controller::Controller;
use super::host::Hardware;
use super::{firmware, power_off, tables};
use crate::cpu;
use crate::display::backlight::Backlight;
use crate::lock::Lock;
use crate::log;
use crate::port::Port;
use crate::task::{self, new::Plan};
use crate::timer::{self, poll};

const LOOK_AGAIN_MS: u64 = 100;
const REFRESH_MS: u64 = 5000;
const STACK_SIZE: u64 = 512 * 1024;

const CONTROLLER: &str = "PNP0C09";
const LID: &str = "PNP0C0D";
const POWER_BUTTON: &str = "PNP0C0C";
const CHARGER: &str = "ACPI0003";
const BATTERY: &str = "PNP0C0A";

const EMBEDDED_CONTROLLER: u64 = 3;
const IS_CONNECTED: u64 = 1;
const HAS_CHANGED: u64 = 0x80;
const BRIGHTER: u64 = 0x86;
const DARKER: u64 = 0x87;

const NOTHING: u32 = u32::MAX;

#[derive(Clone, Default)]
pub struct Battery {
    pub name: String,
    pub is_present: bool,
    pub is_in_watts: bool,
    pub designed: u64,
    pub full: u64,
    pub designed_voltage: u64,
    pub state: u64,
    pub rate: u64,
    pub left: u64,
    pub voltage: u64,
    pub model: String,
    pub serial: String,
    pub technology: String,
    pub maker: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brightness {
    pub now: u32,
    pub most: u32,
    pub is_native: bool,
}

enum Screen {
    Native(Backlight),
    Firmware { path: String, levels: Vec<u64> },
}

#[derive(Clone, Default)]
pub struct Facts {
    pub is_lid_open: Option<bool>,
    pub has_charger: Option<bool>,
    pub batteries: Vec<Battery>,
    pub zones: Vec<(String, i64)>,
    pub brightness: Option<Brightness>,
}

struct Laptop {
    state: State<'static>,
    hardware: Hardware,
    controller: Option<String>,
    lid: Option<String>,
    buttons: Vec<String>,
    charger: Option<String>,
    batteries: Vec<String>,
    zones: Vec<String>,
    keys_of_screen: Vec<String>,
    screen: Option<Screen>,
    level_before_lid: Option<u32>,
    started_at: u64,
    facts: Facts,
}

static FACTS: Lock<Option<Facts>> = Lock::new(None);
static WANTED_BRIGHTNESS: AtomicU32 = AtomicU32::new(NOTHING);

/// The firmware packs three letters and four digits into 32 bits, the first byte highest.
fn packed(id: &str) -> Option<u64> {
    let bytes = id.as_bytes();
    let letters = bytes.get(..3)?.iter().fold(0u16, |all, &letter| all << 5 | u16::from(letter & 0x1F));
    let digits = u16::from_str_radix(id.get(3..)?, 16).ok()?;
    let [a, b] = letters.to_be_bytes();
    let [c, d] = digits.to_be_bytes();
    Some(u32::from_le_bytes([a, b, c, d]).into())
}

fn is_id(data: &Data, id: &str) -> bool {
    match data {
        Data::Integer(value) => packed(id) == Some(*value),
        Data::Text(text) => text == id,
        parts => parts.parts().iter().any(|part| is_id(part, id)),
    }
}

fn ports_in(resources: &[u8]) -> Option<[u16; 2]> {
    const LARGE: u8 = 0x80;
    const PORTS: u8 = 8;
    const FIXED_PORTS: u8 = 9;
    let mut found = [None; 2];
    let mut rest = resources;
    while let [tag, more @ ..] = rest {
        let (len, start) = if tag & LARGE != 0 {
            (usize::from(u16::from_le_bytes(*more.first_chunk()?)), 2)
        } else {
            (usize::from(tag & 7), 0)
        };
        let body = more.get(start..start + len)?;
        let first = match tag >> 3 {
            PORTS => body.get(1..3),
            FIXED_PORTS => body.get(..2),
            _ => None,
        };
        if let (Some(&[low, high]), Some(place)) = (first, found.iter_mut().find(|place| place.is_none())) {
            *place = Some(u16::from_le_bytes([low, high]));
        }
        rest = &more[start + len..];
    }
    let [first, second] = found;
    Some([first?, second?])
}

fn text_of(data: Option<&Data>) -> String {
    match data {
        Some(Data::Text(text)) => text.trim().into(),
        Some(Data::Buffer(bytes)) => {
            let len = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..len]).trim().into()
        }
        _ => String::new(),
    }
}

/// Some batteries say that they do not know, with all bits set.
fn known(data: Option<&Data>) -> u64 {
    data.and_then(Data::integer).filter(|&value| value < 0xFFFF_FFFF).unwrap_or(0)
}

impl Laptop {
    fn new() -> Self {
        Self {
            state: State::new(),
            hardware: Hardware::default(),
            controller: None,
            lid: None,
            buttons: Vec::new(),
            charger: None,
            batteries: Vec::new(),
            zones: Vec::new(),
            keys_of_screen: Vec::new(),
            screen: None,
            level_before_lid: None,
            started_at: 0,
            facts: Facts::default(),
        }
    }

    fn load(&mut self) {
        for (name, table) in tables().filter(|(name, _)| name == "DSDT" || name.starts_with("SSDT")) {
            if let Err(error) = self.state.load(table, &mut self.hardware) {
                log!("[acpi] a part of {name} was left out: {error:?}");
            }
        }
    }

    fn call(&mut self, path: &str, arguments: &[Data]) -> Option<Data> {
        match self.state.call(path, arguments, &mut self.hardware) {
            Ok(data) => Some(data),
            Err(error) => {
                log!("[acpi] {path}: {error:?}");
                None
            }
        }
    }

    fn inside(&mut self, device: &str, name: &str, arguments: &[Data]) -> Option<Data> {
        let path = format!("{device}.{name}");
        self.state.has(&path).then(|| self.call(&path, arguments)).flatten()
    }

    fn find(&mut self, id: &str) -> Vec<String> {
        let mut devices = self.state.devices();
        devices.retain(|device| {
            ["_HID", "_CID"].into_iter().any(|name| self.inside(device, name, &[]).is_some_and(|own| is_id(&own, id)))
        });
        devices
    }

    fn start_controller(&mut self) {
        let Some(controller) = self.find(CONTROLLER).pop() else { return };
        let ports = match self.inside(&controller, "_CRS", &[]) {
            Some(Data::Buffer(resources)) => ports_in(&resources),
            _ => None,
        };
        let Some(ports) = ports else { return log!("[acpi] {controller} does not say its ports") };
        self.hardware.controller = Some(Controller::new(ports));
        log!("[acpi] the controller {controller} is at ports {:#x} and {:#x}", ports[0], ports[1]);
        self.inside(&controller, "_REG", &[Data::Integer(EMBEDDED_CONTROLLER), Data::Integer(IS_CONNECTED)]);
        self.controller = Some(controller);
    }

    fn start(&mut self) {
        self.load();
        turn_on_events();
        self.start_controller();
        self.lid = self.find(LID).pop();
        self.buttons = self.find(POWER_BUTTON);
        self.charger = self.find(CHARGER).pop();
        self.batteries = self.find(BATTERY);
        // A laptop can stand still for 170 ms while its firmware answers, so the sensor of the processor is better.
        if processor_temperature().is_none() {
            self.zones = self.state.places(Kind::ThermalZone);
            self.zones.retain(|zone| self.state.has(&format!("{zone}._TMP")));
        }
        self.keys_of_screen = self.state.devices();
        self.keys_of_screen.retain(|device| self.state.has(&format!("{device}._BCM")));
        self.find_screen();
        self.refresh();
        let Facts { is_lid_open, has_charger, batteries, zones, brightness } = &self.facts;
        log!(
            "[ ok ] ACPI: charger {has_charger:?}, lid open {is_lid_open:?}, {} of {} batteries, {} temperatures, \
             brightness {:?}",
            batteries.iter().filter(|battery| battery.is_present).count(),
            batteries.len(),
            zones.len() + usize::from(processor_temperature().is_some()),
            brightness.map(|brightness| (brightness.now, brightness.most))
        );
    }

    fn find_screen(&mut self) {
        if let Some(backlight) = Backlight::find() {
            self.facts.brightness = Some(Brightness { now: backlight.level(), most: backlight.most, is_native: true });
            self.screen = Some(Screen::Native(backlight));
            return;
        }
        let Some(path) = self.keys_of_screen.first().cloned() else { return };
        let Some(answer) = self.inside(&path, "_BCL", &[]) else { return };
        // The first two are those that the firmware takes with a charger and without.
        let mut levels: Vec<u64> = answer.parts().iter().skip(2).filter_map(Data::integer).collect();
        levels.sort_unstable();
        levels.dedup();
        let now = self.inside(&path, "_BQC", &[]).and_then(|now| now.integer()).unwrap_or(0);
        if levels.len() > 1 {
            let now = levels.iter().filter(|&&level| level < now).count() as u32;
            self.facts.brightness = Some(Brightness { now, most: levels.len() as u32 - 1, is_native: false });
            self.screen = Some(Screen::Firmware { path, levels });
        }
    }

    fn set_brightness(&mut self, level: u32) {
        let Some(brightness) = &mut self.facts.brightness else { return };
        brightness.now = level.min(brightness.most);
        let index = brightness.now as usize;
        let (path, level) = match &self.screen {
            Some(Screen::Native(backlight)) => return backlight.set(brightness.now),
            Some(Screen::Firmware { path, levels }) => (path.clone(), levels[index]),
            None => return,
        };
        self.inside(&path, "_BCM", &[Data::Integer(level)]);
    }

    fn step_brightness(&mut self, is_up: bool) {
        const STEPS: u32 = 10;
        let Some(Brightness { now, most, .. }) = self.facts.brightness else { return };
        let step = most.div_ceil(STEPS);
        self.set_brightness(if is_up { now + step } else { now.saturating_sub(step).max(step.min(now)) });
    }

    fn follow_lid(&mut self, is_open: bool) {
        if !is_open {
            self.level_before_lid = self.facts.brightness.map(|brightness| brightness.now);
            self.set_brightness(0);
        } else if let Some(level) = self.level_before_lid.take() {
            self.set_brightness(level);
        }
    }

    fn read_battery(&mut self, path: &str) -> Battery {
        const IS_PRESENT: u64 = 1 << 4;
        let mut battery = Battery { name: path.rsplit('.').next().unwrap_or(path).into(), ..Battery::default() };
        let status = self.inside(path, "_STA", &[]).and_then(|status| status.integer()).unwrap_or(IS_PRESENT);
        battery.is_present = status & IS_PRESENT != 0;
        if !battery.is_present {
            return battery;
        }
        // The newer list has two more numbers in front, and the count of the times that the battery was charged.
        let about = self.inside(path, "_BIF", &[]).map(|about| (about, 0, 9));
        let about = about.or_else(|| self.inside(path, "_BIX", &[]).map(|about| (about, 1, 16)));
        if let Some((about, first, names)) = about {
            let parts = about.parts();
            battery.is_in_watts = known(parts.get(first)) == 0;
            battery.designed = known(parts.get(first + 1));
            battery.full = known(parts.get(first + 2));
            battery.designed_voltage = known(parts.get(first + 4));
            battery.model = text_of(parts.get(names));
            battery.serial = text_of(parts.get(names + 1));
            battery.technology = text_of(parts.get(names + 2));
            battery.maker = text_of(parts.get(names + 3));
        }
        if let Some(status) = self.inside(path, "_BST", &[]) {
            let parts = status.parts();
            [battery.state, battery.rate, battery.left, battery.voltage] =
                core::array::from_fn(|index| known(parts.get(index)));
        }
        battery
    }

    fn refresh(&mut self) {
        if let Some(lid) = self.lid.clone() {
            self.facts.is_lid_open =
                self.inside(&lid, "_LID", &[]).and_then(|open| open.integer()).map(|open| open != 0);
        }
        if let Some(charger) = self.charger.clone() {
            self.facts.has_charger =
                self.inside(&charger, "_PSR", &[]).and_then(|own| own.integer()).map(|own| own != 0);
        }
        self.facts.batteries = self.batteries.clone().iter().map(|path| self.read_battery(path)).collect();
        const TENTHS_AT_FREEZING: i64 = 2732;
        self.facts.zones = self
            .zones
            .clone()
            .iter()
            .filter_map(|zone| {
                let tenths = self.inside(zone, "_TMP", &[])?.integer()?;
                let name = zone.rsplit('.').next().unwrap_or(zone);
                Some((name.into(), (tenths as i64 - TENTHS_AT_FREEZING) * 100))
            })
            .collect();
        self.publish();
    }

    fn publish(&self) {
        *FACTS.lock() = Some(self.facts.clone());
    }

    /// One event of the controller can stand for several things, so its method says what happened.
    fn look_for_events(&mut self) -> bool {
        const MOST_AT_ONCE: usize = 16;
        let Some(controller) = self.controller.clone() else { return false };
        for _ in 0..MOST_AT_ONCE {
            let event = self.hardware.controller.as_ref().and_then(Controller::next_event);
            let Some(event) = event else { break };
            self.inside(&controller, &format!("_Q{event:02X}"), &[]);
        }
        let notices = self.hardware.take_notices();
        for (path, value) in &notices {
            if value == &HAS_CHANGED && self.buttons.contains(path) {
                self.press_power_button();
            }
            if self.keys_of_screen.contains(path) && matches!(*value, BRIGHTER | DARKER) {
                self.step_brightness(*value == BRIGHTER);
            }
        }
        !notices.is_empty()
    }

    /// The controller can still have the press that turned the machine on.
    fn press_power_button(&self) {
        const OLD_NEWS_MS: u64 = 3000;
        if timer::ms() - self.started_at < OLD_NEWS_MS {
            return log!("[acpi] a press of the power button from before the start does not count");
        }
        log!("[acpi] the power button was pressed: the system turns the machine off");
        power_off()
    }

    fn serve(&mut self) -> ! {
        self.started_at = timer::ms();
        let mut refresh_at = timer::ms() + REFRESH_MS;
        loop {
            task::sleep_ms(LOOK_AGAIN_MS);
            if was_power_button_pressed() {
                self.press_power_button();
            }
            let wanted = WANTED_BRIGHTNESS.swap(NOTHING, Relaxed);
            if wanted != NOTHING {
                self.set_brightness(wanted);
            }
            let has_news = self.look_for_events() || wanted != NOTHING;
            if has_news || timer::ms() >= refresh_at {
                self.report_changes();
                refresh_at = timer::ms() + REFRESH_MS;
            }
        }
    }

    fn report_changes(&mut self) {
        let before = (self.facts.is_lid_open, self.facts.has_charger);
        self.refresh();
        let Facts { is_lid_open, has_charger, .. } = self.facts;
        if is_lid_open != before.0 {
            log!("[acpi] the lid is {}", if is_lid_open == Some(true) { "open" } else { "closed" });
            self.follow_lid(is_lid_open == Some(true));
            self.publish();
        }
        if has_charger != before.1 {
            log!("[acpi] the charger is {}", if has_charger == Some(true) { "connected" } else { "gone" });
        }
    }
}

const POWER_BUTTON_EVENT: u16 = 1 << 8;

fn event_ports() -> Option<(Port<u16>, Port<u16>)> {
    let fixed = &firmware()?.fixed;
    let (events, len) = (fixed.events, u16::from(fixed.events_len));
    // SAFETY: the firmware says that its events are here, and only this task uses them.
    (events != 0 && len >= 4).then(|| unsafe { (Port::new(events), Port::new(events + len / 2)) })
}

/// Until the firmware is told, it answers the power button and the keys of a laptop itself.
fn turn_on_events() {
    const TELLS_SYSTEM: u16 = 1 << 0;
    const MOST_MS: u64 = 1000;
    let Some(firmware) = firmware() else { return };
    let fixed = &firmware.fixed;
    let [control, _] = fixed.power_controls;
    if control != 0 {
        // SAFETY: the firmware says that its settings are here.
        let control = unsafe { Port::<u16>::new(control) };
        if control.read() & TELLS_SYSTEM == 0 && fixed.command != 0 && fixed.turn_on != 0 {
            // SAFETY: the firmware waits for this command at this port.
            unsafe { Port::<u8>::new(fixed.command) }.write(fixed.turn_on);
            if poll(MOST_MS, || (control.read() & TELLS_SYSTEM != 0).then_some(())).is_none() {
                return log!("[acpi] the firmware keeps its events for itself");
            }
        }
    }
    if let Some((status, enabled)) = event_ports() {
        status.write(POWER_BUTTON_EVENT);
        enabled.write(enabled.read() | POWER_BUTTON_EVENT);
    }
}

fn was_power_button_pressed() -> bool {
    let Some((status, _)) = event_ports() else { return false };
    let is_pressed = status.read() & POWER_BUTTON_EVENT != 0;
    if is_pressed {
        status.write(POWER_BUTTON_EVENT);
    }
    is_pressed
}

fn run() {
    let mut laptop = Laptop::new();
    laptop.start();
    laptop.serve()
}

pub fn start() {
    if firmware().is_some() {
        task::new::spawn(run, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL });
    }
}

pub fn charge() -> Option<(u64, bool)> {
    const CHARGES: u64 = 1 << 1;
    let facts = FACTS.lock();
    let battery = facts.as_ref()?.batteries.iter().find(|battery| battery.is_present)?;
    let full = if battery.full == 0 { battery.designed } else { battery.full };
    Some(((battery.left * 100).checked_div(full)?.min(100), battery.state & CHARGES != 0))
}

pub fn facts() -> Facts {
    FACTS.lock().clone().unwrap_or_default()
}

pub fn ask_for_brightness(level: u32) {
    WANTED_BRIGHTNESS.store(level, Relaxed);
}

/// The sensor in Intel's processors counts down from the highest temperature that they allow.
pub fn processor_temperature() -> Option<i64> {
    const POWER_LEAF: u32 = 6;
    const HAS_SENSOR: u32 = 1 << 6;
    const PACKAGE_STATUS: u32 = 0x1B1;
    const LIMITS: u32 = 0x1A2;
    let has_leaf = core::arch::x86_64::__cpuid(0).eax >= POWER_LEAF;
    if !has_leaf || core::arch::x86_64::__cpuid(POWER_LEAF).eax & HAS_SENSOR == 0 {
        return None;
    }
    // SAFETY: a processor with this sensor has both registers.
    let (status, limits) = unsafe { (cpu::read_register(PACKAGE_STATUS), cpu::read_register(LIMITS)) };
    Some(((limits >> 16 & 0xFF) as i64 - (status >> 16 & 0x7F) as i64) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_packed_like_the_firmware_does() {
        assert_eq!(packed("PNP0C09"), Some(0x090C_D041));
        assert!(is_id(&Data::Integer(0x0A0C_D041), BATTERY) && is_id(&Data::Text("ACPI0003".into()), CHARGER));
        assert!(is_id(&Data::Package(alloc::vec![Data::Text("OTHER".into()), Data::Integer(0x0D0C_D041)]), LID));
        assert!(!is_id(&Data::Integer(0), LID));
    }

    #[test]
    fn the_ports_of_a_controller_are_in_its_resources() {
        let resources = [0x47, 1, 0x30, 9, 0x30, 9, 0, 1, 0x47, 1, 0x34, 9, 0x34, 9, 0, 1, 0x79, 0];
        assert_eq!(ports_in(&resources), Some([0x930, 0x934]));
        assert_eq!(ports_in(&[0x4B, 0x62, 0, 1, 0x4B, 0x66, 0, 1, 0x79, 0]), Some([0x62, 0x66]));
        assert_eq!(ports_in(&[0x47, 1, 0x30]), None);
        assert_eq!(ports_in(&[0x79, 0]), None);
    }
}
