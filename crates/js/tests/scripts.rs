#![allow(clippy::unwrap_used)]

mod host;

use std::path::Path;

use host::TestHost;
use js::Engine;

const MEMORY: usize = 45_056 << 10;
const ROOM: usize = 200_000;

fn check(name: &str) {
    let file = |kind| {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(format!("{name}.{kind}")))
    };
    let expected = String::from_utf8_lossy(&file("expected").unwrap()).into_owned();
    let (drawings, lines): (Vec<_>, Vec<_>) = expected.lines().partition(|line| line.starts_with("CVOP"));
    let mut engine = Engine::new(TestHost::default(), MEMORY);
    engine.set_location(b"https://host.example/dir/page?q=hi&n=2");
    let outcome = engine.run(&file("js").unwrap(), ROOM);
    let output = String::from_utf8_lossy(&outcome.output).into_owned();
    for (at, (line, expected)) in output.lines().zip(&lines).enumerate() {
        assert_eq!(line, *expected, "{name}, line {}", at + 1);
    }
    assert_eq!(output.lines().count(), lines.len(), "{name} stopped early or went on");
    assert_eq!(engine.host().drawings.lines().collect::<Vec<_>>(), drawings, "{name}");
    assert!(!outcome.failed);
}

macro_rules! scripts {
    ($($test:ident: $name:literal,)*) => {$(
        #[test]
        fn $test() {
            check($name);
        }
    )*};
}

scripts! {
    language: "suite",
    promises: "suite-promise",
    timers: "timers",
    to_primitive: "toprim",
    array_iterators: "arriter",
    number_text: "numfmt",
    canvas: "canvas",
    look_behind: "lookbehind",
    dates: "date",
    typed_arrays: "typedarray",
}
