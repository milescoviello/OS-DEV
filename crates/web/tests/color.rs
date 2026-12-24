use testkit::{Fold, Recording, Rng};
use web::color::parse;

const WORDS: [&[u8]; 25] = [
    b"rgb(",
    b"RGBA(",
    b"hsl(",
    b"hsla(",
    b"#",
    b"red",
    b"DarkSlateGrey",
    b"gold;",
    b"rebecca",
    b"1",
    b"25",
    b"255",
    b"300",
    b"99999",
    b"%",
    b",",
    b" ",
    b"-",
    b")",
    b"a",
    b"F0",
    b"c0c",
    b"\t",
    b"(",
    b"\xff",
];

fn marked(color: Option<u32>) -> u32 {
    color.map_or(0, |rgb| 1 << 24 | rgb)
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("colors");
    let mut rng = Rng::new(0xC0105);
    let mut fold = Fold::default();
    for _ in 0..60_000 {
        let text: Vec<u8> = (0..rng.below(9)).flat_map(|_| WORDS[rng.below(25)]).copied().collect();
        fold.number(marked(parse(&text)));
        let mut number = |limit| rng.below(limit) as i32;
        let text = format!("hsl({},{}%,{}%)", number(900) - 400, number(130), number(130));
        fold.number(marked(parse(text.as_bytes())));
    }
    recording.check_fold("colors", &mut fold);
    recording.finish();
}
