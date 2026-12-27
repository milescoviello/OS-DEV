use acpi::{Data, Error, Host, Space, State};

const TABLE: &[u8] = include_bytes!("../../../tests/acpi/laptop.aml");
const SCRATCH: u64 = 0xFED4_0000;

#[derive(Default)]
struct Registers {
    direct: [u8; 16],
    behind: Vec<u8>,
    accesses: Vec<(bool, u64, usize, u64)>,
}

impl Host for Registers {
    fn read(&mut self, space: Space, address: u64, bytes: usize) -> Option<u64> {
        assert_eq!(space, Space::Memory);
        let at = (address - SCRATCH) as usize;
        let value = if at == 8 {
            self.behind[usize::from(self.direct[4])].into()
        } else {
            (0..bytes).rev().fold(0, |value, byte| value << 8 | u64::from(self.direct[at + byte]))
        };
        self.accesses.push((false, address - SCRATCH, bytes, value));
        Some(value)
    }

    fn write(&mut self, _: Space, address: u64, bytes: usize, value: u64) -> Option<()> {
        let at = (address - SCRATCH) as usize;
        if at == 8 {
            self.behind[usize::from(self.direct[4])] = value as u8;
        } else {
            self.direct[at..at + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
        }
        self.accesses.push((true, address - SCRATCH, bytes, value));
        Some(())
    }

    fn wait_us(&mut self, _: u64) {}

    fn now_in_100_ns(&mut self) -> u64 {
        0
    }

    fn notify(&mut self, _: &str, _: u64) {}
}

fn laptop() -> (State<'static>, Registers) {
    let mut registers = Registers { behind: vec![0; 64], ..Registers::default() };
    let mut state = State::new();
    assert_eq!(state.load(TABLE, &mut registers), Ok(()));
    (state, registers)
}

#[test]
fn a_method_fills_the_package_of_its_caller() {
    let (mut state, mut registers) = laptop();
    let text = |text: &str| Data::Text(text.into());
    let mut wanted = vec![Data::None; 13];
    wanted[0] = Data::Integer(0);
    wanted[1] = Data::Integer(65_000);
    wanted[2] = Data::Integer(60_000);
    wanted[3] = Data::Integer(1);
    wanted[4] = Data::Integer(11_100);
    wanted[9] = text("OS-DEV battery");
    wanted[10] = text("42");
    wanted[11] = text("LION");
    wanted[12] = text("OS-DEV");
    for _ in 0..3 {
        assert_eq!(state.call("\\_SB.BAT0._BIF", &[], &mut registers), Ok(Data::Package(wanted.clone())));
    }
    assert!(!state.has("\\_SB.BAT0._BIF.INFO"), "a name ends with the method that made it");
}

#[test]
fn a_value_that_a_method_stores_stays() {
    let (mut state, mut registers) = laptop();
    assert_eq!(state.call("\\_SB.LCD0._BQC", &[], &mut registers), Ok(Data::Integer(60)));
    state.call("\\_SB.LCD0._BCM", &[Data::Integer(20)], &mut registers).unwrap();
    assert_eq!(state.call("\\_SB.LCD0._BQC", &[], &mut registers), Ok(Data::Integer(20)));
    assert_eq!(state.call("\\_TZ.THM0._TMP", &[], &mut registers), Ok(Data::Integer(41 * 10 + 2732)));
    assert_eq!(state.call("\\_SB.NONE", &[], &mut registers), Err(Error::NoObject(*b"____")));
}

#[test]
fn firmware_finds_out_which_system_runs() {
    let (mut state, mut registers) = laptop();
    let system = |name: &str| [b"\xA4\\_OSI\x0D", name.as_bytes(), b"\0"].concat().leak() as &'static [u8];
    state.add_method(*b"HASI", 0, b"\xA4\x5B\x12\\_OSI\x60").unwrap();
    state.add_method(*b"NEW_", 0, system("Windows 2012")).unwrap();
    state.add_method(*b"OTHR", 0, system("Linux")).unwrap();
    let mut call = |name| state.call(name, &[], &mut registers);
    assert_eq!(call("\\HASI"), Ok(Data::Integer(u64::MAX)));
    assert_eq!((call("\\NEW"), call("\\OTHR")), (Ok(Data::Integer(u64::MAX)), Ok(Data::Integer(0))));
    assert_eq!(call("\\_OS"), Ok(Data::Text("Microsoft Windows NT".into())));
}

#[test]
fn a_field_keeps_the_bits_around_it() {
    let (mut state, mut registers) = laptop();
    registers.direct[..4].copy_from_slice(&[0xFF; 4]);
    let store = |name: &str| [b"\x70\x68", name.as_bytes()].concat().leak() as &'static [u8];
    state.add_method(*b"SETP", 1, store("PART")).unwrap();
    state.add_method(*b"SETF", 1, store("FANS")).unwrap();
    state.add_method(*b"SETH", 1, store("HALF")).unwrap();
    state.call("\\SETP", &[Data::Integer(0x12)], &mut registers).unwrap();
    assert_eq!(registers.direct[..4], [0x2F, 0xF1, 0xFF, 0xFF]);
    assert_eq!(registers.accesses, [(false, 0, 4, 0xFFFF_FFFF), (true, 0, 4, 0xFFFF_F12F)]);
    assert_eq!(state.call("\\PART", &[], &mut registers), Ok(Data::Integer(0x12)));

    registers.behind[0x11] = 0x35;
    state.call("\\SETF", &[Data::Integer(0x77)], &mut registers).unwrap();
    state.call("\\SETH", &[Data::Integer(0xA)], &mut registers).unwrap();
    assert_eq!(registers.behind[0x10..0x12], [0x77, 0xA5]);
    assert_eq!(state.call("\\HALF", &[], &mut registers), Ok(Data::Integer(0xA)));
}

#[test]
fn a_damaged_table_ends_with_an_error_or_without_a_part() {
    for at in 36..TABLE.len() {
        for damage in [0x00, 0x5B, 0x7F, 0xA2, 0xFF] {
            let mut table = TABLE.to_vec();
            table[at] = damage;
            let mut registers = Registers { behind: vec![0; 256], ..Registers::default() };
            let mut state = State::new();
            _ = state.load(table.leak(), &mut registers);
            for path in ["\\_SB.BAT0._BIF", "\\_SB.BAT0._BST", "\\_SB.LCD0._BCL", "\\_TZ.THM0._TMP"] {
                _ = state.call(path, &[], &mut registers);
            }
        }
    }
}
