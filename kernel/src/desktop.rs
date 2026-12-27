mod clients;
mod files;
mod programs;
pub mod wallpaper;

use core::fmt::{self, Write};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering::*};

use desktop::system::{Date, Disk, Key, Machine, Pointer, System};
use desktop::{Desktop, Line};
use draw::{Rect, Surface};

use crate::acpi::laptop;
use crate::audio::{self, volume};
use crate::input::{self, mouse};
use crate::memory::frames;
use crate::processes::report;
use crate::storage::boot_volume;
use crate::task::Task;
use crate::task::new::Plan;
use crate::timer::clock_chip;
use crate::{acpi, console, cpu, display, log, net, speaker, task, timer, usb, wifi};

const NICEST: i32 = -20;

struct Kernel;

impl System for Kernel {
    const CURSOR_SIZE: [i32; 2] = mouse::CURSOR_SIZE;

    fn ms(&self) -> u64 {
        timer::ms()
    }

    fn cycles(&self) -> u64 {
        cpu::time_stamp()
    }

    fn date(&self) -> Date {
        let [year, month, day, hour, minute, second] = clock_chip::date_and_time();
        Date { year, month, day, hour, minute, second }
    }

    fn status(&self) -> Line {
        let mut status = Line::EMPTY;
        let mut add = |part: fmt::Arguments| {
            let gap = if status.is_empty() { "" } else { "  " };
            _ = write!(status, "{gap}{part}");
        };
        if wifi::is_there() {
            add(format_args!("{}", if wifi::is_joined() { "wifi" } else { "no wifi" }));
        }
        if audio::is_there() {
            if volume::is_muted() { add(format_args!("muted")) } else { add(format_args!("vol {}%", volume::get())) }
        }
        if let Some((percent, is_charging)) = laptop::charge() {
            add(format_args!("bat {percent}%{}", if is_charging { "+" } else { "" }));
        }
        status
    }

    fn status_changes(&self) -> u32 {
        volume::changes()
    }

    fn machine(&self) -> Machine {
        let (address, gateway, _) = net::addresses();
        Machine {
            memory_bytes: frames::bytes_of_ram(),
            free_memory_bytes: frames::bytes_free(),
            tasks: task::account::alive(),
            address: address.0,
            gateway: gateway.0,
        }
    }

    fn disk(&self) -> Disk {
        let (free_bytes, bytes) = boot_volume::free_and_total_bytes();
        Disk { bytes, free_bytes }
    }

    fn log(&self, line: fmt::Arguments) {
        log!("{line}");
    }

    fn beep(&mut self) {
        speaker::play(1800, 30);
    }

    fn power_off(&mut self) {
        acpi::power_off();
    }

    fn restart(&mut self) {
        acpi::restart();
    }

    fn next_key(&mut self) -> Option<Key> {
        input::next_character()
    }

    fn next_key_event(&mut self) -> Option<u16> {
        input::next_event()
    }

    fn pointer(&self) -> Pointer {
        let (x, y, buttons) = mouse::place_and_buttons();
        Pointer { x, y, buttons: buttons.cast_unsigned() }
    }

    fn take_pointer_movement(&mut self) -> [i32; 2] {
        mouse::take_movement().into()
    }

    fn take_wheel_turns(&mut self) -> i32 {
        mouse::take_wheel_turns()
    }

    fn show(&mut self, picture: &[u32]) {
        display::show(picture);
    }

    fn show_part(&mut self, picture: &[u32], part: Rect) {
        display::show_part(picture, part);
    }

    fn save_screen(&mut self, name: &[u8]) -> bool {
        display::save_screen(name, true).is_some()
    }

    fn draw_cursor(&self, surface: &mut Surface, x: i32, y: i32) {
        mouse::draw(surface, x, y);
    }

    fn copy_wallpaper(&self, scene: &mut Surface, part: Rect) {
        wallpaper::copy_to(scene, part);
    }

    fn set_wallpaper(&mut self, path: &[u8]) -> bool {
        wallpaper::set(path).is_some()
    }

    fn take_wallpaper_change(&mut self) -> bool {
        wallpaper::take_change()
    }
}

static TASK: AtomicPtr<Task> = AtomicPtr::new(null_mut());

pub fn start() {
    const STACK_SIZE: u64 = 512 << 10;
    if !task::new::spawn(run, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }) {
        log!("[desktop] no memory for its task, so there is no desktop");
    }
}

pub fn wake() {
    let task = TASK.load(Acquire);
    if !task.is_null() {
        // SAFETY: the desktop's task never ends.
        unsafe { task::wake(task) };
    }
}

fn run() {
    const LONGEST_SLEEP_MS: u64 = 5;
    TASK.store(task::current(), Release);
    task::set_nice(NICEST);
    console::leave_screen();
    if wallpaper::start().is_none() {
        log!("[desktop] no memory for the wallpaper");
    }
    let mut desktop = Desktop::new(display::size(), Kernel);
    if desktop.is_none() {
        log!("[desktop] no memory for a picture of the screen, so there is no desktop");
    }
    loop {
        report::watch_for_silence_everywhere();
        report::watch_network();
        usb::poll_input();
        if let Some(desktop) = &mut desktop {
            desktop.step();
        }
        task::sleep_until_woken(LONGEST_SLEEP_MS);
    }
}
