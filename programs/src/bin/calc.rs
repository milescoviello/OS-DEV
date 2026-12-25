#![no_std]
#![no_main]

extern crate alloc;

use formula::Angles;
use formula::calculator::Calculator;
use ulib::console::{read_line, write};
use ulib::print;

const LARGEST_EXACT: f64 = 9_007_199_254_740_992.0;

fn show(number: f64) {
    print!("  = ");
    print!(in Yellow, "");
    write(&number::to_text(number));
    if (0.0..LARGEST_EXACT).contains(&number) && number == number::trunc(number) {
        print!(in Grey, "  0x{:X}", number as u64);
    }
    print!(in Green, "\n");
}

fn use_angles(calculator: &mut Calculator, angles: Angles) {
    calculator.angles = angles;
    let message = match angles {
        Angles::Degrees => "DEGREES (sin/cos/tan take degrees; asin/acos/atan return them)",
        Angles::Radians => "RADIANS",
    };
    print!(in Yellow, "  angle mode: {message}\n");
    print!(in Green, "");
}

fn run() {
    print!(in Cyan, "\n  OS-DEV calc: + - * / % ^(pow) ! & | << >> ~ ( ) 0x 0b\n");
    print!(in Grey, "  fns: sqrt cbrt sin cos tan asin acos atan sinh cosh tanh ln log log2 log10 exp abs sign\n");
    print!("       floor ceil round trunc fact(n) n!  min max hypot atan2 gcd lcm ncr npr (a,b)\n");
    print!("       stats: sum mean avg stdev variance median count (a,b,c,...)\n");
    print!("  consts: pi e ans ; e.g. sqrt(2)  sin(pi/2)  5!  ncr(52,5)  2^10 ; 'deg'/'rad' mode ; 'q' quit\n\n");
    print!(in Green, "");
    let mut calculator = Calculator::default();
    let mut room = [0; 127];
    loop {
        print!("{}", if calculator.angles == Angles::Degrees { "calc[deg]> " } else { "calc> " });
        match read_line(&mut room) {
            b"" => {}
            b"q" | b"quit" | b"exit" => return print!("bye!\n"),
            b"deg" => use_angles(&mut calculator, Angles::Degrees),
            b"rad" => use_angles(&mut calculator, Angles::Radians),
            line => {
                if let Ok(number) = calculator.value(line) {
                    calculator.answer = number;
                    show(number);
                } else {
                    print!(in Red, "  ? syntax error\n");
                    print!(in Green, "");
                }
            }
        }
    }
}

ulib::main!(run);
