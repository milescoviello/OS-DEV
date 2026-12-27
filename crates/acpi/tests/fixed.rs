mod common;

use acpi::{ApicRecord, Fixed, Kind, Namespace, Reset, Root, State, apic_records, sleep_values, table_addresses};
use common::Nothing;

fn definitions(code: &[u8]) -> Vec<u8> {
    [&[0; 36], code].concat()
}

#[test]
fn a_method_that_calls_itself_forever_ends_with_an_error() {
    for code in [&b"\xA4LOOP"[..], &[0x92; 5000], b"\xA2\x02\x01"] {
        let mut state = State::new();
        state.add_method(*b"LOOP", 0, code).unwrap();
        assert!(state.call("\\LOOP", &[], &mut Nothing).is_err());
    }
}

#[test]
fn a_region_at_the_end_of_the_table_is_not_read_past_it() {
    let bytes = definitions(b"\x5B\x80REG0");
    let namespace = Namespace::parse(&bytes);
    assert_eq!(namespace.of_kind(Kind::Region).count(), 1);
}

#[test]
fn a_method_without_a_name_leaves_the_object_before_it_alone() {
    let bytes = definitions(b"\x14\x06ABCD\x02\x14\x04\x00\x07\xA3");
    let namespace = Namespace::parse(&bytes);
    let method = namespace.find(Kind::Method, *b"ABCD").expect("the method");
    assert_eq!((namespace.objects.len(), method.arguments), (1, 2));
}

#[test]
fn the_root_pointer_needs_its_checksum() {
    let mut root = [0; Root::SIZE];
    root[..8].copy_from_slice(b"RSD PTR ");
    root[15] = 2;
    root[16..20].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    root[24..32].copy_from_slice(&0x9ABC_DEF0u64.to_le_bytes());
    assert_eq!(Root::parse(&root), None);
    root[8] = root[..20].iter().fold(0u8, |sum, byte| sum.wrapping_sub(*byte));
    assert_eq!(Root::parse(&root), Some(Root { short: 0x1234_5678, long: Some(0x9ABC_DEF0) }));
}

#[test]
fn both_kinds_of_table_list_are_read() {
    let long = [&b"XSDT"[..], &[0; 32], &7u64.to_le_bytes(), &9u64.to_le_bytes(), &[1, 2, 3]].concat();
    let short = [&b"RSDT"[..], &[0; 32], &7u32.to_le_bytes(), &9u32.to_le_bytes()].concat();
    assert!(table_addresses(&long).eq([7, 9]));
    assert!(table_addresses(&short).eq([7, 9]));
}

#[test]
fn the_fixed_table_says_how_to_reset_and_where_the_definitions_are() {
    let mut table = [0; 148];
    table[40..44].copy_from_slice(&0x1000u32.to_le_bytes());
    table[64..66].copy_from_slice(&0x604u16.to_le_bytes());
    table[48..50].copy_from_slice(&0xB2u16.to_le_bytes());
    table[52] = 0xF1;
    table[56..58].copy_from_slice(&0x600u16.to_le_bytes());
    table[88] = 4;
    table[112..116].copy_from_slice(&(1u32 << 10).to_le_bytes());
    table[116] = 1;
    table[120..128].copy_from_slice(&0xCF9u64.to_le_bytes());
    table[128] = 6;
    let reset = Some(Reset { is_port: true, address: 0xCF9, value: 6 });
    let fixed = Fixed {
        power_controls: [0x604, 0],
        events: 0x600,
        events_len: 4,
        command: 0xB2,
        turn_on: 0xF1,
        reset,
        definitions: 0x1000,
    };
    assert_eq!(Fixed::parse(&table), Some(fixed));
    table[140..148].copy_from_slice(&0x2000u64.to_le_bytes());
    assert_eq!(Fixed::parse(&table).map(|fixed| fixed.definitions), Some(0x2000));
    assert_eq!(Fixed::parse(&table[..116]).map(|fixed| fixed.reset), Some(None));
}

#[test]
fn interrupt_records_end_at_a_length_that_cannot_be_right() {
    let cpu = [0, 8, 0, 3, 1, 0, 0, 0];
    let off = [0, 8, 0, 4, 0, 0, 0, 0];
    let line = [2, 10, 0, 9, 20, 0, 0, 0, 0x0D, 0];
    let table = [&[0; 44], &cpu[..], &off, &line, &[1, 1], &cpu].concat();
    let expected = [ApicRecord::Cpu { id: 3 }, ApicRecord::Override { line: 9, input: 20, flags: 0x0D }];
    assert!(apic_records(&table).eq(expected));
}

#[test]
fn sleep_values_are_found_by_name() {
    let bytes = definitions(b"\x10\x08_SB_\xA3\x08_S5_\x12\x06\x04\x0A\x05\x0A\x07\x00\x00\x00");
    assert_eq!(sleep_values(&bytes), Some([5, 7]));
    assert_eq!(sleep_values(&definitions(b"\x14_S5_\x12\x06\x04\x0A\x05\x0A\x07\x00\x00")), None);
    assert_eq!(sleep_values(&definitions(b"\x08_S5_\x12\xC6\xFF\xFF\xFF")), None);
}
