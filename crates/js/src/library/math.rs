use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop, number};

pub fn log2(x: f64) -> f64 {
    number::ln(x) / core::f64::consts::LN_2
}

pub fn log10(x: f64) -> f64 {
    number::ln(x) / core::f64::consts::LN_10
}

pub fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x
    }
}

pub fn leading_zeros(x: f64) -> f64 {
    f64::from(number::to_int32(x).leading_zeros())
}

pub fn multiply_int32(x: f64, y: f64) -> f64 {
    f64::from(number::to_int32(x).wrapping_mul(number::to_int32(y)))
}

impl<H: Host> Machine<H> {
    pub fn best(&mut self, arguments: &[Value], start: f64, is_better: fn(&f64, &f64) -> bool) -> Eval {
        let mut best = start;
        for &value in arguments {
            let number = self.as_number(value)?;
            if number.is_nan() {
                return Ok(number.into());
            }
            if is_better(&number, &best) {
                best = number;
            }
        }
        Ok(best.into())
    }

    pub fn hypotenuse(&mut self, arguments: &[Value]) -> Eval {
        let mut sum = 0.0;
        for &value in arguments {
            let number = self.as_number(value)?;
            sum += number * number;
        }
        Ok(number::sqrt(sum).into())
    }

    pub fn random(&mut self, arguments: &[Value]) -> Eval {
        if self.random == 0 {
            self.random = self.host.random_seed() | 1;
        }
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        let Some(&limit) = arguments.first() else {
            return Ok(((self.random >> 11) as f64 / (1_u64 << 53) as f64).into());
        };
        let limit = u64::try_from(number::to_long(self.as_number(limit)?)).unwrap_or(0);
        Ok((self.random.checked_rem(limit).unwrap_or(0) as f64).into())
    }

    pub fn parse_int(&mut self, arguments: &[Value]) -> Eval {
        let (text, radix) = first_two(arguments);
        let text = self.as_text(text)?;
        let radix = if matches!(radix, Value::Undefined) { 0 } else { self.as_int(radix)? };
        Ok(number::parse_integer(self.heap.text(text), radix).into())
    }

    pub fn parse_float(&mut self, arguments: &[Value]) -> Eval {
        let text = self.as_text(nth(arguments, 0))?;
        Ok(number::parse_start(self.heap.text(text)).into())
    }

    pub fn number_method(&mut self, receiver: Value, name: &[u8], arguments: &[Value]) -> Eval {
        if name == b"valueOf" {
            return Ok(receiver);
        }
        let value = self.as_number(receiver)?;
        let argument = nth(arguments, 0);
        let given = !matches!(argument, Value::Undefined);
        let text = match name {
            b"toString" if matches!(receiver, Value::Bool(_)) => return self.as_text(receiver).map(Value::String),
            b"toString" => {
                let radix = if given { self.as_int(argument)? } else { 10 };
                number::to_radix(value, u8::try_from(radix).unwrap_or(10))
            }
            b"toFixed" => number::to_fixed(value, if given { self.as_int(argument)? } else { 0 }),
            b"toExponential" => number::to_exponential(value, if given { self.as_int(argument)? } else { 6 }),
            b"toPrecision" if given => number::to_precision(value, self.as_int(argument)?),
            b"toPrecision" => number::to_text(value),
            b"toLocaleString" => number::with_separators(value),
            _ => return Err(Stop::Failed("no such number method")),
        };
        self.heap.string(&text).map(Value::String)
    }
}

pub fn is_integer(x: f64) -> bool {
    x.is_finite() && x == number::trunc(x)
}

pub fn is_safe_integer(x: f64) -> bool {
    const MOST: f64 = ((1_u64 << 53) - 1) as f64;
    is_integer(x) && (-MOST..=MOST).contains(&x)
}
