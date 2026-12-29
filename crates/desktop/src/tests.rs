mod drawing;
mod machine;

use std::format;
use std::vec::Vec;

use testkit::{Fold, Recording, Rng};

use crate::Area;
use crate::Desktop;
use crate::keys::linux_code;
use crate::system::Change;
use crate::wallpaper;
use crate::windows::Content;
use crate::windows::{BUTTONS, TITLE_HEIGHT};
use machine::{CLIENTS, HEIGHT, Machine, PICTURE, PROGRAMS, WIDTH};

const SESSIONS: u64 = 60;
const STEPS: usize = 150;

type Test = Desktop<Machine>;

fn number(rng: &mut Rng) -> i32 {
    rng.next_u64() as u32 as i32
}

fn below(value: i32, limit: i32) -> i32 {
    (value.cast_unsigned() % limit.cast_unsigned()) as i32
}

fn is_files(desktop: &Test, index: usize) -> bool {
    matches!(desktop.windows.list()[index].content, Content::Files(_))
}

fn has_files_in_front(desktop: &Test) -> bool {
    desktop.windows.len().checked_sub(1).is_some_and(|front| is_files(desktop, front))
}

fn next_place(desktop: &mut Test) -> [i32; 2] {
    let (width, height) = (WIDTH as i32, HEIGHT as i32);
    let place = desktop.system.rng.below(8);
    let [mut a, b] = [(); 2].map(|()| number(&mut desktop.system.rng));
    if let Some(context) = desktop.overlays.context.as_ref().filter(|_| place < 5) {
        return [context.area.x + below(a, 170), context.area.y + below(b, 120)];
    }
    let pointer = desktop.system.pointer;
    let is_dragging = pointer.buttons & 1 != 0;
    match place {
        0 => match below(a, 4) {
            1 if is_dragging => return [below(b, width), 5],
            2 if is_dragging => return [5, 100 + below(b, 300)],
            3 if is_dragging => return [width - 5, 100 + below(b, 300)],
            _ => return [below(a, width), below(b, height)],
        },
        1 if b & 1 == 0 => return [below(a, width), below(b >> 1, 32)],
        1 => return [below(a, width), height - 1 - below(b >> 1, 76)],
        2 => return [pointer.x + below(a, 30) - 15, pointer.y + below(b, 30) - 15],
        _ if desktop.windows.len() == 0 => {
            return [pointer.x + below(a, 30) - 15, pointer.y + below(b, 30) - 15];
        }
        _ => {}
    }
    let count = desktop.windows.len() as i32;
    for _ in 0..3 {
        if !is_files(desktop, below(a, count) as usize) {
            a = number(&mut desktop.system.rng);
        }
    }
    let area = desktop.windows.list()[below(a, count) as usize].area;
    let a = (a.cast_unsigned() >> 8) as i32;
    let window = &desktop.windows.list()[below(a.cast_unsigned().rotate_right(3).cast_signed(), count) as usize];
    match place {
        3 => [area.x + below(a, area.width), area.y + below(b, TITLE_HEIGHT)],
        4 => {
            let button = window.button(BUTTONS[below(a, 3) as usize]);
            [button.x + below(a >> 4, button.width), button.y + below(b, button.height)]
        }
        5 => [area.right() - 16 + below(a, 16), area.bottom() - 16 + below(b, 16)],
        6 => [area.x + below(a, area.width), area.y + TITLE_HEIGHT + below(b, area.height - TITLE_HEIGHT)],
        _ => [area.x + 10 + (area.width - 20) / 8 * 8 + below(a, 3), area.y + 42 + below(b, 200)],
    }
}

fn move_pointer(desktop: &mut Test) {
    let [x, y] = next_place(desktop);
    let [x, y] = [x.clamp(0, WIDTH as i32 - 1), y.clamp(0, HEIGHT as i32 - 1)];
    let machine = &mut desktop.system;
    machine.moved[0] += x - machine.pointer.x;
    machine.moved[1] += y - machine.pointer.y;
    (machine.pointer.x, machine.pointer.y) = (x, y);
}

fn press_keys_for_files(machine: &mut Machine) {
    const ORDERS: [&[u8]; 23] = [
        b"dd",
        b"dy",
        b"dn",
        b"nab\n",
        b"nab\x08\n",
        b"nQ\x1b",
        b"r5\n",
        b"r\x08\x08.C\n",
        b"c\x12v",
        b"x\x08v",
        b"x\x12\nv",
        b"w",
        b"\x12w",
        b"o",
        b"\n",
        b"\x12\n",
        b"\x12\x12\n",
        b"\x11\n",
        b"\x08",
        b"\x12\x12\x12w",
        b"\x12\x12\x12\x12\x12w",
        b"\x12\x12\x12\x12c\x11\x11\x11\x11\nv",
        b"\x12\x12\x12\x12x\x11\x11\x11\x11\nv",
    ];
    machine.keys = ORDERS[machine.rng.below(ORDERS.len() as u32)].iter().rev().copied().collect();
}

fn press_keys(machine: &mut Machine) {
    const SPECIAL: [u8; 25] = [
        0x1D, 0x0E, 0x18, 0x0F, 0x10, 0x17, 0x1E, 0x1A, 0x19, 0x1C, 0x11, 0x12, 0x13, 0x14, 0x11, 0x12, b'\n', b'\n',
        27, 27, 8, b'\t', 0x7F, 0x9B, 0,
    ];
    let count = 1 + machine.rng.below(3);
    machine.keys = (0..count)
        .map(|_| {
            let kind = machine.rng.below(8);
            let which = machine.rng.next_u64() as u32 as usize;
            match kind {
                0 => which as u8,
                1 => 32 + (which % 95) as u8,
                _ => SPECIAL[which % (SPECIAL.len() - 1)],
            }
        })
        .collect();
}

fn open_from_end_of_menu(machine: &mut Machine) {
    let right = 2 - machine.rng.below(3);
    let keys = [&[0x19, b'z', b'z', 0x12][..], &[0x14, 0x14][..right], b"\n"].concat();
    machine.keys = keys.into_iter().rev().collect();
}

fn press_raw_keys(machine: &mut Machine) {
    const CODES: [u8; 19] = [
        0x38, 0x38, 0x5B, 0x5B, 0x1D, 0x2A, 0x36, 0x0F, 0x3E, 0x4B, 0x4D, 0x48, 0x50, 0x02, 0x03, 0x04, 0x05, 0x06,
        0x1E,
    ];
    let count = 1 + machine.rng.below(4);
    machine.key_events = (0..count)
        .map(|_| {
            let code = CODES[machine.rng.below(CODES.len() as u32)];
            u16::from(code) | u16::from(machine.rng.below(4) != 0) << 8
        })
        .collect();
}

fn press_chord(machine: &mut Machine) {
    const CHORDS: [[u16; 3]; 8] = [
        [0x4B, 0x38, 0x1D],
        [0x4D, 0x38, 0x1D],
        [0x0F, 0x0F, 0x38],
        [0x0F, 0x38, 0x2A],
        [0x3E, 0x38, 0x38],
        [0x03, 0x5B, 0x5B],
        [0x02, 0x5B, 0x5B],
        [0x04, 0x5B, 0x2A],
    ];
    machine.key_events = CHORDS[machine.rng.below(CHORDS.len() as u32)].to_vec();
}

fn change_programs(machine: &mut Machine) {
    let index = machine.rng.below(PROGRAMS as u32);
    let change = machine.rng.below(6);
    if change < 2 {
        return machine.start_program();
    }
    let program = &mut machine.programs[index];
    if !program.is_used {
        return;
    }
    match change {
        2 => program.is_alive = false,
        3 => program.has_changed = true,
        4 => {
            program.size[0] = if program.size[0] > 0 { 0 } else { 60 + machine.rng.below(300) as i32 };
            program.size[1] = 50;
            program.has_changed = true;
        }
        _ => machine.page = Some(format!("http://192.0.2.{}/", machine.now % 256)),
    }
}

fn change_clients(machine: &mut Machine) {
    let index = machine.rng.below(CLIENTS as u32);
    let rng = &mut machine.rng;
    let client = &mut machine.clients[index];
    match rng.below(8) {
        0..5 => machine.client_changes.push((index, Change::Window)),
        5 => client.is_ready = !client.is_ready,
        6 => client.is_used = !client.is_used,
        _ => {
            client.size = [20 + rng.below(400), 20 + rng.below(380)];
            client.process = 98 + rng.below(12) as i32;
            client.second = [rng.below(100) as i32 - 30, rng.below(100) as i32 - 30];
            client.has_alpha = rng.below(2) == 0;
            machine.client_changes.push((index, Change::Window));
        }
    }
}

fn act(desktop: &mut Test) {
    let has_files_in_front = has_files_in_front(desktop);
    let machine = &mut desktop.system;
    let is_short = machine.rng.below(8) != 0;
    machine.now += machine.rng.below(if is_short { 60 } else { 1500 }) as u64;
    machine.files_changed += u32::from(machine.rng.below(50) == 0);
    if machine.clicks_left > 0 {
        machine.clicks_left -= 1;
        machine.pointer.buttons ^= 1;
        return;
    }
    match machine.rng.below(24) {
        0..7 => move_pointer(desktop),
        7..11 => {
            move_pointer(desktop);
            desktop.system.pointer.buttons ^= 1;
        }
        11 => machine.clicks_left = 4,
        12..14 => {
            if machine.pointer.buttons & 2 == 0 {
                move_pointer(desktop);
            }
            desktop.system.pointer.buttons ^= 2;
        }
        14 => machine.pointer.buttons ^= 4,
        15 => machine.wheel = machine.rng.below(21) as i32 - 10,
        16 if machine.rng.below(3) == 0 => open_from_end_of_menu(machine),
        16..18 if has_files_in_front => press_keys_for_files(machine),
        16..19 => press_keys(machine),
        19 => press_raw_keys(machine),
        20 => press_chord(machine),
        21 => change_programs(machine),
        _ => change_clients(machine),
    }
}

fn picture() -> Vec<u32> {
    let mut rng = Rng::new(0xDE5C);
    (0..PICTURE * PICTURE).map(|_| rng.next_u64() as u32).collect()
}

fn run_session(session: u64, picture: &[u32], recording: &mut Recording) {
    let mut desktop = Desktop::new([WIDTH, HEIGHT], Machine::new(session, picture.to_vec())).unwrap();
    for step in 1..=STEPS {
        desktop.step();
        desktop.system.fold_display();
        if step % 5 == 0 {
            recording.check_fold("steps", &mut desktop.system.fold.borrow_mut());
        }
        if step < STEPS {
            act(&mut desktop);
        }
    }
}

#[test]
fn sessions_go_as_recorded() {
    let mut recording = Recording::open("desktop");
    let picture = picture();
    (0..SESSIONS).for_each(|session| run_session(session, &picture, &mut recording));

    let mut fold = Fold::default();
    for key in 0..=255 {
        let (code, has_shift) = linux_code(key).unwrap_or((0, false));
        fold.number(code);
        fold.number(has_shift);
    }
    recording.check_fold("keys", &mut fold);

    let mut machine = Machine::new(SESSIONS - 1, Vec::new());
    for index in 0..40 {
        let size = [1 + machine.rng.below(200), 1 + machine.rng.below(150)];
        let mut out = std::vec![0; size[0] * size[1]];
        let picture = machine.decode(format!("{index}").as_bytes());
        let fitted = picture.and_then(|(rgba, from)| wallpaper::fit(&rgba, from, &mut out, size).map(|()| from));
        let [width, height] = fitted.unwrap_or([0, 0]).map(|size| size as i64);
        machine.note("picture", [if fitted.is_some() { 0 } else { -1 }, width, height]);
        let bytes: Vec<u8> = out.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
        machine.fold.borrow_mut().bytes(&bytes);
    }
    recording.check_fold("pictures", &mut machine.fold.borrow_mut());
    recording.finish();
}

fn new_desktop() -> Test {
    let mut desktop = Desktop::new([WIDTH, HEIGHT], Machine::new(1, picture())).unwrap();
    desktop.system.now = 5000;
    desktop.step();
    desktop
}

fn count_everywhere(desktop: &Test, is_it: impl Fn(&Content<usize>) -> bool) -> usize {
    desktop.windows.everywhere().filter(|window| is_it(&window.content)).count()
}

#[test]
fn a_client_has_one_window_on_all_workspaces_until_it_ends() {
    let count = |desktop: &Test| count_everywhere(desktop, |content| matches!(content, Content::Client(_)));
    let mut desktop = new_desktop();
    desktop.system.clients[0] =
        machine::FakeClient { is_used: true, is_ready: true, size: [200, 100], process: 9, ..Default::default() };
    desktop.step();
    desktop.windows.go_to(1);
    desktop.step();
    assert_eq!(count(&desktop), 1);
    assert_eq!(desktop.windows.len(), 0);
    desktop.system.clients[0].is_used = false;
    desktop.step();
    assert_eq!(count(&desktop), 0);
}

#[test]
fn the_window_of_a_client_follows_its_size_until_it_fills_the_screen() {
    let mut desktop = new_desktop();
    let client = |size| machine::FakeClient { is_used: true, is_ready: true, size, process: 9, ..Default::default() };
    let canvas = |desktop: &Test| {
        let window = desktop.windows.everywhere().find(|window| window.client() == Some(0)).unwrap();
        [window.canvas().width, window.canvas().height]
    };
    desktop.system.clients[0] = client([1, 1]);
    desktop.step();
    assert_eq!(canvas(&desktop), [1, 1]);
    desktop.system.clients[0] = client([300, 200]);
    desktop.step();
    assert_eq!(canvas(&desktop), [300, 200]);
    let whole = Area::new(0, 0, 640, 400);
    desktop.windows.list_mut().iter_mut().filter(|window| window.client() == Some(0)).for_each(|it| it.put(whole));
    desktop.system.clients[0] = client([310, 210]);
    desktop.step();
    assert_eq!(canvas(&desktop), [638, 400 - TITLE_HEIGHT - 1]);
}

#[test]
fn a_client_gets_the_keys_themselves() {
    const W: u16 = 0x11;
    const RIGHT_ARROW: u16 = 0x24D;
    const RELEASED: u16 = 0x100;
    let mut desktop = new_desktop();
    desktop.system.clients[0] =
        machine::FakeClient { is_used: true, is_ready: true, size: [200, 100], process: 9, ..Default::default() };
    desktop.step();
    desktop.system.client_keys.clear();
    desktop.system.key_events = [W, RIGHT_ARROW, W | RELEASED, RIGHT_ARROW | RELEASED].into_iter().rev().collect();
    desktop.step();
    assert_eq!(desktop.system.client_keys, [(17, true), (106, true), (17, false), (106, false)]);
}

#[test]
fn a_client_that_holds_the_pointer_hears_only_how_it_moves() {
    let mut desktop = new_desktop();
    desktop.system.clients[0] =
        machine::FakeClient { is_used: true, is_ready: true, size: [200, 100], process: 9, ..Default::default() };
    desktop.step();
    let canvas = desktop.windows.list().last().unwrap().canvas();
    let start = [canvas.x + 20, canvas.y + 10];
    (desktop.system.pointer.x, desktop.system.pointer.y) = (start[0], start[1]);
    desktop.system.clients[0].holds_pointer = true;
    desktop.step();
    (desktop.system.pointer.x, desktop.system.moved) = (0, [7, 3]);
    desktop.step();
    assert_eq!(desktop.system.client_movement, [7, -3], "up is negative for a client");
    assert_eq!(desktop.mouse.held_at, Some(start));
    desktop.system.clients[0].holds_pointer = false;
    desktop.step();
    assert_eq!(desktop.mouse.held_at, None);
}

#[test]
fn a_picture_that_is_too_large_gets_a_window_that_fits_once_it_follows_it() {
    let mut desktop = new_desktop();
    desktop.system.programs[0].size = [500, 512];
    desktop.step();
    assert!(desktop.windows.list()[0].area.height > 512);
    desktop.system.programs[0].follows_window = true;
    desktop.step();
    let window = &desktop.windows.list()[0];
    assert!(window.area.bottom() < desktop.layout.dock(1).y, "{:?}", window.area);
    assert_eq!(desktop.system.programs[0].room, [500, window.canvas().height]);
}

#[test]
fn a_program_that_ends_loses_its_window_on_another_workspace() {
    let count = |desktop: &Test| count_everywhere(desktop, |content| matches!(content, Content::Program(_)));
    let mut desktop = new_desktop();
    assert_eq!(count(&desktop), 1);
    desktop.windows.go_to(1);
    desktop.system.programs[0].is_alive = false;
    desktop.step();
    assert_eq!(count(&desktop), 0);
}

#[test]
fn a_program_that_fails_at_once_keeps_its_window_until_a_key_is_pressed() {
    let count = |desktop: &Test| count_everywhere(desktop, |content| matches!(content, Content::Program(_)));
    let mut desktop = new_desktop();
    desktop.system.programs[0].has_failed = true;
    desktop.system.programs[0].is_alive = false;
    desktop.step();
    desktop.step();
    assert_eq!(count(&desktop), 1);
    desktop.system.keys.push(b' ');
    desktop.system.now += 2;
    desktop.step();
    assert_eq!(count(&desktop), 0);
}
