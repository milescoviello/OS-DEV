use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::tree::{Item, Kind, items};
use super::window::Window;
use crate::acpi::laptop::{self, Battery, Facts};
use crate::camera;

const CHARGER: &str = "AC";
const SCREEN: &str = "acpi_video0";
const NATIVE_SCREEN: &str = "intel_backlight";
const PROCESSOR: &str = "x86_pkg_temp";
const CAMERA_NUMBER: &str = "81:0";

const BATTERY_FILES: [&str; 11] = [
    "capacity",
    "manufacturer",
    "model_name",
    "present",
    "scope",
    "serial_number",
    "status",
    "technology",
    "type",
    "voltage_min_design",
    "voltage_now",
];
const IN_WATTS: [&str; 4] = ["energy_full", "energy_full_design", "energy_now", "power_now"];
const IN_AMPERES: [&str; 4] = ["charge_full", "charge_full_design", "charge_now", "current_now"];

fn zones(facts: &Facts) -> Vec<(String, i64)> {
    let processor = laptop::processor_temperature().map(|temperature| (PROCESSOR.into(), temperature));
    facts.zones.iter().cloned().chain(processor).collect()
}

fn screen(facts: &Facts) -> Option<&'static str> {
    facts.brightness.map(|brightness| if brightness.is_native { NATIVE_SCREEN } else { SCREEN })
}

fn battery<'a>(facts: &'a Facts, name: &str) -> Option<&'a Battery> {
    facts.batteries.iter().find(|battery| battery.name == name)
}

fn zone_of(facts: &Facts, name: &str) -> Option<(String, i64)> {
    zones(facts).into_iter().nth(name.strip_prefix("thermal_zone")?.parse().ok()?)
}

pub fn by_number() -> Vec<Item> {
    let camera = Kind::Link("../../class/video4linux/video0".into());
    items(&camera, camera::is_there().then_some(CAMERA_NUMBER))
}

pub fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    let facts = laptop::facts();
    let directories = |names: Vec<String>| items(&Kind::Directory, names);
    Some(match directory {
        [] => {
            let usual = ["backlight", "block", "hwmon", "net", "power_supply", "thermal"];
            items(&Kind::Directory, usual.into_iter().chain(camera::is_there().then_some("video4linux")))
        }
        ["video4linux"] if camera::is_there() => items(&Kind::Directory, ["video0"]),
        ["video4linux", "video0"] if camera::is_there() => items(&Kind::File, ["dev", "index", "name", "uevent"]),
        ["power_supply"] => {
            let charger = facts.has_charger.map(|_| String::from(CHARGER));
            directories(charger.into_iter().chain(facts.batteries.iter().map(|battery| battery.name.clone())).collect())
        }
        ["power_supply", CHARGER] if facts.has_charger.is_some() => items(&Kind::File, ["online", "type"]),
        ["power_supply", name] => {
            let battery = battery(&facts, name)?;
            let amounts = if battery.is_in_watts { IN_WATTS } else { IN_AMPERES };
            let has_amounts = battery.is_present;
            let basic =
                BATTERY_FILES.into_iter().filter(|file| has_amounts || matches!(*file, "present" | "scope" | "type"));
            items(&Kind::File, basic.chain(amounts.into_iter().filter(|_| has_amounts)))
        }
        ["thermal"] => directories((0..zones(&facts).len()).map(|index| format!("thermal_zone{index}")).collect()),
        ["thermal", name] => {
            zone_of(&facts, name)?;
            items(&Kind::File, ["mode", "temp", "type"])
        }
        ["hwmon"] => items(&Kind::Directory, laptop::processor_temperature().map(|_| "hwmon0")),
        ["hwmon", "hwmon0"] => {
            laptop::processor_temperature()?;
            items(&Kind::File, ["name", "temp1_input", "temp1_label"])
        }
        ["backlight"] => items(&Kind::Directory, screen(&facts)),
        ["backlight", name] if screen(&facts) == Some(*name) => {
            let mut files = items(&Kind::File, ["actual_brightness", "max_brightness", "type"]);
            files.extend(items(&Kind::Setting, ["brightness"]));
            files
        }
        _ => return None,
    })
}

fn percent(battery: &Battery) -> u64 {
    let full = if battery.full == 0 { battery.designed } else { battery.full };
    (battery.left * 100).checked_div(full).unwrap_or(0).min(100)
}

fn print_battery(out: &mut Window, battery: &Battery, file: &str) -> fmt::Result {
    const IN_MICRO: u64 = 1000;
    const DISCHARGES: u64 = 1 << 0;
    const CHARGES: u64 = 1 << 1;
    match file {
        "type" => writeln!(out, "Battery"),
        "scope" => writeln!(out, "System"),
        "present" => writeln!(out, "{}", u8::from(battery.is_present)),
        "status" if battery.state & CHARGES != 0 => writeln!(out, "Charging"),
        "status" if battery.state & DISCHARGES != 0 => writeln!(out, "Discharging"),
        "status" if percent(battery) >= 99 => writeln!(out, "Full"),
        "status" => writeln!(out, "Not charging"),
        "capacity" => writeln!(out, "{}", percent(battery)),
        "manufacturer" => writeln!(out, "{}", battery.maker),
        "model_name" => writeln!(out, "{}", battery.model),
        "serial_number" => writeln!(out, "{}", battery.serial),
        "technology" if battery.technology.to_ascii_uppercase().starts_with("LI") => writeln!(out, "Li-ion"),
        "technology" => writeln!(out, "Unknown"),
        "voltage_now" => writeln!(out, "{}", battery.voltage * IN_MICRO),
        "voltage_min_design" => writeln!(out, "{}", battery.designed_voltage * IN_MICRO),
        "energy_full" | "charge_full" => writeln!(out, "{}", battery.full * IN_MICRO),
        "energy_full_design" | "charge_full_design" => writeln!(out, "{}", battery.designed * IN_MICRO),
        "energy_now" | "charge_now" => writeln!(out, "{}", battery.left * IN_MICRO),
        _ => writeln!(out, "{}", battery.rate * IN_MICRO),
    }
}

pub fn print(out: &mut Window, parts: &[&str]) -> fmt::Result {
    let facts = laptop::facts();
    match parts {
        ["video4linux", _, "name"] => writeln!(out, "{}", camera::name()),
        ["video4linux", _, "dev"] => writeln!(out, "{CAMERA_NUMBER}"),
        ["video4linux", _, "uevent"] => writeln!(out, "MAJOR=81\nMINOR=0\nDEVNAME=video0"),
        ["video4linux", ..] => writeln!(out, "0"),
        ["power_supply", CHARGER, "online"] => writeln!(out, "{}", u8::from(facts.has_charger == Some(true))),
        ["power_supply", CHARGER, _] => writeln!(out, "Mains"),
        ["power_supply", name, file] => print_battery(out, battery(&facts, name).ok_or(fmt::Error)?, file),
        ["thermal", name, file] => {
            let (name, temperature) = zone_of(&facts, name).ok_or(fmt::Error)?;
            match *file {
                "type" => writeln!(out, "{name}"),
                "temp" => writeln!(out, "{temperature}"),
                _ => writeln!(out, "enabled"),
            }
        }
        ["hwmon", _, "name"] => writeln!(out, "coretemp"),
        ["hwmon", _, "temp1_label"] => writeln!(out, "Package id 0"),
        ["hwmon", ..] => writeln!(out, "{}", laptop::processor_temperature().ok_or(fmt::Error)?),
        ["backlight", _, file] => {
            let brightness = facts.brightness.ok_or(fmt::Error)?;
            match *file {
                "type" => writeln!(out, "{}", if brightness.is_native { "raw" } else { "firmware" }),
                "max_brightness" => writeln!(out, "{}", brightness.most),
                _ => writeln!(out, "{}", brightness.now),
            }
        }
        _ => Err(fmt::Error),
    }
}

pub fn write(parts: &[&str], data: &[u8]) -> Option<()> {
    let ["backlight", _, "brightness"] = parts else { return None };
    let level: u32 = str::from_utf8(data).ok()?.trim().parse().ok()?;
    let brightness = laptop::facts().brightness?;
    (level <= brightness.most).then(|| laptop::ask_for_brightness(level))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(battery: &Battery, file: &str) -> String {
        let mut out = [0; 64];
        let len = Window::fill(0, &mut out, |out| print_battery(out, battery, file));
        String::from_utf8_lossy(&out[..len]).trim_end().into()
    }

    #[test]
    fn a_battery_is_shown_with_the_units_of_linux() {
        let battery = Battery {
            is_present: true,
            designed: 65_000,
            full: 60_000,
            left: 45_000,
            state: 1,
            rate: 8_000,
            voltage: 11_400,
            technology: "LION".into(),
            ..Battery::default()
        };
        assert_eq!(shown(&battery, "capacity"), "75");
        assert_eq!(shown(&battery, "status"), "Discharging");
        assert_eq!(shown(&battery, "power_now"), "8000000");
        assert_eq!(shown(&battery, "voltage_now"), "11400000");
        assert_eq!(shown(&battery, "technology"), "Li-ion");
        assert_eq!(shown(&Battery { state: 0, left: 60_000, ..battery.clone() }, "status"), "Full");
        assert_eq!(shown(&Battery { full: 0, designed: 0, ..battery }, "capacity"), "0");
    }
}
