#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use js::{Engine, NoHost};
use testkit::{Fold, Recording, Rng};

const MEMORY: usize = 45_056 << 10;
const ROOM: usize = (1 << 16) - 1;
const LINES: usize = 6;
const TURNS: usize = 60;
/// C evaluates arguments before the function they go to, and ends a string at a NUL.
const BETTER_THAN_C: usize = 31;

type Sections = BTreeMap<String, Vec<String>>;

fn load() -> Sections {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/js/cases.txt");
    let mut sections = Sections::new();
    let mut current = String::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let name = line.strip_prefix('[').and_then(|line| line.strip_suffix(']'));
        match name.filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase())) {
            Some(name) => current = name.to_owned(),
            None => sections.entry(current.clone()).or_default().push(line.to_owned()),
        }
    }
    sections
}

fn fill(sections: &Sections, rng: &mut Rng, mut text: &str, into: &mut String) {
    while let Some(at) = text.find('%') {
        into.push_str(&text[..at]);
        match text.get(at + 1..at + 2).and_then(|name| sections.get(name)) {
            Some(choices) => {
                let choice = &choices[rng.below(choices.len() as u32)];
                fill(sections, rng, choice, into);
                text = &text[at + 2..];
            }
            None => {
                into.push('%');
                text = &text[at + 1..];
            }
        }
    }
    into.push_str(text);
}

struct Runner {
    prelude: String,
    sections: Sections,
    rng: Rng,
    fold: Fold,
    engine: Engine<NoHost>,
    recording: Recording,
}

impl Runner {
    fn run(&mut self, source: &[u8]) {
        let outcome = self.engine.run(source, ROOM);
        self.fold.number(outcome.failed);
        self.fold.bytes(&outcome.output);
    }

    fn finish(&mut self, name: &str) {
        self.recording.check_fold(name, &mut self.fold);
    }

    fn text(&mut self, bytes: &[u8], most: u32) -> Vec<u8> {
        let mut text = vec![b'"'];
        for _ in 0..self.rng.below(most) {
            let byte = self.rng.pick(bytes);
            text.extend((byte == b'\\').then_some(byte));
            text.push(byte);
        }
        text.push(b'"');
        text
    }

    fn templates(&mut self) {
        for (at, template) in self.sections["templates"].clone().iter().enumerate() {
            for _ in 0..TURNS {
                let mut source = self.prelude.clone();
                for _ in 0..LINES {
                    source += "(function () { try { ";
                    fill(&self.sections, &mut self.rng, template, &mut source);
                    source += " } catch (e) { print('! ' + e); } })();\n";
                }
                self.run(source.as_bytes());
            }
            self.finish(&format!("line {}", at + 1));
        }
    }

    fn damaged(&mut self) {
        let templates = self.sections["templates"].clone();
        let start = self.prelude.len();
        let recorded = self.recording.read("damaged");
        let mut different = 0;
        for &expected in &recorded {
            let mut source = self.prelude.clone();
            let template = &templates[self.rng.below(templates.len() as u32)];
            fill(&self.sections, &mut self.rng, template, &mut source);
            let mut source = source.into_bytes();
            for _ in 0..=self.rng.below(3) {
                let at = start + self.rng.below((source.len() - start) as u32);
                source[at] = self.rng.pick(b"(){}[];,.=+-*/%<>!&|?:'\"`\\ \n0123abcfnrtuvwxyz_$");
            }
            self.run(&source);
            different += usize::from(self.fold.take_byte() != expected);
        }
        assert_eq!(different, BETTER_THAN_C, "of {} damaged scripts", recorded.len());
    }

    fn regexes(&mut self) {
        for _ in 0..20_000 {
            let pattern = self.text(b"()[]{}|.*+?^$\\-,0123abc=!:<>xB", 14);
            let flags = ["", "i", "g", "gi", "m", "s", "gms"][self.rng.below(7)];
            let text = self.text(b"abcABC012-_ x", 24);
            let mut source = b"var r = new RegExp(".to_vec();
            source.extend(pattern);
            source.extend(format!(", \"{flags}\"), t = ").bytes());
            source.extend(text);
            source.extend(
                b"; print(JSON.stringify([r.exec(t), t.replace(r, '<$1|$&>'), t.split(r), t.search(r), t.match(r)]));",
            );
            self.run(&source);
        }
        self.finish("regexes");
    }

    fn documents(&mut self) {
        const WORDS: [&str; 20] = [
            "{",
            "}",
            "[",
            "]",
            ",",
            ":",
            "\\\"",
            "1",
            "0",
            "-",
            ".5",
            "e3",
            "true",
            "null",
            "\\\\n",
            "a",
            " ",
            "\\\\u0041",
            "\\\"k\\\":",
            "\\\"v\\\"",
        ];
        for _ in 0..40_000 {
            let document: String = (0..self.rng.below(9)).map(|_| WORDS[self.rng.below(20)]).collect();
            let source =
                format!("try {{ print(JSON.stringify(JSON.parse(\"{document}\"))) }} catch (e) {{ print(e) }}");
            self.run(source.as_bytes());
        }
        self.finish("documents");
    }
}

#[test]
fn scripts_behave_as_in_c() {
    let sections = load();
    let mut runner = Runner {
        prelude: sections["prelude"].join("\n") + "\n",
        sections,
        rng: Rng::new(26),
        fold: Fold::default(),
        engine: Engine::new(NoHost, MEMORY),
        recording: Recording::open("js_cases"),
    };
    runner.templates();
    runner.damaged();
    runner.regexes();
    runner.documents();
    runner.recording.finish();
}
