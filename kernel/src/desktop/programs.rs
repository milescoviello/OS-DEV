use desktop::system::Programs;
use desktop::{Line, Path};
use draw::Surface;

use super::Kernel;
use crate::processes::embedded::name_with_title;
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

    fn explain_failure(&mut self, program: Process) -> bool {
        const HANG_UP: i32 = 1;
        const INTERRUPT: i32 = 2;
        const KILL: i32 = 9;
        const TERMINATE: i32 = 15;
        let (code, signal) = program.how_it_ended();
        if code == 0 || [HANG_UP, INTERRUPT, KILL, TERMINATE].contains(&signal) {
            return false;
        }
        screen::forget(program);
        let (how, number) = if signal == 0 { ("with code", code & 0xFF) } else { ("by signal", signal) };
        let name = self.name(program);
        window::write(program, b"\r\n\x1b[31m");
        window::write(program, name.get());
        let end = format_args!(" ended {how} {number}.\x1b[0m Any key closes this window.");
        window::write(program, Line::format(end).get());
        true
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

    fn name(&self, program: Process) -> Line {
        if program.is_linux() {
            return Line::new(names(program).path.get().rsplit(|&byte| byte == b'/').next().unwrap_or_default());
        }
        let title = names(program).title.get();
        Line::new(name_with_title(&title).map_or(&title[..], str::as_bytes))
    }

    fn shown_in(&self, program: Process) -> Option<Process> {
        program.shown_in().filter(|&other| other != program)
    }

    fn take_change(&mut self, program: Process) -> bool {
        screen::take_change(program)
    }

    fn take_changed_rows(&mut self, program: Process) -> Option<[i32; 2]> {
        window::take_changed_rows(program)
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

    fn turn_wheel_in_text(&mut self, program: Process, turns: i32, place: [i32; 2]) {
        window::turn_wheel(program, turns, place);
    }

    fn report_mouse(&mut self, program: Process, button: u8, place: [i32; 2], is_pressed: bool) -> bool {
        window::report_mouse(program, button, place, is_pressed)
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
