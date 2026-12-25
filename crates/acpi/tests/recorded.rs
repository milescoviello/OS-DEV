use acpi::{Machine, Method, Namespace};
use testkit::Recording;

const NAMESPACES: usize = 30 * 6;
const METHODS: usize = 250;

const FACTORIAL: &[u8] = b"\xA0\x07\x95\x68\x0A\x02\xA4\x01\xA4\x77\x68FACT\x74\x68\x01\x00\x00";
const SUM: &[u8] = b"\x70\x00\x60\x70\x68\x61\xA2\x0A\x94\x61\x00\x72\x60\x61\x60\x76\x61\xA4\x60";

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
    let namespace = Namespace::parse(&[]);
    for _ in 0..METHODS {
        let code = recording.read("method");
        let arguments: Vec<u64> =
            recording.read("arguments").as_chunks::<8>().0.iter().map(|value| u64::from_le_bytes(*value)).collect();
        let methods = [
            Method { name: *b"FACT", arguments: 1, code: FACTORIAL },
            Method { name: *b"SUMN", arguments: 1, code: SUM },
            Method { name: *b"TEST", arguments: 3, code: &code },
        ];
        let value = Machine::new(&namespace, &methods).call(*b"TEST", &arguments);
        recording.check("value", &value.unwrap_or(u64::MAX).to_le_bytes());
    }
    recording.finish();
}
