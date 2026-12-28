use guests::arithmetic::{CARRY, DIRECTION, ZERO};
use guests::decode::{Mode, State, Undecoded, decode};
use guests::emulate::{Memory, run};

const DEVICE: u64 = 0x1000;

struct Ram(Vec<u8>);

impl Memory for Ram {
    type Stop = u64;

    fn read(&mut self, address: u64, bytes: usize) -> Result<u64, u64> {
        let part = self.0.get(address as usize..address as usize + bytes).ok_or(address)?;
        Ok(part.iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte)))
    }

    fn write(&mut self, address: u64, bytes: usize, value: u64) -> Result<(), u64> {
        let part = self.0.get_mut(address as usize..address as usize + bytes).ok_or(address)?;
        part.copy_from_slice(&value.to_le_bytes()[..bytes]);
        Ok(())
    }
}

fn state(mode: Mode) -> State {
    let registers = std::array::from_fn(|at| 0x1111_1111_1111_1111 * at as u64);
    State { registers, rip: 0x100, flags: 2, bases_of_es_cs_ss_ds_fs_gs: [0; 6], mode }
}

fn ram() -> Ram {
    Ram((0..0x2000).map(|at| at as u8 ^ (at >> 8) as u8).collect())
}

fn step(state: &mut State, ram: &mut Ram, code: &[u8]) -> usize {
    let instruction = decode(state, code).unwrap_or_else(|error| panic!("{code:x?}: {error:?}"));
    run(state, ram, &instruction).unwrap_or_else(|address| panic!("{code:x?} uses {address:#x}"));
    instruction.len
}

#[test]
fn moves_of_every_size_and_form_of_address() {
    let mut ram = ram();
    let mut cpu = state(Mode::Bits64);
    (cpu.registers[3], cpu.registers[9], cpu.registers[1]) = (DEVICE, DEVICE, 4);
    ram.write(DEVICE + 0xB0, 8, 0x8877_6655_4433_2211).unwrap();
    assert_eq!(step(&mut cpu, &mut ram, &[0x8B, 0x83, 0xB0, 0, 0, 0]), 6);
    assert_eq!(cpu.registers[0], 0x4433_2211, "mov eax, [rbx + 0xB0]");
    assert_eq!(step(&mut cpu, &mut ram, &[0x49, 0x8B, 0x84, 0x89, 0xA0, 0, 0, 0]), 8);
    assert_eq!(cpu.registers[0], 0x8877_6655_4433_2211, "mov rax, [r9 + rcx * 4 + 0xA0]");
    assert_eq!(step(&mut cpu, &mut ram, &[0x0F, 0xBE, 0x93, 0xB7, 0, 0, 0]), 7);
    assert_eq!(cpu.registers[2], 0xFFFF_FF88, "movsx edx, byte [rbx + 0xB7]");
    assert_eq!(step(&mut cpu, &mut ram, &[0x0F, 0xB7, 0x93, 0xB6, 0, 0, 0]), 7);
    assert_eq!(cpu.registers[2], 0x8877, "movzx edx, word [rbx + 0xB6]");
    assert_eq!(step(&mut cpu, &mut ram, &[0x88, 0x63, 0x10]), 3);
    assert_eq!(ram.read(DEVICE + 0x10, 1), Ok(0x22), "mov [rbx + 0x10], ah");
    assert_eq!(step(&mut cpu, &mut ram, &[0x48, 0xC7, 0x43, 0x20, 0xFE, 0xFF, 0xFF, 0xFF]), 8);
    assert_eq!(ram.read(DEVICE + 0x20, 8), Ok(-2_i64 as u64), "mov qword [rbx + 0x20], -2");
    assert_eq!(cpu.rip, 0x100 + 6 + 8 + 7 + 7 + 3 + 8);
    let next = cpu.rip + 7;
    let distance = (DEVICE + 0xB4 - next) as u32;
    let relative = [&[0x44, 0x8B, 0x05][..], &distance.to_le_bytes()].concat();
    step(&mut cpu, &mut ram, &relative);
    assert_eq!(cpu.registers[8], 0x8877_6655, "mov r8d, [rip + distance]");
    cpu.bases_of_es_cs_ss_ds_fs_gs[5] = DEVICE + 0xB0;
    step(&mut cpu, &mut ram, &[0x65, 0x8A, 0x04, 0x25, 1, 0, 0, 0]);
    assert_eq!(cpu.registers[0], 0x8877_6655_4433_2222, "mov al, gs:[1] leaves the rest of rax");
}

#[test]
fn old_modes_add_segments_and_wrap() {
    let mut ram = ram();
    let mut cpu = state(Mode::Bits16);
    cpu.bases_of_es_cs_ss_ds_fs_gs = [0x1000, 0, 0x800, 0x400, 0, 0];
    (cpu.registers[3], cpu.registers[6], cpu.registers[5]) = (0xFFF0, 0x20, 0x30);
    ram.write(0x410, 2, 0xABCD).unwrap();
    step(&mut cpu, &mut ram, &[0x8B, 0x00]);
    assert_eq!(cpu.registers[0], 0xABCD, "mov ax, [bx + si] wraps at 64 KB");
    step(&mut cpu, &mut ram, &[0x89, 0x46, 0x02]);
    assert_eq!(ram.read(0x832, 2), Ok(0xABCD), "mov [bp + 2], ax uses the stack's segment");
    step(&mut cpu, &mut ram, &[0x26, 0xC6, 0x06, 0x34, 0x02, 0x5A]);
    assert_eq!(ram.read(0x1234, 1), Ok(0x5A), "mov byte es:[0x234], 0x5A");
    step(&mut cpu, &mut ram, &[0x66, 0x67, 0xA1, 0x10, 0, 0, 0]);
    assert_eq!(cpu.registers[0] as u16, 0xABCD, "mov eax, [dword 0x10]");
    let mut cpu = state(Mode::Bits32);
    (cpu.registers[4], cpu.registers[2]) = (0x900, 3);
    ram.write(0x90C, 4, 0x1234_5678).unwrap();
    step(&mut cpu, &mut ram, &[0x8B, 0x04, 0x94]);
    assert_eq!(cpu.registers[0], 0x1234_5678, "mov eax, [esp + edx * 4]");
}

#[test]
fn changes_in_memory_and_their_flags() {
    let mut ram = ram();
    let mut cpu = state(Mode::Bits64);
    (cpu.registers[3], cpu.registers[0], cpu.registers[1]) = (DEVICE, 5, 7);
    ram.write(DEVICE, 4, 5).unwrap();
    step(&mut cpu, &mut ram, &[0x81, 0x0B, 0, 1, 0, 0]);
    assert_eq!(ram.read(DEVICE, 4), Ok(0x105), "or dword [rbx], 0x100");
    step(&mut cpu, &mut ram, &[0x83, 0x3B, 0xFF]);
    assert!(cpu.flags & CARRY != 0 && cpu.flags & ZERO == 0, "cmp dword [rbx], -1");
    step(&mut cpu, &mut ram, &[0xFF, 0x03]);
    assert_eq!((ram.read(DEVICE, 4), cpu.flags & CARRY), (Ok(0x106), CARRY), "inc keeps the carry");
    step(&mut cpu, &mut ram, &[0x87, 0x0B]);
    assert_eq!((ram.read(DEVICE, 4), cpu.registers[1]), (Ok(7), 0x106), "xchg [rbx], ecx");
    step(&mut cpu, &mut ram, &[0xF0, 0x0F, 0xB1, 0x0B]);
    assert_eq!((ram.read(DEVICE, 4), cpu.registers[0], cpu.flags & ZERO), (Ok(7), 7, 0), "cmpxchg fails");
    step(&mut cpu, &mut ram, &[0xF0, 0x0F, 0xB1, 0x0B]);
    assert_eq!((ram.read(DEVICE, 4), cpu.flags & ZERO), (Ok(0x106), ZERO), "cmpxchg succeeds");
    step(&mut cpu, &mut ram, &[0xF0, 0x0F, 0xC1, 0x0B]);
    assert_eq!((ram.read(DEVICE, 4), cpu.registers[1]), (Ok(0x20C), 0x106), "xadd [rbx], ecx");
    cpu.registers[2] = 35;
    step(&mut cpu, &mut ram, &[0x0F, 0xAB, 0x13]);
    assert_eq!(ram.read(DEVICE + 4, 4).unwrap() >> 3 & 1, 1, "bts [rbx], edx reaches the next word");
    step(&mut cpu, &mut ram, &[0x0F, 0xBA, 0x33, 2]);
    assert_eq!((ram.read(DEVICE, 4), cpu.flags & CARRY), (Ok(0x208), CARRY), "btr dword [rbx], 2");
    step(&mut cpu, &mut ram, &[0xF6, 0x03, 8]);
    assert_eq!(cpu.flags & ZERO, 0, "test byte [rbx], 8");
}

#[test]
fn strings_go_one_element_at_a_time() {
    let mut ram = ram();
    let mut cpu = state(Mode::Bits64);
    (cpu.registers[6], cpu.registers[7], cpu.registers[1]) = (0x200, 0x300, 3);
    let code = [0xF3, 0xA5];
    for left in [2, 1] {
        step(&mut cpu, &mut ram, &code);
        assert_eq!((cpu.rip, cpu.registers[1]), (0x100, left));
    }
    step(&mut cpu, &mut ram, &code);
    assert_eq!((cpu.rip, cpu.registers[1], cpu.registers[6], cpu.registers[7]), (0x102, 0, 0x20C, 0x30C));
    assert_eq!(ram.0[0x200..0x20C], ram.0[0x300..0x30C]);
    step(&mut cpu, &mut ram, &code);
    assert_eq!((cpu.rip, cpu.registers[6]), (0x104, 0x20C), "none are left");
    cpu.flags |= DIRECTION;
    cpu.registers[0] = 0x77;
    step(&mut cpu, &mut ram, &[0xAA]);
    assert_eq!((ram.0[0x30C], cpu.registers[7]), (0x77, 0x30B));
}

#[test]
fn an_access_that_fails_changes_nothing() {
    let mut ram = ram();
    let mut cpu = state(Mode::Bits64);
    let before = (cpu.registers, cpu.flags, cpu.rip);
    (cpu.registers[3], cpu.registers[6], cpu.registers[7]) = (0x9000, 0x200, 0x9000);
    let before = (cpu.registers, before.1, before.2);
    for code in [&[0x01, 0x0B][..], &[0x87, 0x0B], &[0xA5], &[0x0F, 0xC1, 0x0B], &[0xFF, 0x0B]] {
        let instruction = decode(&cpu, code).unwrap();
        assert_eq!(run(&mut cpu, &mut ram, &instruction), Err(0x9000));
        assert_eq!((cpu.registers, cpu.flags, cpu.rip), before, "{code:x?}");
    }
}

#[test]
fn what_is_cut_off_or_unknown_is_told_apart() {
    let cpu = state(Mode::Bits64);
    let whole = [0x48, 0xC7, 0x84, 0x8B, 1, 2, 3, 4, 5, 6, 7, 8];
    for len in 0..whole.len() {
        assert_eq!(decode(&cpu, &whole[..len]), Err(Undecoded::IsCutOff));
    }
    assert!(decode(&cpu, &whole).is_ok());
    for code in [&[0xF4][..], &[0x0F, 0x05], &[0xF7, 0x23], &[0xF2, 0x0F, 0x38, 0xF0, 0xC1]] {
        assert_eq!(decode(&cpu, code), Err(Undecoded::IsUnknown), "{code:x?}");
    }
    let mut rng = testkit::Rng::new(9);
    for _ in 0..200_000 {
        let code: [u8; 15] = std::array::from_fn(|_| rng.byte());
        for mode in [Mode::Bits16, Mode::Bits32, Mode::Bits64] {
            if let Ok(instruction) = decode(&state(mode), &code) {
                assert!((1..=15).contains(&instruction.len));
            }
        }
    }
}
