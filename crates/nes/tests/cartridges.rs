#![allow(clippy::unwrap_used)]

use nes::{Button, Machine, Refusal};
use testkit::{Fold, Recording};

const NOVA: &[u8] = include_bytes!("../../../disk/NOVA.NES");
const TESTS: &[u8] = include_bytes!("../../../disk/240P.NES");

fn play(recording: &mut Recording, name: &str, file: &[u8], presses: &[(usize, Button)]) {
    const HELD_FRAMES: usize = 5;
    let mut machine = Machine::new(file, 48_000).unwrap();
    let (mut pictures, mut sound, mut samples) = (Fold::default(), Fold::default(), Vec::new());
    for frame in 0..900 {
        for &(at, button) in presses {
            machine.hold(0, button, (at..at + HELD_FRAMES).contains(&frame));
        }
        machine.run_frame();
        machine.take_samples(&mut samples);
        pictures.words(machine.pixels());
        samples.drain(..).for_each(|sample| sound.number(sample));
    }
    recording.check_fold(&format!("{name} pictures"), &mut pictures);
    recording.check_fold(&format!("{name} sound"), &mut sound);
}

#[test]
fn the_cartridges_of_the_disk_play() {
    let mut recording = Recording::open("nes");
    play(
        &mut recording,
        "nova",
        NOVA,
        &[(200, Button::Start), (300, Button::Up), (400, Button::A), (500, Button::Right)],
    );
    play(&mut recording, "tests", TESTS, &[(200, Button::Start), (300, Button::Down), (400, Button::A)]);
    recording.finish();
}

fn cartridge(board: u8, program: &[u8]) -> Vec<u8> {
    let mut file = vec![0; 16 + 0x4000 + 0x2000];
    file[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 1, 1, board << 4, board & 0xF0]);
    file[16..16 + program.len()].copy_from_slice(program);
    file[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
    file
}

#[test]
fn a_bad_file_is_refused() {
    assert_eq!(Machine::new(b"NES", 48_000).err(), Some(Refusal::NotACartridge));
    assert_eq!(Machine::new(&cartridge(5, &[]), 48_000).err(), Some(Refusal::UnknownBoard(5)));
    let whole = cartridge(0, &[]);
    assert_eq!(Machine::new(&whole[..whole.len() - 1], 48_000).err(), Some(Refusal::CutOff));
}

#[test]
fn any_program_runs() {
    let mut random = testkit::Rng::new(0x0E5);
    for board in [0, 1, 2, 3, 4, 7, 11, 15, 34, 66, 79, 87, 113, 140, 177, 225, 241] {
        let program: Vec<u8> = (0..0x3000).map(|_| random.byte()).collect();
        let mut machine = Machine::new(&cartridge(board, &program), 48_000).unwrap();
        for _ in 0..20 {
            machine.run_frame();
            machine.restart();
        }
    }
}
