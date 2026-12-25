use testkit::{Fold, Recording};

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("fonts");
    let mut fold = Fold::default();
    for half in font::both_halves() {
        fold.bytes(half.as_flattened());
    }
    for code_points in [0..0x10000, 0x1F000..0x20000] {
        let bytes: Vec<u8> = code_points.map(|code_point| font::byte(code_point).unwrap_or(0)).collect();
        fold.bytes(&bytes);
    }
    recording.check_fold("font", &mut fold);
    recording.finish();
}
