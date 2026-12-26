use desktop::system::Programs;
use desktop::{Line, Path};
use draw::Surface;

use super::Kernel;
use crate::processes::{self, Process, end, names, screen, start, waiting_windows};
use crate::window;

impl Programs for Kernel {
    type Program = Process;
    const MOST_PROGRAMS: usize = processes::MOST;

    fn start(&mut self, name: &str, argument: Option<&[u8]>) -> bool {
        start::embedded(name.as_bytes(), argument.unwrap_or_default(), None).is_some()
    }

    fn next_new_program(&mut self) -> Option<Process> {
        waiting_windows::next()
    }

    fn next_page(&mut self) -> Option<Path> {
        waiting_windows::next_page().map(|address| Path::new(&address))
    }

    fn ended_program(&self, place: usize) -> Option<Process> {
        processes::ended_at(place)
    }

    fn is_alive(&self, program: Process) -> bool {
        program.is_alive()
    }

    fn clean_up(&mut self, program: Process) -> bool {
        end::clean(program)
    }

    fn stop(&mut self, program: Process) {
        program.kill();
    }

    fn process(&self, program: Process) -> i32 {
        program.id()
    }

    fn title(&self, program: Process) -> Line {
        Line::new(&names(program).title.get())
    }

    fn shown_in(&self, program: Process) -> Option<Process> {
        program.shown_in()
    }

    fn take_change(&mut self, program: Process) -> bool {
        screen::take_change(program)
    }

    fn picture_size(&self, program: Process) -> Option<[i32; 2]> {
        screen::picture_size(program)
    }

    fn follows_window(&self, program: Process) -> bool {
        screen::follows_window(program)
    }

    fn set_room(&mut self, program: Process, size: [i32; 2]) {
        screen::set_room(program, size);
    }

    fn turn_wheel(&mut self, program: Process, turns: i32) {
        screen::turn_wheel(program, turns);
    }

    fn draw_picture(&self, program: Process, surface: &mut Surface, x: i32, y: i32, scale: i32) {
        screen::draw_picture(program, surface, x, y, scale);
    }

    fn text_size(&self, program: Process) -> [i32; 2] {
        window::text_size(program)
    }

    fn set_text_size(&mut self, program: Process, size: [i32; 2]) {
        window::set_text_size(program, size);
    }

    fn draw_text(&self, program: Process, surface: &mut Surface, x: i32, y: i32, is_focused: bool) {
        window::draw(program, surface, x, y, is_focused);
    }

    fn has_caret(&self, program: Process) -> bool {
        window::has_caret(program)
    }

    fn hides_caret(&self, program: Process) -> bool {
        window::hides_caret(program)
    }

    fn press(&mut self, program: Process, key: u8) {
        screen::press(program, key);
    }

    fn wants_key_events(&self, program: Process) -> bool {
        screen::wants_key_events(program)
    }

    fn send_key_event(&mut self, program: Process, event: u16) {
        screen::send_key_event(program, event);
    }

    fn point(&mut self, program: Process, place: Option<[i32; 2]>, buttons: u32) {
        screen::point(program, place, buttons);
    }

    fn move_pointer(&mut self, program: Process, moved: [i32; 2]) {
        screen::move_pointer(program, moved);
    }

    fn paste(&mut self, program: Process) {
        window::paste(program);
    }

    fn select(&mut self, program: Process, row: i32, column: i32) {
        window::start_selection(program, row, column);
    }

    fn select_to(&mut self, program: Process, row: i32, column: i32) {
        window::extend_selection(program, row, column);
    }

    fn select_word(&mut self, program: Process, row: i32, column: i32) {
        window::select_word(program, row, column);
    }

    fn copy_selection(&mut self, program: Process) {
        window::copy_selection(program);
    }

    fn end_selection(&mut self, program: Process) {
        window::end_selection(program);
    }

    fn scroll_to(&mut self, program: Process, part: i32, of: i32) {
        window::scroll_to(program, part, of);
    }
}
