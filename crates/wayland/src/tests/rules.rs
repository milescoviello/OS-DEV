use std::vec::Vec;

use super::machine::{FILE_BYTES, Machine};
use crate::Server;

const COMPOSITOR: u32 = 3;
const SHM: u32 = 4;
const SHELL: u32 = 5;
const SEAT: u32 = 6;
const POOL: u32 = 7;

fn request(server: &mut Server<Machine>, object: u32, opcode: u32, arguments: &[u32]) {
    let size = 8 + 4 * arguments.len() as u32;
    let words = [object, size << 16 | opcode].into_iter().chain(arguments.iter().copied());
    let message: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
    server.host_mut().ends[0].receive(&message);
    server.poll();
}

fn connected(room: usize) -> Server<Machine> {
    let mut server = Server::new(Machine::new());
    server.host_mut().connect(room, FILE_BYTES);
    server.host_mut().files[0].room.set(FILE_BYTES);
    server.host_mut().ends[0].files.push_back(0);
    request(&mut server, 1, 1, &[2]);
    for (name, id) in [(1, COMPOSITOR), (4, SHM), (7, SHELL), (6, SEAT)] {
        request(&mut server, 2, 0, &[name, 0, 1, id]);
    }
    request(&mut server, SHM, 0, &[POOL, FILE_BYTES as u32]);
    server
}

fn show(server: &mut Server<Machine>, surface: u32, buffer: u32, [width, height]: [u32; 2]) {
    const XRGB: u32 = 1;
    request(server, POOL, 0, &[buffer, 0, width, height, width * 4, XRGB]);
    request(server, surface, 1, &[buffer, 0, 0]);
    request(server, surface, 6, &[]);
}

fn open_toplevel(server: &mut Server<Machine>, surface: u32, size: [u32; 2]) {
    request(server, COMPOSITOR, 0, &[surface]);
    request(server, SHELL, 2, &[surface + 1, surface]);
    request(server, surface + 1, 1, &[surface + 2]);
    show(server, surface, surface + 3, size);
}

#[test]
fn the_first_toplevel_is_the_window_and_a_cursor_never_is() {
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [32, 16]);
    request(&mut server, COMPOSITOR, 0, &[20]);
    request(&mut server, SEAT, 0, &[21]);
    request(&mut server, 21, 0, &[1, 20, 0, 0]);
    show(&mut server, 20, 22, [24, 24]);
    assert_eq!(server.size(0), [32, 16]);
    open_toplevel(&mut server, 30, [48, 8]);
    assert_eq!(server.size(0), [32, 16]);
    request(&mut server, 10, 0, &[]);
    assert_eq!(server.size(0), [48, 8]);
    request(&mut server, 32, 0, &[]);
    assert_eq!(server.size(0), [0, 0]);
}

#[test]
fn a_full_queue_loses_whole_events() {
    const LONGEST_EVENT: usize = 48;
    let mut server = connected(0);
    (0..2000).for_each(|_| request(&mut server, 1, 1, &[2]));
    server.host_mut().ends[0].room = usize::MAX;
    server.poll();
    let sent = &server.host_mut().ends[0].sent;
    assert!(sent.len() <= 256 << 10 && sent.len() > (256 << 10) - LONGEST_EVENT);
    let mut rest = &sent[..];
    while let Some((header, _)) = rest.split_first_chunk::<8>() {
        rest = &rest[usize::from(u16::from_le_bytes([header[6], header[7]]))..];
    }
    assert!(rest.is_empty());
}

#[test]
fn a_page_is_recognized_by_its_color() {
    let mut server = connected(FILE_BYTES);
    assert!(server.page_with(0x101820).is_none());
    open_toplevel(&mut server, 10, [100, 100]);
    server.host_mut().files[0].color.set(0xFF10_1820);
    let percent = |color| server.page_with(color).map(|page| (page.size, page.layers, page.percent));
    assert_eq!(percent(0x101820), Some(([100, 100], 1, 100)));
    assert_eq!(percent(0x101821), Some(([100, 100], 1, 0)));
}
