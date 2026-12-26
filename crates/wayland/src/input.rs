use alloc::vec::Vec;

use crate::client::Client;
use crate::host::{Host, Memory};
use crate::objects::{Input, Kind};
use crate::protocol::{Interface, keyboard, pointer, pointer_lock, relative_pointer};
use crate::wire::{Event, Fixed, Id, NO_OBJECT};
use crate::{MOST_CLIENTS, Server};

const FRAMES_SINCE: u32 = 5;
const VERTICAL: u32 = 0;

#[derive(Clone, Copy)]
pub struct Modifiers(u32);

fn modifier(key: u32) -> Option<u32> {
    match key {
        42 | 54 => Some(1 << 0),
        29 | 97 => Some(1 << 2),
        56 | 100 => Some(1 << 3),
        125 | 126 => Some(1 << 6),
        _ => None,
    }
}

impl Modifiers {
    pub const NONE: Self = Self(0);

    fn change(&mut self, key: u32, is_pressed: bool) {
        let bit = modifier(key).unwrap_or(0);
        self.0 = if is_pressed { self.0 | bit } else { self.0 & !bit };
    }
}

impl<M: Memory> Client<M> {
    fn surface_at(&self, [x, y]: [i32; 2]) -> Option<(Id, [i32; 2])> {
        let mut found = None;
        self.objects.visit_from_back(self.window, |id, surface, [left, top]| {
            let Some(content) = &surface.content else { return true };
            let (right, down) = (x.wrapping_sub(left), y.wrapping_sub(top));
            let [width, height] = [content.layout.width, content.layout.height].map(|size| size as i32);
            let is_inside = (0..width).contains(&right) && (0..height).contains(&down);
            let takes_input = id == self.window
                || match surface.input {
                    Input::Everywhere => true,
                    Input::Nowhere => false,
                    Input::Inside(area) => area.has(right, down),
                };
            if is_inside && takes_input {
                found = Some((id, [left, top]));
            }
            true
        });
        found
    }

    fn send_to_pointers(&mut self, host: &mut impl Host, event: impl Fn(Id) -> Event) {
        for index in 0..self.pointers.len() {
            let input = self.pointers[index];
            self.send(host, event(input.id));
            if input.version >= FRAMES_SINCE {
                self.send(host, pointer::frame(input.id));
            }
        }
    }

    fn send_to_keyboards(&mut self, host: &mut impl Host, event: impl Fn(Id) -> Event) {
        for index in 0..self.keyboards.len() {
            self.send(host, event(self.keyboards[index].id));
        }
    }

    fn enter_pointer(&mut self, host: &mut impl Host, place: [i32; 2]) {
        if self.window == NO_OBJECT || self.pointers.is_empty() {
            return;
        }
        let has_picture = self.objects.surface(self.window).is_some_and(|surface| surface.content.is_some());
        let (surface, [left, top]) = match self.surface_at(place) {
            Some(found) => found,
            None if has_picture => (self.window, [0, 0]),
            None => return,
        };
        if self.has_pointer && self.under_pointer == surface {
            return;
        }
        if self.has_pointer {
            let (serial, before) = (self.next_serial(), self.under_pointer);
            self.send_to_pointers(host, |id| pointer::leave(id, serial, before));
        }
        let serial = self.next_serial();
        let [x, y] = [place[0].wrapping_sub(left), place[1].wrapping_sub(top)];
        self.send_to_pointers(host, |id| pointer::enter(id, serial, surface, Fixed(x), Fixed(y)));
        self.has_pointer = true;
        self.under_pointer = surface;
        self.under_pointer_at = [left, top];
    }

    pub fn leave_pointer(&mut self, host: &mut impl Host) {
        if self.pointers.is_empty() || !self.has_pointer {
            return;
        }
        let serial = self.next_serial();
        let surface = if self.under_pointer == NO_OBJECT { self.window } else { self.under_pointer };
        self.send_to_pointers(host, |id| pointer::leave(id, serial, surface));
        self.has_pointer = false;
        self.under_pointer = NO_OBJECT;
    }

    fn move_pointer(&mut self, host: &mut impl Host, place: [i32; 2]) {
        if self.pointers.is_empty() {
            return;
        }
        self.enter_pointer(host, place);
        let ms = host.ms() as u32;
        let [x, y] = [0, 1].map(|axis| place[axis].wrapping_sub(self.under_pointer_at[axis]));
        self.send_to_pointers(host, |id| pointer::motion(id, ms, Fixed(x), Fixed(y)));
    }

    fn has_lock(&self) -> bool {
        let of_window = |surface: Id| self.objects.surface(surface).is_some();
        self.objects.iter().any(|object| matches!(object.kind, Kind::PointerLock { surface, .. } if of_window(surface)))
    }

    fn hold_pointer(&mut self, host: &mut impl Host, is_held: bool) {
        let mut changed = Vec::new();
        for object in self.objects.iter_mut() {
            if let Kind::PointerLock { is_active, .. } = &mut object.kind
                && *is_active != is_held
                && changed.try_reserve(1).is_ok()
            {
                *is_active = is_held;
                changed.push(object.id);
            }
        }
        for id in changed {
            self.send(host, if is_held { pointer_lock::locked(id) } else { pointer_lock::unlocked(id) });
        }
    }

    fn move_by(&mut self, host: &mut impl Host, [right, down]: [i32; 2]) {
        const US_PER_MS: u64 = 1000;
        let us = host.ms() * US_PER_MS;
        let mut ids = Vec::new();
        for object in self.objects.iter() {
            if matches!(object.kind, Kind::Stateless(Interface::RelativePointer)) && ids.try_reserve(1).is_ok() {
                ids.push(object.id);
            }
        }
        let [x, y] = [right, down].map(|by| move || Fixed(by));
        for id in ids {
            self.send(host, relative_pointer::motion(id, (us >> 32) as u32, us as u32, x(), y(), x(), y()));
        }
        self.send_frames(host);
    }

    fn send_frames(&mut self, host: &mut impl Host) {
        for index in 0..self.pointers.len() {
            let input = self.pointers[index];
            if input.version >= FRAMES_SINCE {
                self.send(host, pointer::frame(input.id));
            }
        }
    }

    fn press_button(&mut self, host: &mut impl Host, place: [i32; 2], button: u32, is_pressed: bool) {
        if self.pointers.is_empty() {
            return;
        }
        self.enter_pointer(host, place);
        let (serial, ms) = (self.next_serial(), host.ms() as u32);
        self.send_to_pointers(host, |id| pointer::button(id, serial, ms, button, is_pressed.into()));
    }

    fn turn_wheel(&mut self, host: &mut impl Host, place: [i32; 2], down: i32) {
        const WHEEL: u32 = 0;
        const PIXELS_PER_TURN: i32 = 10;
        if self.pointers.is_empty() {
            return;
        }
        self.enter_pointer(host, place);
        let ms = host.ms() as u32;
        for index in 0..self.pointers.len() {
            let input = self.pointers[index];
            if input.version >= FRAMES_SINCE {
                self.send(host, pointer::axis_source(input.id, WHEEL));
                self.send(host, pointer::axis_discrete(input.id, VERTICAL, down));
            }
            self.send(host, pointer::axis(input.id, ms, VERTICAL, Fixed(down.wrapping_mul(PIXELS_PER_TURN))));
            if input.version >= FRAMES_SINCE {
                self.send(host, pointer::frame(input.id));
            }
        }
    }

    pub fn enter_keyboard(&mut self, host: &mut impl Host) {
        if self.has_keyboard || self.window == NO_OBJECT || self.keyboards.is_empty() {
            return;
        }
        let (serial, window) = (self.next_serial(), self.window);
        self.send_to_keyboards(host, |id| keyboard::enter(id, serial, window, &[]));
        self.send_modifiers(host, Modifiers::NONE);
        self.has_keyboard = true;
    }

    fn leave_keyboard(&mut self, host: &mut impl Host) {
        if core::mem::replace(&mut self.has_keyboard, false) && self.window != NO_OBJECT {
            let (serial, window) = (self.next_serial(), self.window);
            self.send_to_keyboards(host, |id| keyboard::leave(id, serial, window));
        }
    }

    fn send_modifiers(&mut self, host: &mut impl Host, modifiers: Modifiers) {
        let serial = self.next_serial();
        self.send_to_keyboards(host, |id| keyboard::modifiers(id, serial, modifiers.0, 0, 0, 0));
    }

    fn press_key(&mut self, host: &mut impl Host, modifiers: Modifiers, key: u32, is_pressed: bool) {
        if self.keyboards.is_empty() {
            return;
        }
        self.enter_keyboard(host);
        self.send_modifiers(host, modifiers);
        let (serial, ms) = (self.next_serial(), host.ms() as u32);
        self.send_to_keyboards(host, |id| keyboard::key(id, serial, ms, key, is_pressed.into()));
    }
}

impl<H: Host> Server<H> {
    pub fn focus(&mut self, client: Option<usize>) {
        if self.focused != client {
            while let Some(key) = self.pressed.pop() {
                self.modifiers.change(key, false);
                self.send_key(key, false);
            }
            self.on_client(self.known(self.focused), |client, host| {
                client.close_popups(host);
                client.leave_keyboard(host);
            });
            self.focused = client;
        }
        self.on_client(self.known(client), |client, host| client.enter_keyboard(host));
        for (index, place) in self.clients.iter_mut().enumerate() {
            if let Some(known) = place {
                known.hold_pointer(&mut self.host, client == Some(index));
            }
        }
    }

    /// A game that turns the view with the mouse wants its movement and not its place.
    pub fn holds_pointer(&self, client: usize) -> bool {
        self.focused == Some(client) && self.client(client).is_some_and(Client::has_lock)
    }

    pub fn move_by(&mut self, movement: [i32; 2]) {
        self.on_client(self.with_keyboard(), |client, host| client.move_by(host, movement));
    }

    pub fn put_pointer_over(&mut self, client: Option<usize>) {
        self.under_pointer = client;
    }

    fn known(&self, client: Option<usize>) -> Option<usize> {
        client.filter(|&client| client < MOST_CLIENTS && self.clients[client].is_some())
    }

    pub(crate) fn with_keyboard(&self) -> Option<usize> {
        self.known(self.focused).or_else(|| self.largest())
    }

    fn with_pointer(&self) -> Option<usize> {
        self.known(self.under_pointer).or_else(|| self.with_keyboard())
    }

    fn on_client(&mut self, client: Option<usize>, run: impl FnOnce(&mut Client<H::Memory>, &mut H)) {
        if let Some(client) = client.and_then(|client| self.clients[client].as_mut()) {
            run(client, &mut self.host);
        }
    }

    pub fn leave_pointer(&mut self) {
        self.clients.iter_mut().flatten().for_each(|client| client.leave_pointer(&mut self.host));
    }

    pub fn move_pointer(&mut self, place: [i32; 2]) {
        self.on_client(self.with_pointer(), |client, host| client.move_pointer(host, place));
    }

    pub fn press_button(&mut self, place: [i32; 2], button: u32, is_pressed: bool) {
        if is_pressed {
            self.latency.start(&self.host);
        }
        self.on_client(self.with_pointer(), |client, host| client.press_button(host, place, button, is_pressed));
    }

    pub fn turn_wheel(&mut self, place: [i32; 2], down: i32) {
        self.latency.start(&self.host);
        if down != 0 {
            self.on_client(self.with_pointer(), |client, host| client.turn_wheel(host, place, down));
        }
    }

    pub fn press_key(&mut self, key: u32, is_pressed: bool) {
        if is_pressed && modifier(key).is_none() {
            self.latency.start(&self.host);
        }
        let known = self.pressed.iter().position(|&pressed| pressed == key);
        match known {
            // A held key repeats, but clients count its time themselves.
            Some(_) if is_pressed => return,
            Some(place) => {
                self.pressed.swap_remove(place);
            }
            None if is_pressed && self.pressed.try_reserve(1).is_ok() => self.pressed.push(key),
            None => {}
        }
        self.modifiers.change(key, is_pressed);
        self.send_key(key, is_pressed);
    }

    fn send_key(&mut self, key: u32, is_pressed: bool) {
        let modifiers = self.modifiers;
        self.on_client(self.with_keyboard(), |client, host| client.press_key(host, modifiers, key, is_pressed));
    }
}
