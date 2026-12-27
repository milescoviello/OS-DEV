mod common;

use acpi::{Data, Error, Namespace, State};
use common::Nothing;
use testkit::Recording;

const NAMESPACES: usize = 30 * 6;
const METHODS: usize = 250;

const FACTORIAL: &[u8] = b"\xA0\x07\x95\x68\x0A\x02\xA4\x01\xA4\x77\x68FACT\x74\x68\x01\x00\x00";
const SUM: &[u8] = b"\x70\x00\x60\x70\x68\x61\xA2\x0A\x94\x61\x00\x72\x60\x61\x60\x76\x61\xA4\x60";

const DEFINITIONS: [u8; 42] = {
    let mut table = [0; 42];
    let name = *b"\x08VAL0";
    let mut at = 0;
    while at < name.len() {
        table[36 + at] = name[at];
        at += 1;
    }
    table
};

#[test]
fn definitions_and_methods_mean_what_they_meant_to_the_c() {
    let mut recording = Recording::open("acpi");
    for _ in 0..NAMESPACES {
        let definitions = recording.read("definitions");
        let namespace = Namespace::parse(&definitions);
        let objects: Vec<u8> =
            namespace.objects.iter().flat_map(|object| [&[object.kind as u8][..], &object.name].concat()).collect();
        recording.check("objects", &objects);
        let sleep = namespace.sleep_values().map_or(-1, |[a, b]| i64::from(a) | i64::from(b) << 8);
        recording.check("sleep", &sleep.to_le_bytes());
    }
    for _ in 0..METHODS {
        let code = recording.read("method");
        let arguments: Vec<Data> = recording
            .read("arguments")
            .as_chunks::<8>()
            .0
            .iter()
            .map(|value| Data::Integer(u64::from_le_bytes(*value)))
            .collect();
        let mut state = State::new();
        state.load(&DEFINITIONS, &mut Nothing).unwrap();
        for (name, count, code) in [(*b"FACT", 1, FACTORIAL), (*b"SUMN", 1, SUM), (*b"TEST", 3, &code)] {
            state.add_method(name, count, code).unwrap();
        }
        let value = match state.call("\\TEST", &arguments, &mut Nothing) {
            Ok(Data::Integer(value)) => value,
            Ok(_) => 0,
            // The C went on with 0.
            Err(Error::DividedByZero) => {
                recording.read("value");
                continue;
            }
            Err(_) => u64::MAX,
        };
        recording.check("value", &value.to_le_bytes());
    }
    recording.finish();
}
