use alloc::vec::Vec;
use core::ffi::{c_char, c_int};

use capi::export;
use terminal::Terminal;
use terminal::editor::{Editor, Step};
use terminal::keys::without_control_mark;

use super::settings::{reads_lines, shows_keys};
use super::{Line, Window, current, own_window};
use crate::bindings::app_kill_check;
use crate::lock::with_interrupts;
use crate::{files, task};

const MOST_NAMES: usize = 32;

struct Names(Vec<Vec<u8>>);

impl Names {
    fn of_directory() -> Self {
        let mut names = Vec::new();
        // An unreadable directory has nothing to offer.
        let _ = files::list(b"", &mut |entry| {
            let mut name = Vec::new();
            let slash: &[u8] = if entry.is_directory { b"/" } else { b"" };
            if names.try_reserve(1).is_err() || name.try_reserve_exact(entry.name.len() + slash.len()).is_err() {
                return false;
            }
            name.extend_from_slice(entry.name);
            name.extend_from_slice(slash);
            names.push(name);
            names.len() < MOST_NAMES
        });
        Self(names)
    }
}

impl Window {
    /// The line is kept here and not by the task that reads it, because a task that is stopped while it waits for a key
    /// never frees what it holds.
    fn edit<T>(&self, edit: impl FnOnce(&mut Line, &mut Terminal) -> T) -> T {
        with_interrupts(|| {
            let mut line = self.line.lock();
            self.change(|terminal| edit(&mut line, terminal))
        })
    }

    fn start_line(&self, room: usize) -> Option<()> {
        self.edit(|line, terminal| {
            line.editor = Some(Editor::new(terminal, &line.history, room)?);
            Some(())
        })
    }

    fn take(&self, key: u8) -> Step {
        let step = self.edit(|line, terminal| match &mut line.editor {
            Some(editor) => editor.take(terminal, &mut line.history, key),
            None => Step::Interrupted,
        });
        if step == Step::WantsNames {
            let names = Names::of_directory();
            let mut shown = [&[][..]; MOST_NAMES];
            shown.iter_mut().zip(&names.0).for_each(|(shown, name)| *shown = name);
            self.edit(|line, terminal| {
                if let Some(editor) = &mut line.editor {
                    editor.complete(terminal, &shown[..names.0.len()]);
                }
            });
        }
        step
    }

    fn wait_for_key(&self) -> u8 {
        loop {
            // SAFETY: this task holds nothing here, so it can end in this call.
            unsafe { app_kill_check() };
            if let Some(key) = self.take_key() {
                return key;
            }
            task::block();
        }
    }

    fn read_line(&self, out: &mut [u8]) -> usize {
        if out.is_empty() || self.start_line(out.len()).is_none() {
            return 0;
        }
        while matches!(self.take(self.wait_for_key()), Step::More | Step::WantsNames) {}
        let editor = with_interrupts(|| self.line.lock().editor.take());
        let text = editor.as_ref().map_or(&[][..], Editor::text);
        out[..text.len()].copy_from_slice(text);
        text.len()
    }

    fn read_keys(&self, out: &mut [u8]) -> usize {
        let mut len = 0;
        while len < out.len() {
            let key = match len {
                0 => Some(self.wait_for_key()),
                _ => self.take_key(),
            };
            let Some(key) = key else { break };
            if let Some(key) = without_control_mark(key) {
                out[len] = key;
                len += 1;
                if shows_keys() {
                    self.write(current(), &[key]);
                }
            }
        }
        len
    }
}

export! {
    fn app_sys_pollkey() -> c_int {
        // SAFETY: this task holds nothing here, so it can end in this call.
        unsafe { app_kill_check() };
        own_window().and_then(Window::take_key).map_or(-1, c_int::from)
    }
}

export! {
    unsafe fn app_sys_read(out: *mut c_char, size: u32) -> c_int {
        let Some(window) = own_window() else { return 0 };
        let out = core::slice::from_raw_parts_mut(out.cast(), size as usize);
        let len = if reads_lines() { window.read_line(out) } else { window.read_keys(out) };
        len as c_int
    }
    unsafe fn app_sys_history(out: *mut c_char, size: c_int) -> c_int {
        let Some(window) = own_window() else { return 0 };
        crate::text::print_to(out, size, |out| {
            use core::fmt::Write;
            let line = window.line.lock();
            for (number, line) in line.history.lines().enumerate() {
                write!(out, "  {}  ", number + 1)?;
                line.iter().try_for_each(|&byte| out.write_char(char::from(byte)))?;
                out.write_str("\n")?;
            }
            Ok(())
        })
    }
}
