use std::vec::Vec;

use draw::Rect;

use super::machine::{FakeClient, HEIGHT, Machine, WIDTH};
use super::{STEPS, Test, act, new_desktop, picture};
use crate::Desktop;
use crate::layout::Half;
use crate::menu::{Menu, Place};
use crate::overlays::Context;
use crate::paint::Area;
use crate::system::{Change, Pointer, System, Wish};
use crate::windows::{Button, Content, TITLE_HEIGHT};

fn client(size: [usize; 2]) -> FakeClient {
    FakeClient { is_used: true, is_ready: true, size, process: 9, ..FakeClient::default() }
}

fn with_client(size: [usize; 2]) -> Test {
    let mut desktop = new_desktop();
    desktop.system.clients[0] = client(size);
    desktop.step();
    desktop.step();
    desktop.system.shown_parts.clear();
    desktop
}

fn assert_whole(desktop: &mut Test, when: &str) {
    let shown = desktop.scene.clone();
    desktop.draw_scene();
    let wrong = shown.iter().zip(&desktop.scene).position(|(shown, right)| shown != right);
    let place = wrong.map(|place| [place % WIDTH, place / WIDTH]);
    assert_eq!(place, None, "{when}: the first wrong pixel");
    desktop.scene = shown;
}

#[test]
fn a_screen_drawn_in_parts_is_like_one_drawn_at_once() {
    const SESSIONS: u64 = 20;
    let picture = picture();
    for session in 0..SESSIONS {
        let mut desktop = Desktop::new([WIDTH, HEIGHT], Machine::new(1000 + session, picture.clone())).unwrap();
        for step in 0..STEPS {
            act(&mut desktop);
            desktop.step();
            let changes_by_itself = |content: &Content<usize>| matches!(content, Content::Machine | Content::Files(_));
            if !desktop.windows.list().iter().any(|window| changes_by_itself(&window.content)) {
                assert_whole(&mut desktop, &std::format!("session {session}, step {step}"));
            }
        }
    }
}

#[test]
fn only_the_changed_part_of_a_client_is_shown() {
    let mut desktop = with_client([200, 100]);
    let canvas = desktop.windows.front().unwrap().canvas();
    let part = Change::Part { place: [190, 10], size: [50, 20] };
    desktop.system.client_changes.push((0, part));
    desktop.step();
    let pointer = desktop.system.pointer();
    let [width, height] = Machine::CURSOR_SIZE;
    let cursor = Rect::new(pointer.x, pointer.y, width, height);
    assert_eq!(desktop.system.shown_parts, [Rect::new(canvas.x + 190, canvas.y + 10, 10, 20), cursor]);
    desktop.system.shown_parts.clear();
    desktop.step();
    assert_eq!(desktop.system.shown_parts, []);
}

#[test]
fn a_menu_stays_in_front_of_a_client_that_draws() {
    let mut desktop = with_client([400, 300]);
    let canvas = desktop.windows.front().unwrap().canvas();
    desktop.overlays.context = Some(Context::new(&desktop.layout, None, [canvas.x + 20, canvas.y + 20]));
    desktop.needs_drawing = true;
    desktop.show();
    desktop.system.client_changes.push((0, Change::Window));
    desktop.step();
    assert_whole(&mut desktop, "with a menu");
}

#[test]
fn a_hidden_client_waits_until_it_is_seen() {
    let mut desktop = with_client([200, 100]);
    let index = desktop.windows.len() - 1;
    desktop.windows.hide(index);
    desktop.system.client_changes.push((0, Change::Window));
    desktop.step();
    assert_eq!(desktop.system.client_changes, [(0, Change::Window)]);
    desktop.windows.go_to(1);
    desktop.step();
    assert_eq!(desktop.system.client_changes, [(0, Change::Window)]);
    desktop.windows.go_to(0);
    desktop.windows.raise(0);
    desktop.step();
    assert_eq!(desktop.system.client_changes, []);
}

#[test]
fn a_client_hears_the_size_of_what_is_seen_of_it() {
    let mut desktop = with_client([200, 100]);
    assert_eq!(desktop.system.asked_sizes, [], "its own size fits");
    let filled = desktop.layout.half(Half::Both);
    let sizes = |desktop: &mut Test| -> Vec<([i32; 2], bool)> {
        (0..3).for_each(|_| desktop.step());
        core::mem::take(&mut desktop.system.asked_sizes)
    };
    desktop.system.client_wish = Some(Wish::Fill);
    let inside = [filled.width - 2, filled.height - TITLE_HEIGHT - 1];
    assert_eq!(sizes(&mut desktop), [(inside, true)]);
    desktop.system.clients[0].size = inside.map(|size| size as usize);
    assert_eq!(sizes(&mut desktop), []);
    desktop.system.client_wish = Some(Wish::Restore);
    assert_eq!(sizes(&mut desktop), [([200, 100], false)]);
}

#[test]
fn a_client_that_would_reach_below_the_dock_fills_the_screen() {
    for first in [[200, 500], [1, 1]] {
        let mut desktop = with_client(first);
        desktop.system.clients[0].size = [200, 500];
        desktop.step();
        assert_eq!(desktop.windows.front().unwrap().area, desktop.layout.half(Half::Both), "{first:?}");
        desktop.windows.front_mut().unwrap().restore();
        let area = desktop.windows.front().unwrap().area;
        assert!(area.bottom() < desktop.layout.dock(1).y && area.right() < WIDTH as i32, "{area:?}");
    }
}

#[test]
fn a_client_that_took_the_size_of_its_window_stays_in_its_place() {
    let mut desktop = with_client([200, 100]);
    let window = desktop.windows.front_mut().unwrap();
    window.area = Area { x: 20, y: 50, width: window.area.width + 90, height: window.area.height + 60 };
    let area = window.area;
    desktop.step();
    let [width, height] = desktop.system.asked_sizes[0].0;
    desktop.system.clients[0].size = [width as usize, height as usize];
    desktop.step();
    assert_eq!(desktop.windows.front().unwrap().area, area);
}

#[test]
fn a_client_that_is_too_large_fills_the_screen() {
    let desktop = with_client([WIDTH, HEIGHT]);
    let filled = desktop.layout.half(Half::Both);
    assert_eq!(desktop.windows.front().unwrap().area, filled);
    assert_eq!(desktop.system.asked_sizes, [([filled.width - 2, filled.height - TITLE_HEIGHT - 1], true)]);
}

fn click(desktop: &mut Test, [x, y]: [i32; 2]) {
    (desktop.system.pointer.x, desktop.system.pointer.y) = (x, y);
    for buttons in [0, 1, 0] {
        desktop.system.pointer.buttons = buttons;
        desktop.step();
    }
}

fn middle(area: Area) -> [i32; 2] {
    [area.x + area.width / 2, area.y + area.height / 2]
}

fn click_dock(desktop: &mut Test, index: usize) {
    let item = desktop.layout.dock_item(index, desktop.docked().len()).unwrap();
    click(desktop, middle(item));
}

#[test]
fn a_client_gets_the_whole_screen_and_gives_it_back() {
    let mut desktop = with_client([200, 100]);
    let before = desktop.windows.front().unwrap().area;
    desktop.system.client_wish = Some(Wish::WholeScreen);
    (0..2).for_each(|_| desktop.step());
    let window = desktop.windows.front().unwrap();
    assert_eq!((window.canvas(), desktop.has_whole_screen()), (desktop.layout.screen(), true));
    assert_eq!(desktop.system.asked_sizes, [([WIDTH as i32, HEIGHT as i32], true)]);
    assert_whole(&mut desktop, "with the whole screen");
    desktop.system.client_wish = Some(Wish::Restore);
    desktop.step();
    assert_eq!((desktop.windows.front().unwrap().area, desktop.has_whole_screen()), (before, false));
}

#[test]
fn a_client_with_its_own_title_bar_gets_no_other_and_moves_its_window() {
    let mut desktop = with_client([200, 100]);
    desktop.system.clients[0].draws_own_frame = true;
    (0..2).for_each(|_| desktop.step());
    let window = desktop.windows.front().unwrap();
    let area = window.area;
    assert_eq!((window.title_bar().height, window.canvas()), (0, area.grown(-1)));
    assert_whole(&mut desktop, "without a title bar");
    let [x, y] = [area.x + 50, area.y + 10];
    desktop.system.pointer = Pointer { x, y, buttons: 1 };
    desktop.step();
    desktop.system.client_wish = Some(Wish::Move);
    desktop.step();
    (desktop.system.pointer.x, desktop.system.pointer.y) = (x + 30, y + 40);
    desktop.step();
    let moved = desktop.windows.front().unwrap().area;
    assert_eq!([moved.x - area.x, moved.y - area.y], [30, 40]);
    desktop.system.pointer.buttons = 0;
    desktop.step();
    desktop.system.client_wish = Some(Wish::Hide);
    desktop.step();
    assert!(desktop.windows.front().unwrap().is_hidden);
}

#[test]
fn the_dock_starts_shows_and_hides_a_program() {
    const FILES: usize = 3;
    let mut desktop = new_desktop();
    (0..4).for_each(|_| desktop.step());
    let files = |desktop: &Test| {
        let windows = desktop.windows.list().iter().filter(|window| matches!(window.content, Content::Files(_)));
        windows.map(|window| window.is_hidden).collect::<Vec<_>>()
    };
    let mut seen = Vec::new();
    for _ in 0..4 {
        click_dock(&mut desktop, FILES);
        seen.push(files(&desktop));
    }
    assert_eq!(seen, [[false], [true], [false], [true]]);
}

#[test]
fn the_dock_makes_room_and_comes_back_at_the_edge() {
    let mut desktop = with_client([200, 100]);
    let bottom = HEIGHT as i32 - 1;
    let shown_at = |desktop: &mut Test, y| {
        (desktop.system.pointer.x, desktop.system.pointer.y) = (WIDTH as i32 / 2, y);
        desktop.step();
        assert_whole(desktop, "with the pointer there");
        desktop.dock_is_shown()
    };
    assert!(shown_at(&mut desktop, 200));
    let fill = desktop.windows.front().unwrap().button(Button::Fill);
    click(&mut desktop, middle(fill));
    let places = [200, bottom, bottom - 40, 200, bottom - 40];
    assert_eq!(places.map(|y| shown_at(&mut desktop, y)), [false, true, true, false, false]);
}

#[test]
fn a_click_on_a_number_goes_to_that_workspace() {
    let mut desktop = with_client([200, 100]);
    let third = desktop.layout.workspace(2);
    click(&mut desktop, middle(third));
    assert_eq!((desktop.windows.current(), desktop.windows.len()), (2, 0));
}

#[test]
fn a_pointer_that_rests_on_the_menu_does_not_choose() {
    let mut desktop = with_client([200, 100]);
    let area = Menu::area(&desktop.layout);
    [desktop.system.pointer.x, desktop.system.pointer.y] = [area.x + area.width / 2, area.y + 110];
    desktop.step();
    desktop.overlays.menu = Some(Menu::new());
    desktop.step();
    let place = |desktop: &Test| desktop.overlays.menu.as_ref().map(Menu::place);
    assert_eq!(place(&desktop), Some(Place::Pinned(0)));
    desktop.system.pointer.x += 1;
    desktop.step();
    assert_eq!(place(&desktop), Some(Place::Pinned(3)));
}

#[test]
fn a_program_without_a_window_that_ends_changes_nothing_on_the_screen() {
    let mut desktop = new_desktop();
    (0..3).for_each(|_| desktop.step());
    desktop.needs_drawing = false;
    desktop.system.programs[2].is_used = true;
    for _ in 0..3 {
        desktop.system.now += 1;
        desktop.remove_ended_windows();
    }
    assert!(!desktop.system.programs[2].is_used && !desktop.needs_drawing);
}
