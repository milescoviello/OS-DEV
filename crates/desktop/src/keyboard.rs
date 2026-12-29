use alloc::boxed::Box;

use crate::Desktop;
use crate::apps::Opens;
use crate::files::Folder;
use crate::keys::{self, linux, ps2};
use crate::layout::Half;
use crate::menu::{Answer, Menu};
use crate::overlays::Switcher;
use crate::system::{Key, System};
use crate::text::Line;
use crate::windows::{Content, WORKSPACES, Window};

const LAST_SCREENSHOT: u32 = 999;
const RELEASED: u16 = 0x100;

#[derive(Default)]
pub struct Modifiers {
    alt: bool,
    shift: bool,
    control: bool,
    system: bool,
    is_part_of_shortcut: bool,
}

impl Modifiers {
    fn change(&mut self, code: u8, is_pressed: bool) {
        match code {
            ps2::ALT => self.alt = is_pressed,
            ps2::LEFT_SHIFT | ps2::RIGHT_SHIFT => self.shift = is_pressed,
            ps2::CONTROL => self.control = is_pressed,
            _ => {}
        }
    }

    fn hide_key(&self, key: u8) -> bool {
        let is_arrow = (keys::UP..=keys::RIGHT).contains(&key);
        self.alt && matches!(key, b'\t' | keys::BACK_TAB | keys::F4)
            || self.system && (key.is_ascii_digit() && key != b'0' || is_arrow || b"bBeE\r\n".contains(&key))
            || self.control && self.alt && is_arrow
    }
}

impl<S: System> Desktop<S> {
    pub fn read_key_events(&mut self) {
        while let Some(event) = self.system.next_key_event() {
            let code = (event & 0x7F) as u8;
            let is_pressed = event & RELEASED == 0;
            let front = self.windows.front().filter(|window| !window.is_hidden).and_then(Window::program);
            let reader = front.filter(|&program| self.system.wants_key_events(program));
            self.modifiers.change(code, is_pressed);
            let is_shortcut = if is_pressed { self.press_shortcut(code) } else { self.release_shortcut(code) };
            if let Some(program) = reader.filter(|_| !is_shortcut) {
                self.system.send_key_event(program, event);
            }
            let is_for_client = !self.overlays.is_any_open() && !is_shortcut && self.focused_client().is_some();
            if let Some(code) = keys::linux_code_of_event(event).filter(|_| is_for_client || !is_pressed) {
                self.system.press_key_in_client(code, is_pressed);
            }
        }
    }

    fn wanted_workspace(&self, code: u8) -> Option<usize> {
        let Modifiers { alt, control, system, .. } = self.modifiers;
        let digit = usize::from(code.wrapping_sub(ps2::ONE));
        let current = self.windows.current();
        match code {
            _ if system && digit < WORKSPACES => Some(digit),
            ps2::LEFT if control && alt => Some((current + WORKSPACES - 1) % WORKSPACES),
            ps2::RIGHT if control && alt => Some((current + 1) % WORKSPACES),
            _ => None,
        }
    }

    fn press_shortcut(&mut self, code: u8) -> bool {
        if let Some(workspace) = self.wanted_workspace(code) {
            self.modifiers.is_part_of_shortcut |= !matches!(code, ps2::LEFT | ps2::RIGHT);
            if self.modifiers.shift {
                self.windows.send_front_to(workspace);
            } else {
                self.windows.go_to(workspace);
            }
            self.overlays.close();
            self.mouse.release();
            self.needs_drawing = true;
            return true;
        }
        match code {
            ps2::TAB if self.modifiers.alt => self.switch_with_alt(),
            ps2::F4 if self.modifiers.alt => {
                self.overlays.context = None;
                self.close_front();
            }
            ps2::SUPER => {
                self.modifiers.system = true;
                self.modifiers.is_part_of_shortcut = false;
            }
            ps2::B | ps2::E | ps2::ENTER if self.modifiers.system => {
                self.modifiers.is_part_of_shortcut = true;
                self.open_with_key(code);
            }
            ps2::LEFT | ps2::RIGHT | ps2::UP | ps2::DOWN if self.modifiers.system => {
                self.modifiers.is_part_of_shortcut = true;
                self.arrange_front(code);
            }
            _ => return false,
        }
        true
    }

    fn open_with_key(&mut self, code: u8) {
        let browser = self.catalog.pinned().next().map(|item| item.opens);
        self.overlays.close();
        self.open(match code {
            ps2::B => browser.unwrap_or(Opens::Program("webview")),
            ps2::E => Opens::Files,
            _ => Opens::Program("shell"),
        });
        self.needs_drawing = true;
    }

    fn arrange_front(&mut self, code: u8) {
        if self.windows.len() == 0 {
            return;
        }
        match code {
            ps2::LEFT => self.put_front(Half::Left),
            ps2::RIGHT => self.put_front(Half::Right),
            ps2::UP => self.fill_or_restore_front(),
            _ => self.windows.hide(self.windows.len() - 1),
        }
        self.mouse.release();
        self.needs_drawing = true;
    }

    fn release_shortcut(&mut self, code: u8) -> bool {
        if code == ps2::SUPER {
            self.modifiers.system = false;
            if !self.modifiers.is_part_of_shortcut {
                self.toggle_menu();
            }
            return true;
        }
        if code != ps2::ALT {
            return false;
        }
        let Some(Switcher { selected, .. }) = self.overlays.switcher.take_if(|switcher| switcher.closes_with_alt)
        else {
            return false;
        };
        if let Some(last) = self.windows.len().checked_sub(1) {
            self.windows.raise(selected.min(last));
            self.mouse.release();
            self.needs_drawing = true;
        }
        true
    }

    fn switch_with_alt(&mut self) {
        let count = self.windows.len();
        if count < 2 {
            return;
        }
        if self.overlays.switcher.is_none() {
            self.overlays.close();
        }
        let switcher = self.overlays.switcher.get_or_insert(Switcher { selected: count - 1, closes_with_alt: true });
        let step = if self.modifiers.shift { 1 } else { count - 1 };
        switcher.selected = (switcher.selected + step) % count;
        self.needs_drawing = true;
    }

    pub fn close_window(&mut self, index: usize) {
        let window = &mut self.windows.list_mut()[index];
        window.is_closing = true;
        match window.content {
            Content::Program(program) => self.system.stop(program),
            Content::Client(client) => self.system.close_client(client),
            _ => self.windows.remove(index),
        }
    }

    fn close_front(&mut self) {
        if let Some(front) = self.windows.len().checked_sub(1) {
            self.close_window(front);
            self.mouse.release();
            self.needs_drawing = true;
        }
    }

    pub fn put_front(&mut self, half: Half) {
        let area = self.layout.half(half);
        if let Some(window) = self.windows.front_mut() {
            window.put(area);
        }
    }

    pub fn fill_or_restore_front(&mut self) {
        let area = self.layout.half(Half::Both);
        if let Some(window) = self.windows.front_mut() {
            window.fill_or_restore(area);
        }
    }

    pub fn raise(&mut self, index: usize) {
        self.windows.raise(index);
        self.mouse.release();
    }

    fn toggle_menu(&mut self) {
        let is_open = self.overlays.menu.is_some();
        self.overlays.close();
        self.overlays.menu = (!is_open).then(Menu::new);
        self.needs_drawing = true;
    }

    fn toggle_help(&mut self) {
        let is_open = self.overlays.shows_help;
        self.overlays.close();
        self.overlays.shows_help = !is_open;
        self.needs_drawing = true;
    }

    fn toggle_switcher(&mut self) {
        let is_open = self.overlays.switcher.is_some();
        self.overlays.close();
        let selected = self.windows.len().saturating_sub(1);
        self.overlays.switcher = (!is_open).then_some(Switcher { selected, closes_with_alt: false });
        self.needs_drawing = true;
    }

    pub fn read_keys(&mut self) {
        while let Some(key) = self.system.next_key() {
            self.press(key);
        }
    }

    fn focused_client(&self) -> Option<usize> {
        self.windows.focused().and_then(|index| self.windows.list()[index].client())
    }

    fn press(&mut self, Key { character: key, has_events }: Key) {
        if self.overlays.context.is_some() {
            if key == keys::ESCAPE {
                self.overlays.context = None;
                self.needs_drawing = true;
            }
            return;
        }
        if self.modifiers.hide_key(key) {
            return;
        }
        let is_for_client = !self.modifiers.system && self.focused_client().is_some();
        let own = (!is_for_client).then_some(key);
        if own == Some(keys::F1) {
            return self.toggle_help();
        }
        if self.overlays.shows_help {
            if key == keys::ESCAPE {
                self.overlays.shows_help = false;
                self.needs_drawing = true;
            }
            return;
        }
        if own == Some(keys::F7) {
            return self.toggle_switcher();
        }
        if self.overlays.switcher.is_some() {
            return self.press_in_switcher(key);
        }
        if own == Some(keys::F9) {
            return self.toggle_menu();
        }
        if let Some(menu) = &mut self.overlays.menu {
            let answer = menu.press(&self.layout, &self.catalog, key);
            return self.follow(answer);
        }
        match own {
            Some(keys::F2 | keys::F3 | keys::F4 | keys::F5 | keys::F6) => self.arrange_with_key(key),
            Some(keys::F8) => self.close_front(),
            Some(keys::F12) => self.save_screen(),
            _ if has_events && self.focused_client().is_some() => {}
            _ => self.press_in_window(key),
        }
    }

    fn press_in_switcher(&mut self, key: u8) {
        self.needs_drawing = true;
        let count = self.windows.len();
        let Some(switcher) = self.overlays.switcher.as_mut().filter(|_| count > 0) else {
            return self.overlays.switcher = None;
        };
        match key {
            keys::UP | keys::LEFT => switcher.selected = (switcher.selected + count - 1) % count,
            keys::DOWN | keys::RIGHT => switcher.selected = (switcher.selected + 1) % count,
            b'\n' | b'\r' => {
                let selected = switcher.selected;
                self.overlays.switcher = None;
                self.raise(selected);
            }
            keys::ESCAPE => self.overlays.switcher = None,
            _ => {}
        }
    }

    pub fn follow(&mut self, answer: Answer) {
        self.needs_drawing = true;
        match answer {
            Answer::Stays => {}
            Answer::Closes => self.overlays.menu = None,
            Answer::Opens(opens) => {
                self.overlays.menu = None;
                self.open(opens);
            }
        }
    }

    fn arrange_with_key(&mut self, key: u8) {
        let count = self.windows.len();
        match key {
            keys::F2 if count > 1 => self.raise(0),
            keys::F3 if count > 0 => {
                self.windows.hide(count - 1);
                self.mouse.release();
            }
            keys::F4 if count > 0 => self.fill_or_restore_front(),
            keys::F5 if count > 0 => self.put_front(Half::Left),
            keys::F6 if count > 0 => self.put_front(Half::Right),
            _ => return,
        }
        self.needs_drawing = true;
    }

    fn save_screen(&mut self) {
        let name = Line::format(format_args!("SHOT{}.PNG", self.next_screenshot));
        if self.system.save_screen(name.get()) {
            self.system.beep();
            self.next_screenshot = (self.next_screenshot + 1).min(LAST_SCREENSHOT);
        }
    }

    fn press_in_window(&mut self, key: u8) {
        let Some(index) = self.windows.focused() else { return };
        if self.windows.list()[index].shows_failure {
            return self.close_window(index);
        }
        match &mut self.windows.list_mut()[index].content {
            Content::Program(program) => {
                let program = *program;
                self.system.end_selection(program);
                self.system.press(program, key);
            }
            Content::Files(folder) => {
                self.files.press(folder, key, &mut self.system);
                self.needs_drawing = true;
            }
            Content::Client(client) => {
                self.system.focus_client(*client);
                self.press_in_client(key);
            }
            Content::Welcome | Content::About | Content::Machine => {}
        }
    }

    /// The serial port gives characters without events, so the held keys go to the client around each one.
    fn press_in_client(&mut self, key: u8) {
        let Some((code, has_shift)) = keys::linux_code(key) else {
            return self.system.log(format_args!("[desktop] key {key} has no code that a client knows"));
        };
        let Modifiers { alt, control, system, .. } = self.modifiers;
        let held = [
            (control, linux::CONTROL),
            (alt, linux::ALT),
            (system, linux::SUPER),
            (has_shift, linux::SHIFT),
            (true, code),
        ];
        let pressed = held.into_iter().filter(|(is_held, _)| *is_held).map(|(_, code)| code);
        pressed.clone().for_each(|code| self.system.press_key_in_client(code, true));
        pressed.rev().for_each(|code| self.system.press_key_in_client(code, false));
    }

    pub fn open(&mut self, opens: Opens) {
        let content = match opens {
            Opens::Program(name) => {
                self.system.start(name, None);
                return;
            }
            Opens::Installed(index) => {
                if let Some(installed) = self.catalog.installed(index) {
                    self.started = installed.is_for_terminal.then_some(opens);
                    self.system.run(installed);
                }
                return;
            }
            Opens::Restart => return self.system.restart(),
            Opens::PowerOff => return self.system.power_off(),
            Opens::Files => Content::Files(Box::new(Folder::ROOT)),
            Opens::Welcome => Content::Welcome,
            Opens::About => Content::About,
            Opens::Machine => Content::Machine,
        };
        if self.windows.has_room() {
            self.opened += 1;
            let area = self.place_for(Window::page_size(&content));
            self.windows.open(Window::new(area, content));
        }
    }
}
