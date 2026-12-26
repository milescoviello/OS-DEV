use std::fmt::{Debug, Display};

pub struct Report {
    name: &'static str,
    pub failures: u32,
}

impl Report {
    pub fn new(name: &'static str) -> Self {
        Self { name, failures: 0 }
    }

    pub fn say(&self, what: impl Display) {
        println!("{}: {what}", self.name);
    }

    pub fn fail(&mut self, what: impl Display) {
        println!("{}: FAIL {what}", self.name);
        self.failures += 1;
    }

    pub fn check(&mut self, is_good: bool, what: impl Display) {
        if is_good { self.say(format_args!("ok   {what}")) } else { self.fail(what) }
    }

    pub fn check_eq<T: PartialEq<U> + Debug, U: Debug>(&mut self, found: T, wanted: U, what: impl Display) {
        if found == wanted {
            self.say(format_args!("ok   {what}"));
        } else {
            self.fail(format_args!("{what}: found {found:?}, wanted {wanted:?}"));
        }
    }

    pub fn finish(&self) -> i32 {
        if self.failures == 0 {
            self.say("ALL PASSED")
        } else {
            self.say(format_args!("{} FAILED", self.failures))
        }
        i32::from(self.failures != 0)
    }
}
