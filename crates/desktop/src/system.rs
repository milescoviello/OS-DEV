use alloc::vec::Vec;
use core::fmt;

use draw::{Rect, Surface};

use crate::apps::Installed;
use crate::icons::Picture;
use crate::text::{Line, Path};

#[derive(Clone, Copy)]
pub struct Date {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

#[derive(Clone, Copy)]
pub struct Machine {
    pub memory_bytes: u64,
    pub free_memory_bytes: u64,
    pub tasks: usize,
    pub address: [u8; 4],
    pub gateway: [u8; 4],
}

#[derive(Clone, Copy, Default)]
pub struct Disk {
    pub bytes: u64,
    pub free_bytes: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub has_wifi: Option<bool>,
    pub volume: Option<u8>,
    pub battery: Option<(u8, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub character: u8,
    pub has_events: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub buttons: u32,
}

/// The name of a directory ends with a slash. The date and the time are as FAT keeps them.
#[derive(Clone, Copy)]
pub struct Entry {
    pub name: Path,
    pub bytes: u64,
    pub date: u16,
    pub time: u16,
}

#[derive(Clone, Copy)]
pub struct Client {
    pub process: i32,
    pub has_window: bool,
    pub size: [i32; 2],
    pub draws_own_frame: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Window,
    Part { place: [i32; 2], size: [i32; 2] },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Fill,
    WholeScreen,
    Restore,
    Hide,
    Move,
}

pub trait Programs {
    type Program: Copy + PartialEq;
    const MOST_PROGRAMS: usize;

    fn start(&mut self, name: &str, argument: Option<&[u8]>) -> bool;
    fn next_new_program(&mut self) -> Option<Self::Program>;
    fn next_page(&mut self) -> Option<Path>;
    fn ended_program(&self, place: usize) -> Option<Self::Program>;
    fn is_alive(&self, program: Self::Program) -> bool;
    fn clean_up(&mut self, program: Self::Program) -> bool;
    fn explain_failure(&mut self, program: Self::Program) -> bool;
    fn stop(&mut self, program: Self::Program);
    fn process(&self, program: Self::Program) -> i32;
    fn title(&self, program: Self::Program) -> Line;
    fn name(&self, program: Self::Program) -> Line;
    fn shown_in(&self, program: Self::Program) -> Option<Self::Program>;

    fn take_change(&mut self, program: Self::Program) -> bool;
    fn take_changed_rows(&mut self, program: Self::Program) -> Option<[i32; 2]>;
    fn picture_size(&self, program: Self::Program) -> Option<[i32; 2]>;
    fn follows_window(&self, program: Self::Program) -> bool;
    fn set_room(&mut self, program: Self::Program, size: [i32; 2]);
    fn turn_wheel(&mut self, program: Self::Program, turns: i32);
    fn draw_picture(&self, program: Self::Program, surface: &mut Surface, x: i32, y: i32, scale: i32);
    fn text_size(&self, program: Self::Program) -> [i32; 2];
    fn set_text_size(&mut self, program: Self::Program, size: [i32; 2]);
    fn draw_text(&self, program: Self::Program, surface: &mut Surface, x: i32, y: i32, is_focused: bool);
    fn has_caret(&self, program: Self::Program) -> bool;
    fn turn_wheel_in_text(&mut self, program: Self::Program, turns: i32, place: [i32; 2]);
    fn report_mouse(&mut self, program: Self::Program, button: u8, place: [i32; 2], is_pressed: bool) -> bool;

    fn press(&mut self, program: Self::Program, key: u8);
    fn wants_key_events(&self, program: Self::Program) -> bool;
    fn send_key_event(&mut self, program: Self::Program, event: u16);
    fn point(&mut self, program: Self::Program, place: Option<[i32; 2]>, buttons: u32);
    fn move_pointer(&mut self, program: Self::Program, moved: [i32; 2]);
    fn paste(&mut self, program: Self::Program);
    fn select(&mut self, program: Self::Program, row: i32, column: i32);
    fn select_to(&mut self, program: Self::Program, row: i32, column: i32);
    fn select_word(&mut self, program: Self::Program, row: i32, column: i32);
    fn copy_selection(&mut self, program: Self::Program);
    fn end_selection(&mut self, program: Self::Program);
    fn scroll_to(&mut self, program: Self::Program, part: i32, of: i32);
}

pub trait Clients {
    const MOST_CLIENTS: usize;

    fn client(&self, index: usize) -> Option<Client>;
    fn client_title(&self, index: usize) -> Line;
    fn client_app(&self, index: usize) -> Line;
    fn draw_client(&self, index: usize, surface: &mut Surface, x: i32, y: i32) -> bool;
    fn take_client_change(&mut self, index: usize) -> Option<Change>;
    fn take_client_wish(&mut self, index: usize) -> Option<Wish>;
    fn resize_client(&mut self, index: usize, size: [i32; 2], is_filled: bool);
    fn close_client(&mut self, index: usize);
    fn focus_client(&mut self, index: usize);
    fn set_client_under_pointer(&mut self, index: Option<usize>);
    fn pointer_left_client(&mut self);
    fn pointer_moved_in_client(&mut self, x: i32, y: i32);
    fn holds_pointer(&self, client: usize) -> bool;
    fn move_client_by(&mut self, movement: [i32; 2]);
    fn press_button_in_client(&mut self, x: i32, y: i32, button: u32, is_pressed: bool);
    fn turn_wheel_in_client(&mut self, x: i32, y: i32, down: i32);
    fn press_key_in_client(&mut self, code: u8, is_pressed: bool);
}

pub trait Files {
    fn list(&mut self, directory: &[u8]) -> Vec<Entry>;
    fn copy_file(&mut self, from: &[u8], to: &[u8]) -> bool;
    fn remove(&mut self, path: &[u8]);
    fn rename(&mut self, path: &[u8], name: &[u8]);
    fn make_directory(&mut self, path: &[u8]);
}

pub trait Apps {
    fn next_installed(&mut self) -> Option<(Installed, Option<Picture>)>;
    fn run(&mut self, installed: &Installed);
}

pub trait System: Programs + Clients + Files + Apps {
    const CURSOR_SIZE: [i32; 2];

    fn ms(&self) -> u64;
    fn cycles(&self) -> u64;
    fn date(&self) -> Date;

    fn status(&self) -> Status {
        Status::default()
    }

    fn status_changes(&self) -> u32 {
        0
    }

    fn machine(&self) -> Machine;
    fn disk(&self) -> Disk;
    fn log(&self, line: fmt::Arguments);
    fn beep(&mut self);
    fn power_off(&mut self);
    fn restart(&mut self);

    fn next_key(&mut self) -> Option<Key>;
    fn next_key_event(&mut self) -> Option<u16>;
    fn pointer(&self) -> Pointer;
    fn take_pointer_movement(&mut self) -> [i32; 2];
    fn take_wheel_turns(&mut self) -> i32;

    fn show(&mut self, picture: &[u32]);
    fn show_part(&mut self, picture: &[u32], part: Rect);
    fn save_screen(&mut self, name: &[u8]) -> bool;
    fn draw_cursor(&self, surface: &mut Surface, x: i32, y: i32);
    fn copy_wallpaper(&self, scene: &mut Surface, part: Rect);
    fn set_wallpaper(&mut self, path: &[u8]) -> bool;
    fn take_wallpaper_change(&mut self) -> bool;
}
