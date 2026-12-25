#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, ESCAPE, LEFT, RIGHT, UP, wait_for_key};
use ulib::time::{Date, now};
use ulib::{clear, print};

fn day_cell(day: i32, is_today: bool) -> [u8; 4] {
    if day < 1 {
        return [b' '; 4];
    }
    let tens = if day >= 10 { b'0' + (day / 10) as u8 } else { b' ' };
    let [open, close] = if is_today { *b"[]" } else { *b"  " };
    [open, tens, b'0' + (day % 10) as u8, close]
}

fn show(month: Date, today: Date) {
    clear();
    print!(in Cyan, "    {} {}", month.month_name(), month.year);
    print!(in Green, "\n\n");
    print!(in Orange, "  Su");
    print!(in Blue, "  Mo  Tu  We  Th  Fr");
    print!(in Orange, "  Sa");
    print!(in Green, "\n");
    let first = Date { day: 1, ..month }.weekday();
    let last = month.days_in_month();
    for row in (0..6).take_while(|row| row * 7 - first < last) {
        print!(" ");
        print_cells((0..7).flat_map(|column| {
            let day = Date { day: row * 7 + column - first + 1, ..month };
            let day = if day.day > last { Date { day: 0, ..day } } else { day };
            let color: Color = match column {
                _ if day == today => Cyan,
                0 | 6 => Orange,
                _ => Green,
            };
            day_cell(day.day, day == today).map(|character| (character, color))
        }));
        print!(in Green, "\n");
    }
    print!(in Grey, "\n arrows: month / year   t today   q quit\n");
    ulib::set_color(Green);
}

fn run() {
    let (mut today, _) = now();
    if !(1..=12).contains(&today.month) {
        today.month = 1;
    }
    let mut month = today;
    show(month, today);
    loop {
        match wait_for_key() {
            b'q' | ESCAPE => return,
            b't' => month = today,
            LEFT if month.month == 1 => month = Date { year: month.year - 1, month: 12, ..month },
            LEFT => month.month -= 1,
            RIGHT if month.month == 12 => month = Date { year: month.year + 1, month: 1, ..month },
            RIGHT => month.month += 1,
            UP => month.year += 1,
            DOWN => month.year -= 1,
            _ => continue,
        }
        month.year = month.year.max(1);
        show(month, today);
    }
}

ulib::main!(run);
