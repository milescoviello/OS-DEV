use std::vec::Vec;

use super::machine::{FILE_BYTES, Machine};
use super::rules::{COMPOSITOR, SHELL, connected, events, open_toplevel, request, show};
use crate::{Area, Change, Server, Wish};

const WINDOW: u32 = 10;
const TOPLEVEL: u32 = 12;
const FIRST_BUFFER: u32 = 13;
const SECOND_BUFFER: u32 = 20;
const FRAME: u32 = 70;

const ATTACH: u32 = 1;
const DAMAGE: u32 = 2;
const ASK_FOR_FRAME: u32 = 3;
const COMMIT: u32 = 6;

fn with_window(size: [u32; 2]) -> Server<Machine> {
    let mut server = connected(FILE_BYTES);
    open_toplevel(&mut server, WINDOW, size);
    server.tick();
    changes(&mut server);
    events(&mut server);
    server
}

fn changes(server: &mut Server<Machine>) -> Vec<Change> {
    core::iter::from_fn(|| server.take_change(0)).collect()
}

fn part(x: i32, y: i32, width: i32, height: i32) -> Change {
    Change::Part(Area { x, y, width, height })
}

fn returned(server: &mut Server<Machine>) -> Vec<u32> {
    const RELEASE: u16 = 0;
    let of_buffers = |event: &(u32, u16, Vec<u32>)| [FIRST_BUFFER, SECOND_BUFFER].contains(&event.0);
    events(server).iter().filter(|event| of_buffers(event) && event.1 == RELEASE).map(|event| event.0).collect()
}

#[test]
fn a_shown_buffer_comes_back_when_another_one_replaces_it() {
    let mut server = with_window([32, 16]);
    request(&mut server, WINDOW, COMMIT, &[]);
    assert_eq!(returned(&mut server), [], "the picture is still on the screen");
    show(&mut server, WINDOW, SECOND_BUFFER, [32, 16]);
    assert_eq!(returned(&mut server), [FIRST_BUFFER]);
    request(&mut server, WINDOW, ATTACH, &[SECOND_BUFFER, 0, 0]);
    request(&mut server, WINDOW, COMMIT, &[]);
    assert_eq!(returned(&mut server), []);
    request(&mut server, WINDOW, ATTACH, &[0, 0, 0]);
    request(&mut server, WINDOW, COMMIT, &[]);
    assert_eq!(returned(&mut server), [SECOND_BUFFER]);
}

#[test]
fn only_what_a_client_drew_has_changed() {
    let mut server = with_window([100, 80]);
    request(&mut server, WINDOW, COMMIT, &[]);
    assert_eq!(changes(&mut server), []);
    request(&mut server, WINDOW, DAMAGE, &[90, 70, i32::MAX as u32, i32::MAX as u32]);
    assert_eq!(changes(&mut server), [], "not before the commit");
    request(&mut server, WINDOW, COMMIT, &[]);
    assert_eq!(changes(&mut server), [part(90, 70, 10, 10)]);

    const CHILD: u32 = 30;
    request(&mut server, COMPOSITOR, 0, &[CHILD]);
    request(&mut server, 2, 0, &[2, 0, 1, 31]);
    request(&mut server, 31, 1, &[32, CHILD, WINDOW]);
    request(&mut server, 32, 1, &[5, 6]);
    show(&mut server, CHILD, SECOND_BUFFER, [20, 20]);
    assert_eq!(changes(&mut server), [Change::Window], "a new picture");
    request(&mut server, CHILD, DAMAGE, &[1, 2, 3, 4]);
    request(&mut server, CHILD, COMMIT, &[]);
    assert_eq!(changes(&mut server), [part(6, 8, 3, 4)]);
}

#[test]
fn a_client_draws_again_after_its_picture_was_shown() {
    let mut server = with_window([32, 16]);
    let answered = |server: &mut Server<Machine>| events(server).iter().any(|event| event.0 == FRAME);
    request(&mut server, WINDOW, DAMAGE, &[0, 0, 8, 8]);
    request(&mut server, WINDOW, ASK_FOR_FRAME, &[FRAME]);
    server.tick();
    assert!(!answered(&mut server), "a request counts from the commit on");
    request(&mut server, WINDOW, COMMIT, &[]);
    server.tick();
    assert!(!answered(&mut server), "nobody took the new picture yet");
    changes(&mut server);
    server.tick();
    assert!(answered(&mut server));
}

#[test]
fn a_menu_is_in_front_and_does_not_make_the_window_larger() {
    const POSITIONER: u32 = 40;
    const MENU: u32 = 41;
    const POPUP: u32 = 43;
    let mut server = with_window([100, 80]);
    request(&mut server, SHELL, 1, &[POSITIONER]);
    request(&mut server, POSITIONER, 1, &[50, 40]);
    request(&mut server, POSITIONER, 2, &[90, 10, 5, 5]);
    request(&mut server, POSITIONER, 3, &[6]);
    request(&mut server, POSITIONER, 4, &[8]);
    request(&mut server, POSITIONER, 5, &[3]);
    request(&mut server, COMPOSITOR, 0, &[MENU]);
    request(&mut server, SHELL, 2, &[MENU + 1, MENU]);
    events(&mut server);
    request(&mut server, MENU + 1, 2, &[POPUP, WINDOW + 1, POSITIONER]);
    assert_eq!(events(&mut server)[0], (POPUP, 0, Vec::from([50, 15, 50, 40])), "moved left to be inside");
    request(&mut server, MENU + 1, 3, &[3, 4, 50, 40]);
    show(&mut server, MENU, SECOND_BUFFER, [60, 90]);
    let mut layers = Vec::new();
    server.visit_layers(0, |layer| layers.push([layer.x, layer.y, layer.layout.width as i32]));
    assert_eq!(layers, [[0, 0, 100], [47, 11, 60]], "its shadow is around it");
    assert_eq!(server.size(0), [100, 80]);

    server.focus(Some(0));
    events(&mut server);
    server.focus(None);
    assert!(events(&mut server).contains(&(POPUP, 1, Vec::new())), "a click elsewhere closes it");
}

#[test]
fn a_window_hears_its_new_size_once() {
    const CONFIGURE: u16 = 0;
    let mut server = with_window([32, 16]);
    let sizes = |server: &mut Server<Machine>| -> Vec<Vec<u32>> {
        let all = events(server).into_iter().filter(|event| (event.0, event.1) == (TOPLEVEL, CONFIGURE));
        all.map(|event| event.2).collect()
    };
    (0..3).for_each(|_| server.set_size(0, [300, 200], true));
    assert_eq!(sizes(&mut server), [[300, 200, 8, 1, 4]]);
    request(&mut server, TOPLEVEL, 11, &[0]);
    assert_eq!((server.take_wish(0), server.take_wish(0)), (Some(Wish::WholeScreen), None));
    assert_eq!(sizes(&mut server), [[300, 200, 8, 2, 4]]);
    request(&mut server, TOPLEVEL, 12, &[]);
    assert_eq!(
        (server.take_wish(0), sizes(&mut server)),
        (Some(Wish::Fill), Vec::from([Vec::from([300, 200, 8, 1, 4])]))
    );
    request(&mut server, TOPLEVEL, 10, &[]);
    assert_eq!(server.take_wish(0), Some(Wish::Restore));
}
