use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId};
use crate::library::nth;
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop, number};

const DAY: i64 = 86_400;
const MOST: i64 = 1_000_000_000;

#[derive(Clone, Copy)]
pub struct Fields([i64; 6]);

fn days_before(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

pub fn fields(values: &[Value]) -> Fields {
    let field = |at| nth(values, at).as_number().unwrap_or(0.0) as i64;
    Fields(core::array::from_fn(field))
}

impl Fields {
    fn from_seconds(seconds: i64) -> Self {
        let (days, time) = (seconds.div_euclid(DAY) + 719_468, seconds.rem_euclid(DAY));
        let (era, day_of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let month = (shifted + 2) % 12 + 1;
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        let day = day_of_year - (153 * shifted + 2) / 5 + 1;
        Self([year, month, day, time / 3600, time % 3600 / 60, time % 60])
    }

    fn seconds(self) -> i64 {
        let [year, month, day, hour, minute, second] = self.0;
        days_before(year, month, day) * DAY + hour * 3600 + minute * 60 + second
    }

    pub fn milliseconds(self) -> i64 {
        self.seconds().saturating_mul(1000)
    }

    fn normalized(self) -> Self {
        let [year, month, rest @ ..] = self.0.map(|field| field.clamp(-MOST, MOST));
        let months = month - 1;
        let [day, hour, minute, second] = rest;
        let whole = Self([year + months.div_euclid(12), months.rem_euclid(12) + 1, day, hour, minute, second]);
        Self::from_seconds(whole.seconds())
    }

    fn parse(text: &[u8]) -> Option<Self> {
        let mut fields = [0, 1, 1, 0, 0, 0];
        let start = text.iter().position(|byte| !matches!(byte, b' ' | b'\t'))?;
        let mut rest = &text[start..];
        for (at, field) in fields.iter_mut().enumerate() {
            let after = match (at, rest.first()) {
                (0, _) => rest,
                (1 | 2, Some(b'-')) | (3, Some(b'T' | b' ')) | (4 | 5, Some(b':')) => &rest[1..],
                (1 | 2, _) => continue,
                _ => break,
            };
            let digits = after.iter().take_while(|byte| byte.is_ascii_digit()).count();
            if digits == 0 {
                if at < 3 {
                    return None;
                }
                break;
            }
            let add = |value: i64, &byte: &u8| (value * 10 + i64::from(byte - b'0')).min(MOST);
            *field = after[..digits].iter().fold(0, add);
            rest = &after[digits..];
        }
        Some(Self(fields))
    }

    pub fn to_text(self, separator: u8) -> Vec<u8> {
        let mut text = Vec::with_capacity(24);
        for (at, field) in self.0.into_iter().enumerate() {
            match at {
                0 => {}
                1 | 2 => text.push(b'-'),
                3 => text.push(separator),
                _ => text.push(b':'),
            }
            let places: &[i64] = if at == 0 { &[1000, 100, 10, 1] } else { &[10, 1] };
            text.extend(places.iter().map(|place| b'0' + (field / place).rem_euclid(10) as u8));
        }
        text
    }
}

impl<H: Host> Machine<H> {
    fn now(&mut self) -> Fields {
        Fields(self.host.clock())
    }

    pub fn make_date(&mut self, arguments: &[Value]) -> Eval {
        let fields = match *arguments {
            [Value::Number(milliseconds)] => Fields::from_seconds(number::to_long(milliseconds).div_euclid(1000)),
            [Value::Object(id)] if self.heap.object(id).kind == Kind::Date => fields(self.heap.values(id)),
            [_, _, ..] => {
                let mut fields = [0, 0, 1, 0, 0, 0];
                for (field, &argument) in fields.iter_mut().zip(arguments) {
                    *field = number::to_long(self.as_number(argument)?).clamp(-MOST, MOST);
                }
                fields[1] += 1;
                Fields(fields).normalized()
            }
            [Value::String(text)] => match Fields::parse(self.heap.text(text)) {
                Some(fields) => fields,
                None => self.now(),
            },
            _ => self.now(),
        };
        let date = self.heap.new_object(Kind::Date)?;
        self.heap.extend(date, &fields.0.map(|field| Value::from(field as f64)))?;
        Ok(Value::Object(date))
    }

    pub fn date_now(&mut self, _: &[Value]) -> Eval {
        Ok((self.now().milliseconds() as f64).into())
    }

    pub fn date_parse(&mut self, arguments: &[Value]) -> Eval {
        let text = nth(arguments, 0).as_string();
        let fields = text.and_then(|text| Fields::parse(self.heap.text(text)));
        Ok(fields.map_or(0.0, |fields| fields.milliseconds() as f64).into())
    }

    fn change_date(&mut self, id: ObjectId, fields: Fields) -> Value {
        let values = fields.0.map(|field| Value::from(field as f64));
        self.heap.object_mut(id).values.copy_from_slice(&values);
        (fields.milliseconds() as f64).into()
    }

    pub fn date_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let known = fields(self.heap.values(id));
        if let Some(rest) = name.strip_prefix(b"getUTC") {
            return self.date_method(id, &[b"get", rest].concat(), arguments);
        }
        let get = |at: usize, less: i64| Ok(Value::from((known.0[at] - less) as f64));
        let mut set = |at: usize, more: i64| {
            let mut fields = known;
            if let Some(&value) = arguments.first() {
                fields.0[at] = number::to_long(self.as_number(value)?).clamp(-MOST, MOST) + more;
            }
            Ok(self.change_date(id, fields.normalized()))
        };
        match name {
            b"getFullYear" => get(0, 0),
            b"getMonth" => get(1, 1),
            b"getDate" => get(2, 0),
            b"getHours" => get(3, 0),
            b"getMinutes" => get(4, 0),
            b"getSeconds" => get(5, 0),
            b"setFullYear" => set(0, 0),
            b"setMonth" => set(1, 1),
            b"setDate" => set(2, 0),
            b"setHours" => set(3, 0),
            b"setMinutes" => set(4, 0),
            b"setSeconds" => set(5, 0),
            b"getMilliseconds" | b"getTimezoneOffset" => Ok(0.into()),
            b"getDay" => Ok(((known.seconds().div_euclid(DAY) + 4).rem_euclid(7) as f64).into()),
            b"getTime" | b"valueOf" => Ok((known.milliseconds() as f64).into()),
            b"setTime" => {
                let milliseconds = number::to_long(self.as_number(nth(arguments, 0))?);
                Ok(self.change_date(id, Fields::from_seconds(milliseconds.div_euclid(1000))))
            }
            b"toISOString" | b"toJSON" => {
                let text = [known.to_text(b'T').as_slice(), b".000Z"].concat();
                self.heap.string(&text).map(Value::String)
            }
            b"toString"
            | b"toLocaleString"
            | b"toLocaleDateString"
            | b"toLocaleTimeString"
            | b"toDateString"
            | b"toTimeString"
            | b"toUTCString"
            | b"toGMTString" => self.heap.string(&known.to_text(b' ')).map(Value::String),
            _ => Err(Stop::Failed("unknown Date method")),
        }
    }
}
