use std::path::Path;

const FOLD_START: u64 = 0xCBF2_9CE4_8422_2325;

pub fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.chars().map(|digit| digit.to_digit(16).expect("a hex digit") as u8).collect();
    digits.as_chunks::<2>().0.iter().map(|[high, low]| high << 4 | low).collect()
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, limit: u32) -> usize {
        (self.next_u64() % u64::from(limit)) as usize
    }

    pub fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }

    pub fn pick(&mut self, from: &[u8]) -> u8 {
        from[self.below(from.len() as u32)]
    }
}

pub struct Fold(u64);

impl Default for Fold {
    fn default() -> Self {
        Self(FOLD_START)
    }
}

impl Fold {
    pub fn byte(&mut self, byte: u8) {
        self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        (bytes.len() as u64).to_le_bytes().iter().chain(bytes).for_each(|&byte| self.byte(byte));
    }

    pub fn words(&mut self, words: &[u32]) {
        for &word in words {
            self.0 = (self.0 ^ u64::from(word)).wrapping_mul(0x100_0000_01B3);
        }
    }

    pub fn value(&self) -> u64 {
        self.0
    }

    pub fn take_byte(&mut self) -> u8 {
        std::mem::take(self).0 as u8
    }

    pub fn number(&mut self, value: impl Into<i64>) {
        self.bytes(&value.into().to_le_bytes());
    }
}

pub struct Recording {
    lines: std::vec::IntoIter<(String, String)>,
    part: String,
}

impl Recording {
    pub fn open(part: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded").join(part).with_extension("txt");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let lines: Vec<_> = text
            .lines()
            .map(|line| line.split_once('\t').unwrap_or_else(|| panic!("{part}: no tab in {line:?}")))
            .map(|(name, hex)| (name.to_owned(), hex.to_owned()))
            .collect();
        Self { lines: lines.into_iter(), part: part.to_owned() }
    }

    #[track_caller]
    fn next(&mut self, name: &str) -> String {
        let (recorded, hex) = self.lines.next().unwrap_or_else(|| panic!("{}: nothing recorded for {name}", self.part));
        assert_eq!(recorded, name, "{}: the recording has another case here", self.part);
        hex
    }

    #[track_caller]
    pub fn read(&mut self, name: &str) -> Vec<u8> {
        hex(&self.next(name))
    }

    #[track_caller]
    pub fn check(&mut self, name: &str, actual: &[u8]) {
        let hex = self.next(name);
        let actual: String = actual.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(actual, hex, "{}: {name} differs from the recording", self.part);
    }

    #[track_caller]
    pub fn check_fold(&mut self, name: &str, fold: &mut Fold) {
        let value = std::mem::take(fold).0;
        self.check(name, &value.to_le_bytes());
    }

    #[track_caller]
    pub fn finish(mut self) {
        assert!(self.lines.next().is_none(), "{}: the recording has cases this test does not run", self.part);
    }
}
