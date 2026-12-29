use desktop::Line;
use desktop::system::{Change, Client, Clients, Wish};
use draw::Surface;
use web::entity;

use wayland::Closing;

use super::Kernel;
use crate::log;
use crate::processes::Process;
use crate::wayland::{pixels, with_server};

const LINUX_LEFT_BUTTON: u32 = 0x110;

fn in_letters_of_the_font(title: &[u8]) -> Line {
    let mut line = Line::EMPTY;
    for character in title.utf8_chunks().flat_map(|part| part.valid().chars()) {
        line.add(&[entity::ascii(character.into())]);
    }
    line
}

impl Clients for Kernel {
    const MOST_CLIENTS: usize = wayland::MOST_WINDOWS;

    fn client(&self, index: usize) -> Option<Client> {
        with_server(|server| {
            let process = server.process(index)?;
            Some(Client {
                process,
                has_window: server.has_window(index),
                size: server.size(index),
                draws_own_frame: server.draws_own_frame(index),
            })
        })
    }

    fn client_title(&self, index: usize) -> Line {
        with_server(|server| in_letters_of_the_font(server.title(index)))
    }

    fn client_app(&self, index: usize) -> Line {
        with_server(|server| Line::new(server.app(index)))
    }

    fn draw_client(&self, index: usize, surface: &mut Surface, x: i32, y: i32) -> bool {
        with_server(|server| {
            let mut has_layer = false;
            server.visit_layers(index, |layer| {
                has_layer = true;
                let Some((pixels, row)) = pixels(&layer) else { return };
                let size = [layer.layout.width, layer.layout.height].map(|size| size as usize);
                let has_alpha = layer.layout.format == wayland::Format::Argb;
                let picture = draw::Layer { pixels, size, row, has_alpha };
                surface.draw_layer(x.wrapping_add(layer.x), y.wrapping_add(layer.y), &picture);
            });
            has_layer
        })
    }

    fn take_client_change(&mut self, index: usize) -> Option<Change> {
        Some(match with_server(|server| server.take_change(index))? {
            wayland::Change::Window => Change::Window,
            wayland::Change::Part(wayland::Area { x, y, width, height }) => {
                Change::Part { place: [x, y], size: [width, height] }
            }
        })
    }

    fn take_client_wish(&mut self, index: usize) -> Option<Wish> {
        Some(match with_server(|server| server.take_wish(index))? {
            wayland::Wish::Fill => Wish::Fill,
            wayland::Wish::WholeScreen => Wish::WholeScreen,
            wayland::Wish::Restore => Wish::Restore,
            wayland::Wish::Hide => Wish::Hide,
            wayland::Wish::Move => Wish::Move,
        })
    }

    fn resize_client(&mut self, index: usize, size: [i32; 2], is_filled: bool) {
        with_server(|server| server.set_size(index, size.map(|size| size.max(1).cast_unsigned()), is_filled));
    }

    fn close_client(&mut self, index: usize) {
        let process = with_server(|server| match server.close(index) {
            Closing::IsAsked => None,
            Closing::IsStuck => server.process(index),
        });
        if let Some(process) = process.and_then(Process::find) {
            log!("[desktop] pid {} does not answer, so it is ended", process.id());
            process.kill();
        }
    }

    fn focus_client(&mut self, index: usize) {
        with_server(|server| server.focus(Some(index)));
    }

    fn set_client_under_pointer(&mut self, index: Option<usize>) {
        with_server(|server| server.put_pointer_over(index));
    }

    fn pointer_left_client(&mut self) {
        with_server(|server| server.leave_pointer());
    }

    fn pointer_moved_in_client(&mut self, x: i32, y: i32) {
        with_server(|server| server.move_pointer([x, y]));
    }

    fn holds_pointer(&self, client: usize) -> bool {
        with_server(|server| server.holds_pointer(client))
    }

    fn move_client_by(&mut self, movement: [i32; 2]) {
        with_server(|server| server.move_by(movement));
    }

    fn press_button_in_client(&mut self, x: i32, y: i32, button: u32, is_pressed: bool) {
        with_server(|server| server.press_button([x, y], LINUX_LEFT_BUTTON + (button >> 1), is_pressed));
    }

    fn turn_wheel_in_client(&mut self, x: i32, y: i32, down: i32) {
        with_server(|server| server.turn_wheel([x, y], down));
    }

    fn press_key_in_client(&mut self, code: u8, is_pressed: bool) {
        with_server(|server| server.press_key(code.into(), is_pressed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_has_only_letters_that_can_be_drawn() {
        let title = |text: &[u8]| in_letters_of_the_font(text).get().to_vec();
        assert_eq!(title("Caf\u{e9} \u{2014} Mozilla Firefox".as_bytes()), b"Cafe - Mozilla Firefox");
        assert_eq!(title(b"cut in a letter \xE2\x80"), b"cut in a letter ");
    }
}
