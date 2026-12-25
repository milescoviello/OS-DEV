use alloc::vec::Vec;

use number::{ceil, floor, pow, remainder, round, sqrt, trunc};

use super::{Area, Comparison, Formula, Place, Value};
use crate::cursor::Arithmetic;
use crate::functions::{common, least, median, most, of_angle, sort_by, sum, to_angle};

const MOST_NUMBERS: usize = 512;

#[derive(Default)]
struct Arguments {
    numbers: Vec<f64>,
    filled: usize,
}

impl Arguments {
    fn add(&mut self, value: Value) {
        self.filled += usize::from(value != Value::Empty);
        self.numbers.extend(value.number());
    }
}

fn variance(numbers: &[f64], is_whole_population: bool) -> Option<f64> {
    let count = numbers.len();
    let divisor = if is_whole_population { count } else { count.saturating_sub(1) };
    let total = sum(numbers);
    let squares = numbers.iter().fold(0.0, |squares, number| squares + number * number);
    let spread = squares - total * total / count as f64;
    (divisor > 0).then(|| if spread < 0.0 { 0.0 } else { spread } / divisor as f64)
}

fn most_frequent(sorted: &[f64]) -> Option<f64> {
    let mut best = (*sorted.first()?, 1);
    let mut run = 1;
    for pair in sorted.windows(2) {
        run = if pair[0] == pair[1] { run + 1 } else { 1 };
        if run > best.1 {
            best = (pair[1], run);
        }
    }
    Some(best.0)
}

fn nearest(numbers: impl Iterator<Item = (usize, f64)>, key: f64, is_wanted: Comparison) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (index, number) in numbers {
        if is_wanted(&number, &key) && best.is_none_or(|(_, best)| is_wanted(&best, &number)) {
            best = Some((index, number));
        }
    }
    best.map(|(index, _)| index)
}

impl Formula<'_, '_> {
    pub(super) fn call(&mut self, name: &[u8]) -> Option<f64> {
        match name {
            b"median" | b"mode" => self.middle(name),
            b"sum" | b"average" | b"avg" | b"min" | b"max" | b"count" | b"counta" | b"product" | b"stdev"
            | b"stdevp" | b"var" | b"varp" => self.summary(name),
            b"if" => self.condition(),
            b"and" => Some(self.logic(true)),
            b"or" => Some(self.logic(false)),
            b"sumif" | b"countif" | b"averageif" => self.summary_if(name),
            b"maxifs" | b"minifs" => self.extreme_if(name == b"maxifs"),
            b"match" => self.position(),
            b"index" => self.element(),
            b"vlookup" => self.lookup(),
            b"large" | b"small" => self.ranked(name == b"large"),
            b"choose" => self.choice(),
            b"sumproduct" => self.sum_of_products(),
            _ => self.of_numbers(name),
        }
    }

    fn failure(&mut self) -> Option<f64> {
        self.fail();
        None
    }

    fn area(&mut self) -> Option<Area> {
        self.cursor.skip_spaces();
        let first = Place::read(&mut self.cursor);
        let last = if first.is_some() && self.cursor.eat_after_spaces(b":") {
            self.cursor.skip_spaces();
            Place::read(&mut self.cursor)
        } else {
            first
        };
        let area = first.zip(last).map(|(first, last)| Area::between(first, last));
        if area.is_none() {
            self.fail();
        }
        area
    }

    fn numbers_in(&mut self, area: Area) -> Vec<f64> {
        let mut numbers: Vec<f64> = area.places().filter_map(|place| self.cell(place).number()).collect();
        numbers.truncate(MOST_NUMBERS);
        numbers
    }

    fn each_argument(&mut self, mut take: impl FnMut(&mut Self)) {
        if self.cursor.eat_after_spaces(b")") {
            return;
        }
        loop {
            self.cursor.skip_spaces();
            take(self);
            if !self.cursor.eat_after_spaces(b",") {
                self.expect(b")");
                return;
            }
        }
    }

    /// A range skips cells without a number. So does a single cell in most functions, where others read it as 0.
    fn arguments(&mut self, skips_single_cells: bool) -> Arguments {
        let mut arguments = Arguments::default();
        self.each_argument(|formula| {
            let start = formula.cursor.place();
            if let Some(first) = Place::read(&mut formula.cursor) {
                if formula.cursor.eat_after_spaces(b":") {
                    formula.cursor.skip_spaces();
                    let Some(last) = Place::read(&mut formula.cursor) else {
                        formula.fail();
                        return;
                    };
                    Area::between(first, last).places().for_each(|place| arguments.add(formula.cell(place)));
                    return;
                }
                if skips_single_cells && matches!(formula.cursor.peek(), Some(b',' | b')')) {
                    return arguments.add(formula.cell(first));
                }
                formula.cursor.return_to(start);
            }
            arguments.add(Value::Number(formula.comparison()));
        });
        arguments
    }

    fn middle(&mut self, name: &[u8]) -> Option<f64> {
        let mut numbers = self.arguments(false).numbers;
        numbers.truncate(MOST_NUMBERS);
        let median = median(&mut numbers);
        if name == b"median" { median } else { most_frequent(&numbers) }
    }

    fn summary(&mut self, name: &[u8]) -> Option<f64> {
        let Arguments { numbers, filled } = self.arguments(true);
        let count = numbers.len() as f64;
        match name {
            b"sum" => Some(sum(&numbers)),
            b"count" => Some(count),
            b"counta" => Some(filled as f64),
            _ if numbers.is_empty() => None,
            b"product" => Some(numbers.iter().fold(1.0, |product, number| product * number)),
            b"min" => least(&numbers),
            b"max" => most(&numbers),
            b"var" => variance(&numbers, false),
            b"varp" => variance(&numbers, true),
            b"stdev" => variance(&numbers, false).map(sqrt),
            b"stdevp" => variance(&numbers, true).map(sqrt),
            _ => Some(sum(&numbers) / count),
        }
    }

    /// What is wrong in the branch that is not taken does not matter.
    fn condition(&mut self) -> Option<f64> {
        let is_true = self.comparison() != 0.0;
        self.expect(b",")?;
        let before = self.fault;
        let mut value = self.comparison();
        if !is_true {
            (self.fault, value) = (before, 0.0);
        }
        if self.cursor.eat_after_spaces(b",") {
            let before = self.fault;
            let other = self.comparison();
            if is_true {
                self.fault = before;
            } else {
                value = other;
            }
        }
        self.expect(b")");
        Some(value)
    }

    fn logic(&mut self, needs_all: bool) -> f64 {
        let mut values = Vec::new();
        self.each_argument(|formula| values.push(formula.comparison() != 0.0));
        let is_true = if needs_all { !values.contains(&false) } else { values.contains(&true) };
        f64::from(is_true && !values.is_empty())
    }

    fn criterion(&mut self) -> impl Fn(f64) -> bool + use<> {
        let operator = self.operator().unwrap_or(f64::eq);
        let limit = self.sum();
        self.expect(b")");
        move |number| operator(&number, &limit)
    }

    fn summary_if(&mut self, name: &[u8]) -> Option<f64> {
        let area = self.area()?;
        self.expect(b",")?;
        let is_wanted = self.criterion();
        let mut numbers: Vec<f64> = area.places().filter_map(|place| self.cell(place).number()).collect();
        numbers.retain(|&number| is_wanted(number));
        let count = numbers.len() as f64;
        match name {
            b"countif" => Some(count),
            b"averageif" => (!numbers.is_empty()).then(|| sum(&numbers) / count),
            _ => Some(sum(&numbers)),
        }
    }

    fn same_size(&mut self, a: Area, b: Area) -> Option<()> {
        if a.size() != b.size() {
            self.fail();
        }
        (a.size() == b.size()).then_some(())
    }

    fn extreme_if(&mut self, wants_most: bool) -> Option<f64> {
        let values = self.area()?;
        self.expect(b",")?;
        let criteria = self.area()?;
        self.expect(b",")?;
        let is_wanted = self.criterion();
        self.same_size(values, criteria)?;
        let mut numbers = Vec::new();
        for (value, criterion) in values.places().zip(criteria.places()) {
            if self.evaluation.value(criterion).number().is_some_and(&is_wanted) {
                numbers.extend(self.evaluation.value(value).number());
            }
        }
        if wants_most { most(&numbers) } else { least(&numbers) }
    }

    fn position(&mut self) -> Option<f64> {
        let key = self.comparison();
        self.expect(b",")?;
        let area = self.area()?;
        let kind = if self.cursor.eat_after_spaces(b",") { number::to_int(self.comparison()) } else { 1 };
        self.expect(b")");
        let numbers: Vec<(usize, f64)> = (1..)
            .zip(area.places())
            .filter_map(|(index, place)| Some((index, self.evaluation.value(place).number()?)))
            .collect();
        let mut all = numbers.into_iter();
        let found = match kind {
            0 => all.find(|&(_, number)| number == key).map(|(index, _)| index),
            1 => nearest(all, key, f64::le),
            _ => nearest(all, key, f64::ge),
        };
        found.map(|index| index as f64).or_else(|| self.failure())
    }

    fn element(&mut self) -> Option<f64> {
        let area = self.area()?;
        self.expect(b",")?;
        let row = i64::from(number::to_int(self.comparison()));
        let column = if self.cursor.eat_after_spaces(b",") { number::to_int(self.comparison()) } else { 0 };
        self.expect(b")");
        let [rows, _] = area.size();
        let (row, column) = match column {
            1.. => (row, column.into()),
            _ if rows == 1 => (1, row),
            _ => (row, 1),
        };
        self.element_at(area, row, column)
    }

    fn element_at(&mut self, area: Area, row: i64, column: i64) -> Option<f64> {
        let [rows, columns] = area.size();
        let inside = |at: i64, count: usize| usize::try_from(at - 1).ok().filter(|&at| at < count);
        match inside(row, rows).zip(inside(column, columns)) {
            Some((row, column)) => {
                Some(self.cell_number(Place { row: area.first.row + row, column: area.first.column + column }))
            }
            None => self.failure(),
        }
    }

    fn lookup(&mut self) -> Option<f64> {
        let key = self.comparison();
        self.expect(b",")?;
        let area = self.area()?;
        self.expect(b",")?;
        let column = i64::from(number::to_int(self.comparison()));
        let is_near = !self.cursor.eat_after_spaces(b",") || self.comparison() != 0.0;
        self.expect(b")");
        if column < 1 || column > area.size()[1] as i64 {
            return self.failure();
        }
        let keys: Vec<(usize, f64)> = (area.first.row..=area.last.row)
            .map(|row| Place { row, column: area.first.column })
            .filter_map(|place| Some((place.row - area.first.row + 1, self.evaluation.value(place).number()?)))
            .collect();
        let mut keys = keys.into_iter();
        let row = if is_near {
            nearest(keys, key, f64::le)
        } else {
            keys.find(|&(_, number)| number == key).map(|(row, _)| row)
        };
        self.element_at(area, row.unwrap_or(0) as i64, column)
    }

    fn ranked(&mut self, wants_largest: bool) -> Option<f64> {
        let area = self.area()?;
        self.expect(b",")?;
        let rank = number::to_int(self.comparison());
        self.expect(b")");
        let mut numbers = self.numbers_in(area);
        sort_by(&mut numbers, |a, b| a > b);
        if wants_largest {
            numbers.reverse();
        }
        let index = usize::try_from(rank).ok().and_then(|rank| rank.checked_sub(1));
        index.and_then(|index| numbers.get(index).copied()).or_else(|| self.failure())
    }

    fn choice(&mut self) -> Option<f64> {
        let wanted = number::to_int(self.comparison());
        self.expect(b",")?;
        let mut values = Vec::new();
        self.each_argument(|formula| values.push(formula.comparison()));
        let index = usize::try_from(wanted).ok().and_then(|wanted| wanted.checked_sub(1));
        index.and_then(|index| values.get(index).copied()).or_else(|| self.failure())
    }

    fn sum_of_products(&mut self) -> Option<f64> {
        let a = self.area()?;
        self.expect(b",")?;
        let b = self.area()?;
        self.expect(b")");
        self.same_size(a, b)?;
        Some(a.places().zip(b.places()).fold(0.0, |sum, (a, b)| sum + self.cell_number(a) * self.cell_number(b)))
    }

    fn of_numbers(&mut self, name: &[u8]) -> Option<f64> {
        let mut numbers = Vec::new();
        self.each_argument(|formula| numbers.push(formula.comparison()));
        let second = numbers.get(1).copied();
        let scale = second.map_or(1.0, |places| pow(10.0, places));
        let value = numbers.first().and_then(|&x| match name {
            b"int" => Some(floor(x)),
            b"ceiling" => Some(ceil(x)),
            b"round" => Some(round(x * scale) / scale),
            b"trunc" | b"rounddown" => Some(trunc(x * scale) / scale),
            b"roundup" => Some(if x * scale >= 0.0 { ceil(x * scale) } else { floor(x * scale) } / scale),
            b"mod" => second.map(|divisor| remainder(x, divisor)),
            b"pow" | b"power" => second.map(|exponent| pow(x, exponent)),
            b"not" => Some(f64::from(x == 0.0)),
            b"log" => Some(number::ln(x) / second.map_or(number::ln(10.0), number::ln)),
            _ => common(name, x).or_else(|| of_angle(name, x)).or_else(|| to_angle(name, x)),
        });
        value.or_else(|| self.failure())
    }
}
