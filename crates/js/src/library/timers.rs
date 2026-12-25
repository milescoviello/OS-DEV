use crate::library::first_two;
use crate::machine::{Machine, Timer};
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, number};

const MAX_TIMERS: usize = 256;

impl<H: Host> Machine<H> {
    pub fn schedule(&mut self, callback: Value, delay: i64) -> Result<i32, Stop> {
        if !self.heap.is_callable(callback) || self.timers.len() >= MAX_TIMERS {
            return Ok(0);
        }
        self.last_timer = self.last_timer.wrapping_add(1);
        push(&mut self.timers, Timer { callback: Some(callback), delay, id: self.last_timer })?;
        Ok(self.last_timer)
    }

    pub fn set_timer(&mut self, arguments: &[Value]) -> Eval {
        let (callback, delay) = first_two(arguments);
        let delay = delay.as_number().map_or(0, number::to_long).max(0);
        self.schedule(callback, delay).map(Value::from)
    }

    pub fn clear_timer(&mut self, arguments: &[Value]) -> Eval {
        if let Some(&Value::Number(id)) = arguments.first() {
            for timer in self.timers.iter_mut().filter(|timer| timer.id == number::to_int(id)) {
                timer.callback = None;
            }
        }
        Ok(Value::Undefined)
    }

    pub fn run_timers(&mut self) -> Result<(), Stop> {
        while let Some(timer) =
            self.timers.iter_mut().filter(|timer| timer.callback.is_some()).min_by_key(|timer| timer.delay)
        {
            if let Some(callback) = timer.callback.take() {
                self.call(callback, Value::Undefined, &[])?;
            }
        }
        Ok(())
    }
}
