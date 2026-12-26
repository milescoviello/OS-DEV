#![allow(clippy::unwrap_used)]

use gb::{Button, Machine, Refusal};
use testkit::{Fold, Recording};

const LIBBET: &[u8] = include_bytes!("../../../disk/LIBBET.GB");

#[test]
fn the_cartridge_of_the_disk_plays() {
    const HELD_FRAMES: usize = 5;
    let mut recording = Recording::open("gb");
    let mut machine = Machine::new(LIBBET).unwrap();
    let mut pictures = Fold::default();
    let presses =
        [(100, Button::Start), (200, Button::Select), (300, Button::A), (400, Button::Right), (600, Button::Down)];
    for frame in 0..900 {
        for (at, button) in presses {
            machine.hold(button, (at..at + HELD_FRAMES).contains(&frame));
        }
        machine.run_frame();
        pictures.words(machine.pixels());
    }
    recording.check_fold("libbet", &mut pictures);
    recording.finish();
}

fn cartridge(board: u8, program: &[u8]) -> Vec<u8> {
    let mut file = vec![0; 0x8000];
    file[0x100..0x103].copy_from_slice(&[0xC3, 0x50, 0x01]);
    [file[0x147], file[0x149]] = [board, 3];
    file[0x150..0x150 + program.len()].copy_from_slice(program);
    file
}

#[test]
fn a_bad_file_is_refused() {
    assert_eq!(Machine::new(&[0; 0x7FFF]).err(), Some(Refusal::CutOff));
    assert_eq!(Machine::new(&cartridge(0xFE, &[])).err(), Some(Refusal::UnknownBoard(0xFE)));
}

#[test]
fn any_program_runs() {
    let mut random = testkit::Rng::new(0x6B);
    for board in [0x00, 0x03, 0x06, 0x10, 0x1B] {
        for _ in 0..40 {
            let program: Vec<u8> = (0..0x7000).map(|_| random.byte()).collect();
            let mut machine = Machine::new(&cartridge(board, &program)).unwrap();
            (0..5).for_each(|_| machine.run_frame());
        }
    }
}

/// The program sleeps, and at each interrupt of the timer the handler adds one to the number it shows as palette.
#[test]
fn a_sleeping_processor_is_woken_by_the_timer() {
    let mut file = cartridge(0, &[]);
    file[0x50..0x52].copy_from_slice(&[0x04, 0xD9]);
    let program = [
        0x3E, 0xFF, 0xE0, 0x06, 0x3E, 0x04, 0xE0, 0xFF, 0x3E, 0x04, 0xE0, 0x07, 0x06, 0x00, 0xFB, 0x76, 0x78, 0xE0,
        0x47, 0x18, 0xFA,
    ];
    file[0x150..0x150 + program.len()].copy_from_slice(&program);
    let mut machine = Machine::new(&file).unwrap();
    let mut colors: Vec<u32> = (0..8)
        .flat_map(|_| {
            machine.run_frame();
            machine.pixels().to_vec()
        })
        .collect();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 4, "the palette is the count, so all colours are seen");
}
