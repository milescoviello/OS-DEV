#![no_std]
#![no_main]

extern crate alloc;

use alloc::rc::Rc;
use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::{read_line, write};
use ulib::{files, interrupt, print, program, set_color};

const MOST_VALUES: usize = 256;
const MOST_VARIABLES: usize = 64;
const MOST_WORDS: usize = 96;
const DEEPEST_CALL: usize = 64;
const DEEPEST_LOOP: usize = 32;
const TRUE: i64 = -1;

type Tokens = Rc<[Vec<u8>]>;

enum Meaning {
    Code(Tokens),
    Value(i64),
}

struct Word {
    name: Vec<u8>,
    meaning: Meaning,
}

struct Loop {
    index: i64,
    limit: i64,
}

struct Stop;

struct Forth {
    stack: Vec<i64>,
    variables: [i64; MOST_VARIABLES],
    named_variables: usize,
    words: Vec<Word>,
    loops: Vec<Loop>,
}

fn tokens(line: &[u8]) -> Tokens {
    line.split(|byte| matches!(byte, b' ' | b'\t')).filter(|token| !token.is_empty()).map(Vec::from).collect()
}

fn parse_number(token: &[u8]) -> Option<i64> {
    let (is_negative, digits) = token.strip_prefix(b"-").map_or((false, token), |digits| (true, digits));
    let (radix, digits) = match digits {
        [b'0', b'x' | b'X', digits @ ..] if !digits.is_empty() => (16, digits),
        digits => (10, digits),
    };
    let add = |number: i64, &digit: &u8| {
        let digit = char::from(digit).to_digit(radix)?;
        Some(number.wrapping_mul(radix.into()).wrapping_add(digit.into()))
    };
    let number = digits.iter().try_fold(0, add).filter(|_| !digits.is_empty())?;
    Some(if is_negative { number.wrapping_neg() } else { number })
}

fn truth(is_true: bool) -> i64 {
    if is_true { TRUE } else { 0 }
}

fn skip_branch(tokens: &[Vec<u8>], start: usize, stops_at_else: bool) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(start) {
        match &*token.to_ascii_lowercase() {
            b"if" => depth += 1,
            b"else" if depth == 0 && stops_at_else => return at,
            b"then" if depth == 0 => return at,
            b"then" => depth -= 1,
            _ => {}
        }
    }
    tokens.len()
}

impl Forth {
    const fn new() -> Self {
        Self {
            stack: Vec::new(),
            variables: [0; MOST_VARIABLES],
            named_variables: 0,
            words: Vec::new(),
            loops: Vec::new(),
        }
    }

    fn push(&mut self, value: i64) -> Result<(), Stop> {
        if self.stack.len() == MOST_VALUES {
            return Err(Stop);
        }
        self.stack.push(value);
        Ok(())
    }

    fn pop(&mut self) -> Result<i64, Stop> {
        self.stack.pop().ok_or(Stop)
    }

    fn pop_two(&mut self) -> Result<[i64; 2], Stop> {
        let second = self.pop()?;
        Ok([self.pop()?, second])
    }

    fn push_all<const COUNT: usize>(&mut self, values: [i64; COUNT]) -> Result<(), Stop> {
        values.into_iter().try_for_each(|value| self.push(value))
    }

    fn variable(&mut self) -> Result<Option<&mut i64>, Stop> {
        let address = self.pop()?;
        Ok(usize::try_from(address).ok().and_then(|address| self.variables.get_mut(address)))
    }

    fn define(&mut self, name: Option<&Vec<u8>>, meaning: Meaning) -> Result<(), Stop> {
        let name = name.ok_or(Stop)?.clone();
        if self.words.len() == MOST_WORDS {
            print!("forth: dictionary full\n");
            return Err(Stop);
        }
        self.words.push(Word { name, meaning });
        Ok(())
    }

    fn find(&self, name: &[u8]) -> Option<&Word> {
        self.words.iter().rev().find(|word| word.name.eq_ignore_ascii_case(name))
    }

    fn run_line(&mut self, line: &[u8]) -> Result<(), Stop> {
        let result = self.run(&tokens(line), 0);
        if result.is_err() {
            self.loops.clear();
        }
        result
    }

    fn run(&mut self, tokens: &Tokens, depth: usize) -> Result<(), Stop> {
        if depth > DEEPEST_CALL {
            print!("forth: recursion too deep\n");
            return Err(Stop);
        }
        let mut starts = Vec::new();
        let mut loop_starts = Vec::new();
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            if interrupt::is_pending() {
                return Err(Stop);
            }
            let name = token.to_ascii_lowercase();
            let end_of = |mark: &[u8]| {
                let rest = tokens.iter().skip(at);
                at + rest.take_while(|token| !token.eq_ignore_ascii_case(mark)).count()
            };
            at = match &*name {
                b"(" => end_of(b")"),
                b"\\" => return Ok(()),
                b":" => {
                    let end = end_of(b";");
                    let code = tokens.get(at + 2..end).unwrap_or_default().into();
                    self.define(tokens.get(at + 1), Meaning::Code(code))?;
                    end
                }
                b"variable" => {
                    let address = self.named_variables;
                    *self.variables.get_mut(address).ok_or(Stop)? = 0;
                    self.define(tokens.get(at + 1), Meaning::Value(address as i64))?;
                    self.named_variables += 1;
                    at + 1
                }
                b"constant" => {
                    let value = self.pop()?;
                    self.define(tokens.get(at + 1), Meaning::Value(value))?;
                    at + 1
                }
                b".\"" => print_text(tokens, at + 1),
                b"if" if self.pop()? == 0 => skip_branch(tokens, at + 1, true),
                b"else" => skip_branch(tokens, at + 1, false),
                b"begin" => {
                    starts.push(at);
                    at
                }
                b"until" if self.pop()? == 0 => *starts.last().unwrap_or(&at),
                b"until" => {
                    starts.pop();
                    at
                }
                b"again" => *starts.last().unwrap_or(&at),
                b"do" => {
                    let [limit, index] = self.pop_two()?;
                    if self.loops.len() == DEEPEST_LOOP {
                        return Err(Stop);
                    }
                    self.loops.push(Loop { index, limit });
                    loop_starts.push(at);
                    at
                }
                b"loop" => match self.loops.last_mut().zip(loop_starts.last()) {
                    Some((turn, &start)) if turn.index.wrapping_add(1) < turn.limit => {
                        turn.index += 1;
                        start
                    }
                    Some(_) => {
                        self.loops.pop();
                        loop_starts.pop();
                        at
                    }
                    None => at,
                },
                b";" | b"if" | b"then" => at,
                name => {
                    self.run_word(token, name, depth)?;
                    at
                }
            } + 1;
        }
        Ok(())
    }

    fn run_word(&mut self, token: &[u8], name: &[u8], depth: usize) -> Result<(), Stop> {
        if let Some(number) = parse_number(token) {
            return self.push(number);
        }
        if name == b"i" {
            return self.push(self.loops.last().map_or(0, |turn| turn.index));
        }
        match self.find(name).map(|word| &word.meaning) {
            Some(&Meaning::Value(value)) => self.push(value),
            Some(Meaning::Code(code)) => {
                let code = Rc::clone(code);
                self.run(&code, depth + 1)
            }
            None => self.run_known(token, name),
        }
    }

    fn run_known(&mut self, token: &[u8], name: &[u8]) -> Result<(), Stop> {
        match name {
            b"negate" | b"abs" | b"1+" | b"1-" | b"0=" | b"0<" | b"invert" => {
                let a = self.pop()?;
                self.push(match name {
                    b"negate" => a.wrapping_neg(),
                    b"abs" => a.wrapping_abs(),
                    b"1+" => a.wrapping_add(1),
                    b"1-" => a.wrapping_sub(1),
                    b"0=" => truth(a == 0),
                    b"0<" => truth(a < 0),
                    _ => !a,
                })
            }
            b"+" | b"-" | b"*" | b"/" | b"mod" | b"=" | b"<>" | b"<" | b">" | b"<=" | b">=" | b"and" | b"or"
            | b"xor" => {
                let [a, b] = self.pop_two()?;
                self.push(match name {
                    b"+" => a.wrapping_add(b),
                    b"-" => a.wrapping_sub(b),
                    b"*" => a.wrapping_mul(b),
                    b"/" | b"mod" if b == 0 => 0,
                    b"/" => a.wrapping_div(b),
                    b"mod" => a.wrapping_rem(b),
                    b"=" => truth(a == b),
                    b"<>" => truth(a != b),
                    b"<" => truth(a < b),
                    b">" => truth(a > b),
                    b"<=" => truth(a <= b),
                    b">=" => truth(a >= b),
                    b"and" => a & b,
                    b"or" => a | b,
                    _ => a ^ b,
                })
            }
            b"dup" => {
                let a = self.pop()?;
                self.push_all([a, a])
            }
            b"swap" | b"over" | b"nip" | b"tuck" | b"2dup" => {
                let [a, b] = self.pop_two()?;
                match name {
                    b"swap" => self.push_all([b, a]),
                    b"over" => self.push_all([a, b, a]),
                    b"nip" => self.push(b),
                    b"tuck" => self.push_all([b, a, b]),
                    _ => self.push_all([a, b, a, b]),
                }
            }
            b"rot" => {
                let c = self.pop()?;
                let [a, b] = self.pop_two()?;
                self.push_all([b, c, a])
            }
            b"drop" => self.pop().map(|_| ()),
            b"depth" => self.push(self.stack.len() as i64),
            b"clear" | b"clearstack" => {
                self.stack.clear();
                Ok(())
            }
            _ => self.run_memory_or_output(token, name),
        }
    }

    fn run_memory_or_output(&mut self, token: &[u8], name: &[u8]) -> Result<(), Stop> {
        match name {
            b"!" | b"+!" => {
                let [value, address] = self.pop_two()?;
                self.push(address)?;
                if let Some(variable) = self.variable()? {
                    *variable = if name == b"!" { value } else { variable.wrapping_add(value) };
                }
            }
            b"@" => {
                let value = self.variable()?.map_or(0, |variable| *variable);
                self.push(value)?;
            }
            b"?" => print!("{} ", self.variable()?.map_or(0, |variable| *variable)),
            b"." => {
                let value = self.pop();
                print!(in Cyan, "{}", value.as_ref().unwrap_or(&0));
                print!(in Green, " ");
                value?;
            }
            b".s" => {
                print!("<{}> ", self.stack.len());
                set_color(Cyan);
                self.stack.iter().for_each(|value| print!("{value} "));
                set_color(Green);
            }
            b"emit" => write(&[self.pop()? as u8]),
            b"cr" => print!("\n"),
            b"space" => print!(" "),
            b"spaces" => {
                let count = self.pop()?;
                (0..count).take_while(|_| !interrupt::is_pending()).for_each(|_| print!(" "));
            }
            b"words" => {
                for word in &self.words {
                    write(&word.name);
                    print!(" ");
                }
                print!("\n");
            }
            _ => {
                print!(in Red, "forth: ?  ");
                write(token);
                print!("\n");
                set_color(Green);
                return Err(Stop);
            }
        }
        Ok(())
    }
}

fn print_text(tokens: &[Vec<u8>], start: usize) -> usize {
    for (at, token) in tokens.iter().enumerate().skip(start) {
        if let Some(last) = token.strip_suffix(b"\"") {
            write(last);
            return at;
        }
        write(token);
        print!(" ");
    }
    tokens.len()
}

fn run_script(forth: &mut Forth, name: &[u8]) {
    const MOST_BYTES: usize = 65_535;
    let Some(script) = files::read_start(name, MOST_BYTES) else {
        print!("forth: cannot read ");
        write(name);
        return print!("\n");
    };
    print!("running ");
    write(name);
    print!(":\n");
    for line in script.split(|&byte| byte == b'\n') {
        let _ = forth.run_line(line);
    }
    print!("\n");
}

fn greet() {
    print!(in Cyan, "OS-DEV Forth -- a stack language you can program in.\n");
    print!(in Grey, "  e.g.  : square dup * ;  5 square .      (prints 25)\n");
    print!("  words: + - * / mod dup drop swap over rot . .s emit cr\n");
    print!("         = < > if/else/then  begin/until  do/loop i  variable ! @\n");
    print!("  'words' lists definitions, 'bye' exits.\n\n");
    set_color(Green);
}

fn run() {
    interrupt::catch();
    let mut forth = Forth::new();
    match &*program::argument(&mut [0; 127]) {
        [] => greet(),
        name => run_script(&mut forth, name),
    }
    let mut room = [0; 1023];
    loop {
        print!(in Cyan, "ok> ");
        set_color(Green);
        let line = read_line(&mut room);
        if interrupt::take() {
            forth.stack.clear();
            print!("\n");
            continue;
        }
        match &*line.to_ascii_lowercase() {
            b"" => continue,
            b"bye" | b"quit" | b"exit" => return,
            _ => {}
        }
        let result = forth.run_line(line);
        let was_interrupted = interrupt::take();
        if was_interrupted {
            print!(in Yellow, "  ^C interrupted\n");
        } else if result.is_ok() {
            print!(in Lime, " ok\n");
        } else {
            print!("\n");
        }
        set_color(Green);
        if was_interrupted || result.is_err() {
            forth.stack.clear();
        }
    }
}

ulib::main!(run);
