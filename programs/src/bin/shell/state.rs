use alloc::vec::Vec;

use shell::expand::Variables;
use shell::quote::unmarked;
use ulib::Color::{self, *};
use ulib::{console, files, process, set_color};

#[derive(Default)]
pub struct Named(pub Vec<(Vec<u8>, Vec<u8>)>);

impl Named {
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.0.iter().find(|(own, _)| own == name).map(|(_, value)| &value[..])
    }

    pub fn set(&mut self, name: &[u8], value: &[u8]) {
        if name.is_empty() {
            return;
        }
        match self.0.iter_mut().find(|(own, _)| own == name) {
            Some(known) => known.1 = value.to_vec(),
            None => self.0.push((name.to_vec(), value.to_vec())),
        }
    }

    pub fn remove(&mut self, name: &[u8]) {
        if let Some(index) = self.0.iter().position(|(own, _)| own == name) {
            self.0.swap_remove(index);
        }
    }
}

pub struct Input {
    pub text: Vec<u8>,
    pub index: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoopEnd {
    Break,
    Continue,
}

#[derive(Default)]
pub struct Shell {
    pub variables: Named,
    pub aliases: Named,
    pub functions: Named,
    pub hidden_variables: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    pub function_depth: usize,
    pub loop_depth: usize,
    pub source_depth: usize,
    pub substitution_depth: usize,
    pub condition_depth: usize,
    pub loop_end: Option<LoopEnd>,
    pub is_returning: bool,
    pub shows_commands: bool,
    pub stops_on_failure: bool,
    pub has_failed: bool,
    pub status: i32,
    pub directory: Vec<u8>,
    pub previous_directory: Vec<u8>,
    pub loop_input: Option<Input>,
    pub captured: Vec<Vec<u8>>,
    pub dice: Dice,
}

impl Variables for Shell {
    fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.variables.get(name)
    }

    fn set(&mut self, name: &[u8], value: &[u8]) {
        self.variables.set(name, value);
    }

    fn last_status(&self) -> u32 {
        self.status.max(0).cast_unsigned()
    }
}

pub struct Dice {
    bytes: [u8; 256],
    used: usize,
}

impl Default for Dice {
    fn default() -> Self {
        Self { bytes: [0; 256], used: 256 }
    }
}

impl Dice {
    pub fn next(&mut self) -> u32 {
        if self.used == self.bytes.len() {
            process::fill_with_random(&mut self.bytes);
            self.used = 0;
        }
        self.used += 4;
        self.bytes[self.used - 4..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
    }
}

pub fn bytes(part: &(impl AsRef<[u8]> + ?Sized)) -> &[u8] {
    part.as_ref()
}

macro_rules! say {
    ($shell:expr, $($part:expr),+ $(,)?) => {{
        $($shell.write($crate::state::bytes(&$part));)+
    }};
}
pub(crate) use say;

impl Shell {
    pub fn write(&mut self, bytes: &[u8]) {
        match self.captured.last_mut() {
            Some(captured) => captured.extend_from_slice(bytes),
            None => console::write(bytes),
        }
    }

    pub fn is_captured(&self) -> bool {
        !self.captured.is_empty()
    }

    pub fn color(&self, color: Color) {
        if !self.is_captured() {
            set_color(color);
        }
    }

    pub fn write_in(&mut self, color: Color, bytes: impl AsRef<[u8]>) {
        self.color(color);
        self.write(bytes.as_ref());
        self.color(Green);
    }

    pub fn error(&mut self, text: &str) {
        self.write_in(Red, text);
    }

    pub fn no_file(&mut self, command: &str, name: &[u8]) {
        self.error(command);
        self.error(": no such file: ");
        say!(self, name, "\n");
    }

    pub fn capture(&mut self, run: impl FnOnce(&mut Self)) -> Vec<u8> {
        self.captured.push(Vec::new());
        run(self);
        self.captured.pop().unwrap_or_default()
    }

    pub fn content(name: &[u8]) -> Option<Vec<u8>> {
        const LARGEST: usize = (32 << 20) - 1;
        files::read_start(unmarked(name), LARGEST).filter(|text| text.len() < LARGEST)
    }

    pub fn read(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let text = Self::content(name);
        if text.is_none() {
            self.status = 1;
        }
        text
    }

    pub fn read_or_complain(&mut self, command: &str, name: &[u8]) -> Option<Vec<u8>> {
        let text = self.read(name);
        if text.is_none() {
            self.no_file(command, &unmarked(name));
        }
        text
    }

    pub fn number_of(&self, name: &[u8]) -> i64 {
        self.variables.get(name).map_or(0, shell::arithmetic::number)
    }
}
