use core::ffi::c_int;

use super::errors::*;
use super::{Arguments, alsa, calls, camera, interfaces, mounts, sound, usb};
use crate::descriptors::programs::{self as open_files, NoCount, Sort, set_ends_at_exec, set_waits, sort};
use crate::guests::{self, Made};
use crate::ipc::terminal;
use crate::ipc::terminal::settings::{SIZE as SETTINGS_SIZE, Settings};
use crate::processes::Process;
use crate::render_node;
use crate::storage::blocks;
use crate::window::console::{shown_size, waiting_keys};
use crate::window::settings;

const GET_SETTINGS: u64 = 0x5401;
const SET_SETTINGS: core::ops::RangeInclusive<u64> = 0x5402..=0x5404;
const SEND_BREAK: u64 = 0x5409;
const FLUSH: u64 = 0x540B;
const BECOME_OWN: u64 = 0x540E;
const GET_GROUP: u64 = 0x540F;
const SET_GROUP: u64 = 0x5410;
const GET_SIZE: u64 = 0x5413;
const SET_SIZE: u64 = 0x5414;
const UNREAD: u64 = 0x541B;
const LEAVE_OWN: u64 = 0x5422;
const GET_SESSION: u64 = 0x5429;
const SET_DO_NOT_WAIT: u64 = 0x5421;
const SIGNAL_CHANGES: u64 = 0x5452;
const KEEP_AT_EXEC: u64 = 0x5450;
const CLOSE_AT_EXEC: u64 = 0x5451;
const NUMBER_OF_TERMINAL: u64 = 0x8004_5430;
const MARK_DATA: u64 = 0x5420;
const LOCK_TERMINAL: u64 = 0x4004_5431;
const OPEN_OTHER_END: u64 = 0x5441;
const GET_SETTINGS_AND_SPEED: u64 = 0x802C_542A;
const SET_SETTINGS_AND_SPEED: core::ops::RangeInclusive<u64> = 0x402C_542B..=0x402C_542D;

const SETTINGS_AND_SPEED_SIZE: usize = 44;
const CHARACTER: (u16, u16) = (8, 16);

type SettingsAndSpeed = [u8; SETTINGS_AND_SPEED_SIZE];

fn is_console(number: c_int) -> bool {
    matches!(sort(number), Some(Sort::Console))
}

fn unread(a: &Arguments) -> Result<(), Errno> {
    let count = match open_files::unread(a.int(0)) {
        Some(Ok(count)) => count,
        Some(Err(NoCount::NotConnected)) => return Err(EINVAL),
        Some(Err(NoCount::NotKept)) => return Err(ENOTTY),
        None if is_console(a.int(0)) => waiting_keys(a.process()?),
        None => return Err(EBADF),
    };
    a.write(2, count.min(c_int::MAX as usize) as c_int)
}

fn write_size(a: &Arguments, columns: u16, rows: u16) -> Result<(), Errno> {
    let (width, height) = CHARACTER;
    let words = [rows, columns, columns.wrapping_mul(width), rows.wrapping_mul(height)];
    a.write(2, words.map(u16::to_le_bytes))
}

fn write_settings(a: &Arguments, settings: Settings, has_speed: bool) -> Result<(), Errno> {
    if !has_speed {
        return a.write(2, settings.bytes());
    }
    let mut all: SettingsAndSpeed = [0; SETTINGS_AND_SPEED_SIZE];
    let (start, speeds) = all.split_at_mut(SETTINGS_SIZE);
    start.copy_from_slice(&settings.bytes());
    speeds.copy_from_slice(settings.speeds().map(u32::to_le_bytes).as_flattened());
    a.write(2, all)
}

fn write_own_group(a: &Arguments) -> Result<(), Errno> {
    a.write_if_wanted(2, a.process()?.id())
}

fn control_console(a: &Arguments, request: u64) -> Result<(), Errno> {
    let process = a.process()?;
    match request {
        GET_SETTINGS | GET_SETTINGS_AND_SPEED => {
            write_settings(a, settings::for_linux(process), request == GET_SETTINGS_AND_SPEED)
        }
        request if SET_SETTINGS.contains(&request) || SET_SETTINGS_AND_SPEED.contains(&request) => {
            settings::set_for_linux(process, read_settings(a, SET_SETTINGS_AND_SPEED.contains(&request))?);
            Ok(())
        }
        GET_SIZE => {
            let (columns, rows) = shown_size(process);
            write_size(a, columns as u16, rows as u16)
        }
        GET_GROUP => write_own_group(a),
        SET_GROUP => Ok(()),
        _ => Err(ENOTTY),
    }
}

fn read_settings(a: &Arguments, has_speed: bool) -> Result<Settings, Errno> {
    if !has_speed {
        return Ok(Settings::from_bytes(&a.read::<[u8; SETTINGS_SIZE]>(2)?));
    }
    let all = a.read::<SettingsAndSpeed>(2)?;
    let (settings, speeds) = all.split_first_chunk().ok_or(EINVAL)?;
    let speeds = speeds.as_chunks().0.first_chunk().ok_or(EINVAL)?;
    Ok(Settings::from_bytes(settings).with_speeds(speeds.map(u32::from_le_bytes)))
}

fn flush(a: &Arguments, number: c_int) -> Result<(), Errno> {
    const TYPED: u64 = 0;
    const SHOWN: u64 = 1;
    const BOTH: u64 = 2;
    let which = a.word(2);
    if which > BOTH {
        return Err(EINVAL);
    }
    if which != SHOWN {
        terminal::forget_typed(number);
    }
    if which != TYPED {
        terminal::forget_shown(number);
    }
    Ok(())
}

fn leave_own(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    process.terminal().ok_or(ENOTTY)?;
    process.leave_terminal();
    Ok(())
}

fn become_own(a: &Arguments, number: c_int) -> Result<(), Errno> {
    let process = a.process()?;
    let index = open_files::number_on_program_side(a.int(0)).ok_or(ENOTTY)?;
    if process.terminal() != Some(index as usize) && !process.adopt_terminal(index) {
        return Err(EPERM);
    }
    terminal::control(number, terminal::SET_GROUP, process.group());
    Ok(())
}

fn control_terminal(a: &Arguments, request: u64, number: c_int) -> Result<(), Errno> {
    match request {
        GET_SIZE => {
            let size = terminal::control(number, terminal::GET_SIZE, 0).cast_unsigned();
            let (rows, columns) = ((size >> 16) as u16, size as u16);
            write_size(a, columns, rows)
        }
        SET_SIZE => {
            let [rows, columns] = a.read::<[[u8; 2]; 2]>(2)?.map(u16::from_le_bytes);
            let size = u32::from(rows) << 16 | u32::from(columns);
            terminal::control(number, terminal::SET_SIZE, size.cast_signed());
            Ok(())
        }
        GET_SETTINGS | GET_SETTINGS_AND_SPEED => {
            let settings = terminal::settings_of(number).ok_or(ENOTTY)?;
            write_settings(a, settings, request == GET_SETTINGS_AND_SPEED)
        }
        request if SET_SETTINGS.contains(&request) || SET_SETTINGS_AND_SPEED.contains(&request) => {
            let forgets_typed = request == *SET_SETTINGS.end() || request == *SET_SETTINGS_AND_SPEED.end();
            let settings = read_settings(a, SET_SETTINGS_AND_SPEED.contains(&request))?;
            terminal::change_settings(number, settings, forgets_typed);
            Ok(())
        }
        GET_GROUP => a.write(2, terminal::control(number, terminal::GET_GROUP, 0)),
        BECOME_OWN => become_own(a, number),
        LEAVE_OWN => leave_own(a),
        FLUSH => flush(a, number),
        SEND_BREAK => Ok(()),
        GET_SESSION => {
            let index = number as usize / 2;
            let leader =
                Process::alive().find(|process| process.terminal() == Some(index) && process.session() == process.id());
            a.write(2, leader.ok_or(ENOTTY)?.id())
        }
        SET_GROUP => {
            let group = a.read(2)?;
            let index = open_files::terminal_index(a.int(0)).ok_or(ENOTTY)?;
            if a.process()?.terminal() != Some(index) {
                return Err(ENOTTY);
            }
            terminal::control(number, terminal::SET_GROUP, group);
            Ok(())
        }
        NUMBER_OF_TERMINAL => a.write(2, open_files::terminal_number(a.int(0)).ok_or(ENOTTY)?),
        MARK_DATA if open_files::terminal_number(a.int(0)).is_some() => {
            terminal::mark_data(number, a.read::<c_int>(2)? != 0);
            Ok(())
        }
        LOCK_TERMINAL => Ok(()),
        _ => Err(ENOTTY),
    }
}

fn add_made(made: Made) -> Result<c_int, Errno> {
    let handle = match made {
        Made::Number(number) => return Ok(number),
        Made::Machine(machine) => guests::Handle::Machine(machine),
        Made::Cpu(cpu) => guests::Handle::Cpu(cpu),
    };
    open_files::add_guests(handle).ok_or(EMFILE)
}

fn control(a: &Arguments) -> Result<c_int, Errno> {
    let (number, request) = (a.int(0), a.request());
    if request == OPEN_OTHER_END {
        return super::files::open_program_side(a, number);
    }
    let sort = Some(sort(number).filter(|_| !open_files::is_only_a_place(number)).ok_or(EBADF)?);
    if let Some(result) = open_files::on_node(number, |node| render_node::control(node, request, a.word(2))) {
        return result;
    }
    if let Some(result) = open_files::on_sound(number, |output| sound::control(a, output, request)) {
        return result.map(|()| 0);
    }
    if let Some(result) = open_files::on_pcm(number, |device| alsa::control(a, device, open_files::waits(number))) {
        return result.map(|()| 0);
    }
    if let Some(result) = open_files::on_guests(number, |handle| guests::control(handle, request, a.word(2))) {
        return add_made(result?);
    }
    if let Some(result) = open_files::on_usb(number, |device| usb::drive(a, device)) {
        return result;
    }
    if let Some(result) = open_files::on_camera(number, |handle| camera::control(a, handle, open_files::waits(number)))
    {
        return result.map(|()| 0);
    }
    if matches!(sort, Some(Sort::Mixer)) {
        return alsa::control_mixer(a);
    }
    if matches!(sort, Some(Sort::File))
        && let Some(path) = open_files::path_of(number)
        && let Some(name) = path.bytes().strip_prefix(b"/dev/").filter(|name| blocks::is_name(name))
    {
        return mounts::describe_disk(a, name);
    }
    match request {
        UNREAD => unread(a)?,
        SET_DO_NOT_WAIT => set_waits(number, a.read::<c_int>(2)? == 0).ok_or(EBADF)?,
        SIGNAL_CHANGES => {
            open_files::set_signals_changes(number, a.read::<c_int>(2)? != 0).ok_or(ENOTTY)?;
        }
        KEEP_AT_EXEC | CLOSE_AT_EXEC => set_ends_at_exec(number, request == CLOSE_AT_EXEC).ok_or(EBADF)?,
        _ if matches!(sort, Some(Sort::Terminal)) => {
            control_terminal(a, request, open_files::inner_number(number).ok_or(EBADF)?)?;
        }
        _ if matches!(sort, Some(Sort::Socket(_))) => interfaces::control(a, request)?,
        _ if is_console(number) => control_console(a, request)?,
        _ => return Err(ENOTTY),
    }
    Ok(0)
}

calls! {
    ioctl 16 |a| => control(a)?;
}
