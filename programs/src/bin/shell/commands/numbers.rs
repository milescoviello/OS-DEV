use alloc::format;
use alloc::string::String;

use ulib::Color::*;
use ulib::system::set_clock_from_network;
use ulib::time::{self, Date};

use super::super::words::Words;
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("factor", Something, factor),
    ("roll", Something, roll),
    ("roman", Something, roman),
    ("base", Something, bases),
    ("dec", Something, decimal),
    ("gcd", Something, divisor),
    ("primes", Something, primes),
    ("fizzbuzz", Something, fizzbuzz),
    ("fib", Something, fibonacci),
    ("stats", Something, statistics),
    ("size", Something, size),
    ("dur", Something, duration),
    ("cal", Anything, calendar),
    ("weekday", Something, weekday),
    ("date", Anything, date),
    ("sntp", Nothing, synchronize),
    ("ntpdate", Nothing, synchronize),
];

fn number_in(rest: &[u8], range: core::ops::RangeInclusive<i64>) -> Option<i64> {
    Words(rest).digits().filter(|number| range.contains(number))
}

fn factor(shell: &mut Shell, rest: &[u8]) {
    const LARGEST_DIVISOR: i64 = 3_000_000;
    let Some(number) = number_in(rest, 2..=i64::MAX) else {
        return say!(shell, "usage: factor <n>  (n >= 2)\n");
    };
    say!(shell, format!("{number}:"));
    let mut left = number;
    for divisor in core::iter::once(2).chain((3..=LARGEST_DIVISOR).step_by(2)) {
        if divisor > 2 && divisor > left / divisor {
            break;
        }
        while left % divisor == 0 {
            say!(shell, format!(" {divisor}"));
            left /= divisor;
        }
    }
    say!(shell, if left > 1 { format!(" {left}\n") } else { "\n".into() });
}

fn roll(shell: &mut Shell, rest: &[u8]) {
    const MOST_DICE: i64 = 40;
    let mut words = Words(rest);
    let first = words.digits().unwrap_or(0);
    let has_count = matches!(words.0, [b'd' | b'D', ..]);
    let (count, sides) = if has_count {
        words.0 = &words.0[1..];
        let sides = if words.0.starts_with(b" ") { None } else { words.digits() };
        (first.clamp(1, MOST_DICE), sides.unwrap_or(0))
    } else {
        (1, first)
    };
    if !(2..=1000).contains(&sides) {
        return say!(shell, "usage: roll NdM  (e.g. roll 2d6)\n");
    }
    say!(shell, " ");
    let mut total = 0;
    for _ in 0..count {
        let number = i64::from(shell.dice.next()) % sides + 1;
        total += number;
        say!(shell, format!("{number} "));
    }
    say!(shell, if count > 1 { format!(" total {total}\n") } else { "\n".into() });
}

fn roman(shell: &mut Shell, rest: &[u8]) {
    const SIGNS: [(i64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let Some(mut left) = number_in(rest, 1..=3999) else { return say!(shell, "usage: roman <1-3999>\n") };
    let mut out = String::from("  ");
    for (value, sign) in SIGNS {
        while left >= value {
            out.push_str(sign);
            left -= value;
        }
    }
    say!(shell, out, "\n");
}

fn bases(shell: &mut Shell, rest: &[u8]) {
    let Some(number) = Words(rest).digits() else {
        return say!(shell, "usage: base <decimal>   (e.g. base 255)\n");
    };
    say!(shell, format!("  bin {number:b}  oct {number:o}  hex {number:x}\n"));
}

fn decimal(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: u64 = 1_000_000_000_000_000_000;
    let text = Words(rest).rest();
    let (base, digits) = match text {
        [b'0', b'x' | b'X', digits @ ..] => (16, digits),
        [b'0', b'b' | b'B', digits @ ..] => (2, digits),
        [b'0', b'o' | b'O', digits @ ..] => (8, digits),
        digits => (10, digits),
    };
    let mut value = None;
    for digit in digits.iter().map_while(|&byte| char::from(byte).to_digit(base)) {
        let before = value.unwrap_or(0);
        if before > LARGEST {
            break;
        }
        value = Some(before.wrapping_mul(base.into()).wrapping_add(digit.into()));
    }
    match value {
        Some(value) => say!(shell, format!("  {value}\n")),
        None => say!(shell, "usage: dec <0x.. | 0b.. | 0o.. | decimal>\n"),
    }
}

fn divisor(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let mut next = || words.digits().filter(|&number| number > 0);
    let (Some(first), Some(second)) = (next(), next()) else {
        return say!(shell, "usage: gcd <a> <b>   (e.g. gcd 12 18)\n");
    };
    let (mut common, mut other) = (first, second);
    while other != 0 {
        (common, other) = (other, common % other);
    }
    say!(shell, format!("  gcd={common}  lcm={}\n", (first / common).wrapping_mul(second)));
}

fn primes(shell: &mut Shell, rest: &[u8]) {
    let Some(last) = number_in(rest, 2..=10_000) else { return say!(shell, "usage: primes <2-10000>\n") };
    say!(shell, "  ");
    let is_prime = |number: &i64| (2..).take_while(|divisor| divisor * divisor <= *number).all(|by| number % by != 0);
    for prime in (2..=last).filter(is_prime) {
        say!(shell, format!("{prime} "));
    }
    say!(shell, "\n");
}

fn fizzbuzz(shell: &mut Shell, rest: &[u8]) {
    let Some(last) = number_in(rest, 1..=1000) else { return say!(shell, "usage: fizzbuzz <1-1000>\n") };
    say!(shell, "  ");
    for number in 1..=last {
        let word = match (number % 3, number % 5) {
            (0, 0) => "FizzBuzz".into(),
            (0, _) => "Fizz".into(),
            (_, 0) => "Buzz".into(),
            _ => format!("{number}"),
        };
        say!(shell, word, " ");
    }
    say!(shell, "\n");
}

fn fibonacci(shell: &mut Shell, rest: &[u8]) {
    const MOST: i64 = 90;
    let place = Words(rest).digits().unwrap_or(0);
    if place > MOST {
        return say!(shell, "fib: max 90 (fib(91)+ overflows 64-bit)\n");
    }
    let (number, _) = (0..place).fold((0_i64, 1_i64), |(one, next), _| (next, one + next));
    say!(shell, format!("  {number}\n"));
}

fn statistics(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let numbers: alloc::vec::Vec<_> = core::iter::from_fn(|| words.digits()).collect();
    let (Some(least), Some(most)) = (numbers.iter().min(), numbers.iter().max()) else {
        return say!(shell, "usage: stats <n1> <n2> ...\n");
    };
    let sum = numbers.iter().fold(0_i64, |sum, number| sum.wrapping_add(*number));
    say!(shell, format!("  count={}  min={least}  max={most}  sum={sum}\n", numbers.len()));
}

fn in_units(mut value: i64, units: &[(i64, &str)], last_unit: &str) -> String {
    let mut out = String::from("  ");
    for (size, name) in units {
        if value >= *size || out.len() > 2 {
            out.push_str(&format!("{}{name} ", value / size));
        }
        value %= size;
    }
    out + &format!("{value}{last_unit}\n")
}

fn size(shell: &mut Shell, rest: &[u8]) {
    match Words(rest).digits() {
        Some(bytes) => say!(shell, in_units(bytes, &[(1 << 30, " GB"), (1 << 20, " MB"), (1 << 10, " KB")], " B")),
        None => say!(shell, "usage: size <bytes>   (e.g. size 1536000)\n"),
    }
}

fn duration(shell: &mut Shell, rest: &[u8]) {
    match Words(rest).digits() {
        Some(seconds) => say!(shell, in_units(seconds, &[(86_400, "d"), (3600, "h"), (60, "m")], "s")),
        None => say!(shell, "usage: dur <seconds>   (e.g. dur 90061)\n"),
    }
}

fn show_month(shell: &mut Shell, year: i32, month: i32, today: i32) {
    let first = Date { year, month, day: 1 };
    let start = first.weekday();
    say!(shell, format!("    {} {year}\n Su Mo Tu We Th Fr Sa\n", first.month_name()));
    say!(shell, "   ".repeat(start as usize));
    for day in 1..=first.days_in_month() {
        if day == today {
            shell.write_in(Cyan, format!(" {day:2}"));
        } else {
            say!(shell, format!(" {day:2}"));
        }
        if (start + day) % 7 == 0 {
            say!(shell, "\n");
        }
    }
    if (start + first.days_in_month()) % 7 != 0 {
        say!(shell, "\n");
    }
}

fn calendar(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let number = |words: &mut Words| words.digits().and_then(|number| i32::try_from(number).ok()).unwrap_or(0);
    let Date { year, month, day } = time::now().0;
    if words.is_empty() {
        show_month(shell, year, month, day);
    } else if words.take(b"-y") {
        match number(&mut words) {
            year @ 1..=9999 => (1..=12).for_each(|month| show_month(shell, year, month, 0)),
            _ => say!(shell, "usage: cal -y <year>\n"),
        }
    } else if words.take(b"-3") {
        let (last_year, last_month) = if month == 1 { (year - 1, 12) } else { (year, month - 1) };
        let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
        show_month(shell, last_year, last_month, 0);
        show_month(shell, year, month, day);
        show_month(shell, next_year, next_month, 0);
    } else {
        match (number(&mut words), number(&mut words)) {
            (month @ 1..=12, year @ 1..=9999) => show_month(shell, year, month, 0),
            _ => say!(shell, "usage: cal <month 1-12> <year>  |  cal -y <year>  |  cal -3\n"),
        }
    }
}

fn weekday(shell: &mut Shell, rest: &[u8]) {
    const NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let text = Words(rest).rest();
    let digits = text.first_chunk::<8>().filter(|digits| digits.iter().all(u8::is_ascii_digit));
    let Some(digits) = digits else { return say!(shell, "usage: weekday YYYYMMDD   (e.g. weekday 20000101)\n") };
    let number = |digits: &[u8]| digits.iter().fold(0, |number, digit| number * 10 + i32::from(digit - b'0'));
    let date = Date { year: number(&digits[..4]), month: number(&digits[4..6]), day: number(&digits[6..]) };
    if (1..=12).contains(&date.month) && (1..=31).contains(&date.day) {
        say!(shell, "  ", NAMES[date.weekday() as usize % 7], "\n");
    } else {
        say!(shell, "weekday: bad date\n");
    }
}

fn date(shell: &mut Shell, rest: &[u8]) {
    let mut room = [0; 24];
    let now = time::text(&mut room);
    let Some(format) = Words(rest).0.strip_prefix(b"+") else {
        let (day, time) = now.split_at(now.iter().position(|&byte| byte == b' ').unwrap_or(now.len()));
        shell.write_in(Cyan, day);
        return shell.write_in(Yellow, time);
    };
    let part = |range: core::ops::Range<usize>| now.get(range).unwrap_or_default();
    let mut rest = format;
    while let [byte, after @ ..] = rest {
        let [b'%', sign, after @ ..] = rest else {
            say!(shell, [*byte]);
            rest = after;
            continue;
        };
        rest = after;
        let text = match sign {
            b'Y' => part(0..4),
            b'y' => part(2..4),
            b'm' => part(5..7),
            b'd' => part(8..10),
            b'H' => part(11..13),
            b'M' => part(14..16),
            b'S' => part(17..19),
            b'F' => part(0..10),
            b'T' => part(11..19),
            b'%' => b"%",
            _ => &[b'%', *sign],
        };
        say!(shell, text);
    }
    say!(shell, "\n");
}

fn synchronize(shell: &mut Shell, _: &[u8]) {
    let (mut before, mut after) = ([0; 24], [0; 24]);
    let before = time::text(&mut before);
    say!(shell, "sntp: querying pool.ntp.org (UDP 123)...\n");
    if set_clock_from_network().is_none() {
        say!(shell, "sntp: no reply (UDP 123 may be blocked)\n");
        shell.status = 1;
        return;
    }
    let after = time::text(&mut after);
    say!(shell, "  before: ", before, "  after:  ", after, "  clock synced (UTC) from pool.ntp.org\n");
}
