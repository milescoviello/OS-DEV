#![allow(clippy::unwrap_used)]

use std::path::Path;

use formula::calculator::Calculator;
use formula::sheet::{Area, Fault, Format, Place, Sheet, Value, shifted};
use formula::{Angles, graph};

fn check(name: &str, run: impl Fn(&[&str]) -> String) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/formula").join(name);
    let recorded = std::fs::read_to_string(path.with_extension("txt")).unwrap();
    let mut wrong = 0;
    for line in recorded.lines() {
        let (input, expected) = line.rsplit_once('\t').unwrap();
        let result = run(&input.split('\t').collect::<Vec<_>>());
        if result != expected {
            println!("{input}\n  C    {expected}\n  Rust {result}");
            wrong += 1;
        }
    }
    assert_eq!(wrong, 0, "{name}: results differ from the C");
}

fn angles(letter: &str) -> Angles {
    if letter == "d" { Angles::Degrees } else { Angles::Radians }
}

fn bits(value: f64) -> String {
    if value.is_nan() { "nan".into() } else { format!("{:016x}", value.to_bits()) }
}

#[test]
fn calculator() {
    check("calculator", |input| {
        let calculator = Calculator { angles: angles(input[0]), answer: 2.5 };
        calculator.value(input[1].as_bytes()).map_or("error".into(), bits)
    });
}

#[test]
fn graph() {
    check("graph", |input| {
        let [kind, letter, a, b, formula] = *input else { panic!("{input:?}") };
        let (angles, formula) = (angles(letter), formula.as_bytes());
        let [a, b] = [a, b].map(|number| number.parse().unwrap());
        let value = match kind {
            "value" => graph::value(formula, a, angles),
            "integral" => graph::integral(formula, [a, b], angles),
            "slope" => graph::slope(formula, a, b, angles),
            _ => {
                let roots = graph::roots(formula, [a, b], 1024, 16, angles);
                return roots.into_iter().map(bits).collect::<Vec<_>>().join(" ");
            }
        };
        value.map_or("none".into(), bits)
    });
}

fn sheet_of(cells: &str) -> Sheet {
    let mut sheet = Sheet::default();
    for (name, text) in cells.split('|').filter_map(|cell| cell.split_once(' ')) {
        sheet.set_text(Place::parse(name.as_bytes()).unwrap(), text.as_bytes());
    }
    sheet.update();
    sheet
}

fn each_filled(sheet: &Sheet, show: impl Fn(Place) -> String) -> String {
    let all = Area::parse(b"A1:Z100").unwrap().places();
    all.filter(|&place| !sheet.text(place).is_empty()).map(|place| format!("{place} {}|", show(place))).collect()
}

fn on_one_line(text: &[u8]) -> String {
    std::str::from_utf8(text).unwrap().replace('\n', "\\n").replace('\r', "\\r")
}

fn texts(sheet: &Sheet) -> String {
    each_filled(sheet, |place| on_one_line(sheet.text(place)))
}

fn numbers<const COUNT: usize>(text: &str) -> [i32; COUNT] {
    let mut numbers = text.split(' ').map(|number| number.parse().unwrap());
    std::array::from_fn(|_| numbers.next().unwrap())
}

#[test]
fn sheet() {
    check("sheet", |input| match *input {
        ["values", cells] => {
            let sheet = sheet_of(cells);
            each_filled(&sheet, |place| match sheet.value(place) {
                Value::Fault(Fault::Circular) => "circular".into(),
                Value::Fault(Fault::Syntax) => "error".into(),
                Value::Number(number) => bits(number),
                Value::Text | Value::Empty => "text".into(),
            })
        }
        ["shift", by, text] => {
            let [rows, columns] = numbers(by);
            String::from_utf8(shifted(text.as_bytes(), rows, columns)).unwrap()
        }
        ["show", how, number] => {
            let (width, letter) = how.split_once(' ').unwrap();
            let number = f64::from_bits(u64::from_str_radix(number, 16).unwrap());
            Format::from_letter(letter.as_bytes()[0]).unwrap().shown(number, width.parse().unwrap())
        }
        ["sort", how, cells] => {
            let mut sheet = sheet_of(cells);
            let [first, last, column, is_descending] = numbers(how);
            let is_changed = sheet.sort_rows(first as usize, last as usize, column as usize, is_descending == 1);
            format!("{} {}", u8::from(is_changed), texts(&sheet))
        }
        ["find", how, cells] => {
            let (after, text) = how.rsplit_once(' ').unwrap();
            let [row, column] = numbers(after).map(|number: i32| number as usize);
            let found = sheet_of(cells).find(text.as_bytes(), Place { row, column });
            found.map_or(String::new(), |place| place.to_string())
        }
        ["to csv", cells] => on_one_line(&sheet_of(cells).to_csv()),
        ["from csv", csv] => texts(&Sheet::from_csv(csv.replace("\\n", "\n").replace("\\r", "\r").as_bytes())),
        _ => panic!("{input:?}"),
    });
}
