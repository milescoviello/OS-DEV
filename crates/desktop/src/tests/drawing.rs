use std::vec::Vec;

use draw::Rect;

use super::machine::{FakeClient, HEIGHT, Machine, WIDTH};
use super::{STEPS, Test, act, new_desktop, picture};
use crate::Desktop;
use crate::layout::Half;
use crate::overlays::Context;
use crate::system::{Change, System, Wish};
use crate::windows::Content;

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
    let inside = [filled.width - 14, filled.height - 40];
    assert_eq!(sizes(&mut desktop), [(inside, true)]);
    desktop.system.clients[0].size = inside.map(|size| size as usize);
    assert_eq!(sizes(&mut desktop), []);
    desktop.system.client_wish = Some(Wish::Restore);
    assert_eq!(sizes(&mut desktop), [([200, 100], false)]);
}

#[test]
fn a_client_that_is_too_large_fills_the_screen() {
    let desktop = with_client([WIDTH, HEIGHT]);
    let filled = desktop.layout.half(Half::Both);
    assert_eq!(desktop.windows.front().unwrap().area, filled);
    assert_eq!(desktop.system.asked_sizes, [([filled.width - 14, filled.height - 40], true)]);
}
