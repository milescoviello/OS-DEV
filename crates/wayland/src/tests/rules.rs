use std::vec::Vec;

use super::machine::{FILE_BYTES, Machine};
use crate::{Closing, Server, Wish};

pub const COMPOSITOR: u32 = 3;
pub const SHM: u32 = 4;
pub const SHELL: u32 = 5;
pub const SEAT: u32 = 6;
pub const POOL: u32 = 7;

pub fn request(server: &mut Server<Machine>, object: u32, opcode: u32, arguments: &[u32]) {
    let size = 8 + 4 * arguments.len() as u32;
    let words = [object, size << 16 | opcode].into_iter().chain(arguments.iter().copied());
    let message: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
    server.host_mut().ends[0].receive(&message);
    server.poll();
}

pub fn connected(room: usize) -> Server<Machine> {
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

pub fn show(server: &mut Server<Machine>, surface: u32, buffer: u32, [width, height]: [u32; 2]) {
    const XRGB: u32 = 1;
    request(server, POOL, 0, &[buffer, 0, width, height, width * 4, XRGB]);
    request(server, surface, 1, &[buffer, 0, 0]);
    request(server, surface, 6, &[]);
}

pub fn open_toplevel(server: &mut Server<Machine>, surface: u32, size: [u32; 2]) {
    request(server, COMPOSITOR, 0, &[surface]);
    request(server, SHELL, 2, &[surface + 1, surface]);
    request(server, surface + 1, 1, &[surface + 2]);
    show(server, surface, surface + 3, size);
}

#[test]
fn each_toplevel_is_a_window_and_a_cursor_never_is() {
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [32, 16]);
    request(&mut server, COMPOSITOR, 0, &[20]);
    request(&mut server, SEAT, 0, &[21]);
    request(&mut server, 21, 0, &[1, 20, 0, 0]);
    show(&mut server, 20, 22, [24, 24]);
    assert_eq!(server.size(0), [32, 16]);
    open_toplevel(&mut server, 30, [48, 8]);
    assert_eq!([server.size(0), server.size(1)], [[32, 16], [48, 8]]);
    request(&mut server, 32, 2, &[8, u32::from_le_bytes(*b"seco"), u32::from_le_bytes(*b"nd!\0")]);
    assert_eq!((server.title(0), server.title(1)), (&b"Wayland client"[..], &b"second!"[..]));
    assert!(server.has_window(1) && !server.has_window(2));
    request(&mut server, 10, 0, &[]);
    assert_eq!([server.size(0), server.size(1)], [[0, 0], [48, 8]]);
    open_toplevel(&mut server, 40, [16, 16]);
    assert_eq!(server.size(0), [16, 16], "the place is free again");
    request(&mut server, 32, 0, &[]);
    assert_eq!((server.size(1), server.has_window(1)), ([0, 0], false));
}

#[test]
fn keys_and_the_pointer_go_to_the_window_in_front() {
    const KEYBOARD: u32 = 50;
    const POINTER: u32 = 51;
    const FIRST: u32 = 10;
    const SECOND: u32 = 30;
    let mut server = connected(FILE_BYTES);
    request(&mut server, SEAT, 0, &[POINTER]);
    request(&mut server, SEAT, 1, &[KEYBOARD]);
    open_toplevel(&mut server, FIRST, [32, 16]);
    open_toplevel(&mut server, SECOND, [48, 8]);
    let moves = |server: &mut Server<Machine>, object: u32, enters: u16| {
        let is_move = |event: &(u32, u16, Vec<u32>)| event.0 == object && (enters..enters + 2).contains(&event.1);
        let what = |event: (u32, u16, Vec<u32>)| (if event.1 == enters { "enter" } else { "leave" }, event.2[1]);
        events(server).into_iter().filter(is_move).map(what).collect::<Vec<_>>()
    };
    server.focus(Some(0));
    assert_eq!(moves(&mut server, KEYBOARD, 1), [("enter", FIRST)]);
    server.focus(Some(1));
    assert_eq!(moves(&mut server, KEYBOARD, 1), [("leave", FIRST), ("enter", SECOND)]);
    server.put_pointer_over(Some(0));
    server.move_pointer([3, 3]);
    server.put_pointer_over(Some(1));
    server.move_pointer([3, 3]);
    assert_eq!(moves(&mut server, POINTER, 0), [("enter", FIRST), ("leave", FIRST), ("enter", SECOND)]);
}

#[test]
fn a_client_that_does_not_answer_is_known_as_stuck() {
    const CLOSES: u16 = 1;
    const PONG: u32 = 3;
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [32, 16]);
    open_toplevel(&mut server, 30, [48, 8]);
    events(&mut server);
    assert_eq!(server.close(1), Closing::IsAsked);
    let asked = events(&mut server);
    assert_eq!(asked[0], (32, CLOSES, Vec::new()), "only the second window");
    let (shell, ping, serial) = (asked[1].0, asked[1].1, asked[1].2[0]);
    assert_eq!((shell, ping), (SHELL, 0));
    request(&mut server, SHELL, PONG, &[serial]);
    server.host_mut().now += 10_000;
    assert_eq!(server.close(1), Closing::IsAsked, "it can take its time, but it is alive");
    server.host_mut().now += 10_000;
    assert_eq!(server.close(1), Closing::IsStuck);
}

#[test]
fn an_older_registry_still_gives_objects() {
    let mut server = connected(FILE_BYTES);
    request(&mut server, 1, 1, &[40]);
    server.host_mut().ends[0].sent.clear();
    request(&mut server, 2, 0, &[6, 0, 1, 41]);
    let capabilities = 41_u32.to_le_bytes();
    assert!(server.host_mut().ends[0].sent.starts_with(&capabilities), "the seat says nothing");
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

#[test]
fn a_buffer_of_the_graphics_card_is_fetched_when_it_is_attached() {
    const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
    const BUFFERS: u32 = 40;
    const PARAMETERS: u32 = 41;
    const SURFACE: u32 = 42;
    const BUFFER: u32 = 43;
    let mut server = connected(FILE_BYTES);
    server.host_mut().ends[0].files.push_back(0);
    request(&mut server, 2, 0, &[10, 0, 3, BUFFERS]);
    request(&mut server, BUFFERS, 1, &[PARAMETERS]);
    request(&mut server, PARAMETERS, 1, &[0, 256, 512, 0, 0]);
    request(&mut server, PARAMETERS, 3, &[BUFFER, 100, 50, ARGB8888, 0]);
    request(&mut server, PARAMETERS, 0, &[]);
    request(&mut server, COMPOSITOR, 0, &[SURFACE]);
    assert_eq!(server.host_mut().files[0].fetches.get(), 0);
    for count in 1..=2 {
        request(&mut server, SURFACE, 1, &[BUFFER, 0, 0]);
        request(&mut server, SURFACE, 6, &[]);
        assert_eq!(server.host_mut().files[0].fetches.get(), count);
        request(&mut server, SURFACE, 6, &[]);
        assert_eq!(server.host_mut().files[0].fetches.get(), count, "nothing new was attached");
    }
    let mut layouts = Vec::new();
    server.visit_layers(0, |layer| layouts.push(layer.layout));
    let [layout] = layouts[..] else { panic!("{} layers", layouts.len()) };
    assert_eq!([layout.width, layout.height, layout.row_bytes, layout.start as u32], [100, 50, 512, 256]);
}

#[test]
fn a_graphics_buffer_that_does_not_fit_is_refused() {
    let mut server = connected(FILE_BYTES);
    server.host_mut().ends[0].files.push_back(0);
    request(&mut server, 2, 0, &[10, 0, 3, 40]);
    request(&mut server, 40, 1, &[41]);
    request(&mut server, 41, 1, &[0, 0, 4096, 0, 0]);
    server.host_mut().ends[0].sent.clear();
    request(&mut server, 41, 3, &[43, 1024, 1024, u32::from_le_bytes(*b"XR24"), 0]);
    let sent = &server.host_mut().ends[0].sent;
    assert_eq!((sent[0], sent[4], sent[8]), (1, 0, 41), "an error of the display about the parameters");
}

pub fn events(server: &mut Server<Machine>) -> Vec<(u32, u16, Vec<u32>)> {
    let sent = std::mem::take(&mut server.host_mut().ends[0].sent);
    let (mut rest, mut all) = (&sent[..], Vec::new());
    while let Some((header, _)) = rest.split_first_chunk::<8>() {
        let word = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let (event, after) = rest.split_at(word(6).into());
        let words = event[8..].as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)).collect();
        all.push((u32::from(word(0)), word(4), words));
        rest = after;
    }
    all
}

#[test]
fn a_client_in_front_can_hold_the_pointer_and_hears_its_movement() {
    const CONSTRAINTS: u32 = 50;
    const RELATIVE: u32 = 51;
    const POINTER: u32 = 52;
    const LOCK: u32 = 53;
    const MOVEMENT: u32 = 54;
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [100, 100]);
    request(&mut server, 2, 0, &[12, 0, 1, CONSTRAINTS]);
    request(&mut server, 2, 0, &[11, 0, 1, RELATIVE]);
    request(&mut server, SEAT, 0, &[POINTER]);
    request(&mut server, RELATIVE, 1, &[MOVEMENT, POINTER]);
    server.focus(Some(0));
    assert!(!server.holds_pointer(0));
    request(&mut server, CONSTRAINTS, 1, &[LOCK, 10, POINTER, 0, 2]);
    events(&mut server);
    server.focus(Some(0));
    assert!(server.holds_pointer(0));
    assert_eq!(events(&mut server), [(LOCK, 0, Vec::new())], "locked");
    server.move_by([3, -2]);
    let moved = events(&mut server);
    assert_eq!(
        (moved[0].0, moved[0].1, &moved[0].2[2..]),
        (MOVEMENT, 0, &[768, 512_u32.wrapping_neg(), 768, 512_u32.wrapping_neg()][..])
    );
    server.focus(None);
    assert!(!server.holds_pointer(0));
    assert_eq!(events(&mut server), [(LOCK, 1, Vec::new())], "unlocked");
    server.focus(Some(0));
    request(&mut server, LOCK, 0, &[]);
    assert!(!server.holds_pointer(0));
}

#[test]
fn a_client_knows_when_it_has_the_keyboard_and_which_keys_are_down() {
    const KEYBOARD: u32 = 60;
    const W: u32 = 17;
    const ENTER: u16 = 1;
    const LEAVE: u16 = 2;
    const KEY: u16 = 3;
    const MODIFIERS: u16 = 4;
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [100, 100]);
    request(&mut server, SEAT, 1, &[KEYBOARD]);
    events(&mut server);
    let kinds = |server: &mut Server<Machine>| -> Vec<(u16, Option<u32>)> {
        let of_keyboard = events(server).into_iter().filter(|event| event.0 == KEYBOARD && event.1 != MODIFIERS);
        of_keyboard.map(|(_, kind, words)| (kind, (kind == KEY).then(|| words[3]))).collect()
    };
    server.focus(Some(0));
    assert_eq!(kinds(&mut server), [(ENTER, None)], "without any key");
    (0..3).for_each(|_| server.press_key(W, true));
    assert_eq!(kinds(&mut server), [(KEY, Some(1))], "a held key comes once");
    server.focus(None);
    assert_eq!(kinds(&mut server), [(KEY, Some(0)), (LEAVE, None)], "nothing stays down");
}

/// `libwayland` ends a client that gets an event without a function for it.
#[test]
fn a_client_gets_only_the_events_of_the_version_that_it_asked_for() {
    const OUTPUT: u32 = 5;
    const RENDER_NODE: u32 = 9;
    const BUFFERS: u32 = 10;
    let of_versions: [(u32, u32, &[u16]); 9] = [
        (OUTPUT, 1, &[0, 1]),
        (OUTPUT, 2, &[0, 1, 2, 3]),
        (OUTPUT, 4, &[0, 1, 2, 3, 4, 5]),
        (SEAT, 1, &[0]),
        (SEAT, 2, &[0, 1]),
        (RENDER_NODE, 1, &[0, 1]),
        (RENDER_NODE, 2, &[0, 1, 3]),
        (BUFFERS, 2, &[0]),
        (BUFFERS, 3, &[0, 1]),
    ];
    let mut server = connected(FILE_BYTES);
    server.host_mut().has_render_node = true;
    for ((name, version, expected), id) in of_versions.into_iter().zip(50..) {
        events(&mut server);
        request(&mut server, 2, 0, &[name, 0, version, id]);
        let mut kinds: Vec<_> =
            events(&mut server).into_iter().filter(|event| event.0 == id).map(|event| event.1).collect();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds, expected, "global {name} in version {version}");
    }
}

#[test]
fn a_client_draws_no_frame_of_its_own() {
    const MANAGER: u32 = 60;
    const DECORATION: u32 = 61;
    const FOR_ITSELF: u32 = 1;
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, 10, [32, 16]);
    request(&mut server, 2, 0, &[13, 0, 1, MANAGER]);
    events(&mut server);
    request(&mut server, MANAGER, 1, &[DECORATION, 12]);
    assert_eq!(events(&mut server), [(DECORATION, 0, [2].into())]);
    request(&mut server, DECORATION, 1, &[FOR_ITSELF]);
    let told = events(&mut server);
    assert_eq!(told[0], (DECORATION, 0, [2].into()), "it stays the server's");
    assert!(told[1..].iter().any(|event| event.0 == 11), "the window has to answer once more");
}

#[test]
fn a_client_that_says_where_its_window_is_has_its_own_frame() {
    const MANAGER: u32 = 60;
    const TILED: [u32; 4] = [5, 6, 7, 8];
    let mut server = connected(FILE_BYTES);
    request(&mut server, 2, 0, &[7, 0, 3, 40]);
    events(&mut server);
    open_toplevel(&mut server, 10, [32, 16]);
    let told = events(&mut server);
    let (_, _, configured) = told.iter().find(|event| (event.0, event.1) == (12, 0)).unwrap();
    assert!(configured.ends_with(&TILED), "without a shadow: {configured:?}");
    assert!(!server.draws_own_frame(0));
    request(&mut server, 11, 3, &[4, 2, 24, 12]);
    assert!(server.draws_own_frame(0));
    assert_eq!(server.size(0), [24, 12], "without the shadow");
    let mut places = Vec::new();
    server.visit_layers(0, |layer| places.push([layer.x, layer.y]));
    assert_eq!(places, [[-4, -2]]);
    request(&mut server, 12, 5, &[SEAT, 1]);
    assert_eq!(server.take_wish(0), Some(Wish::Move));
    request(&mut server, 12, 13, &[]);
    assert_eq!(server.take_wish(0), Some(Wish::Hide));
    request(&mut server, 2, 0, &[13, 0, 1, MANAGER]);
    request(&mut server, MANAGER, 1, &[MANAGER + 1, 12]);
    assert!(!server.draws_own_frame(0), "it wants the server's");
}
