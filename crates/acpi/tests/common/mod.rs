use acpi::{Host, Space};

pub struct Nothing;

impl Host for Nothing {
    fn read(&mut self, _: Space, _: u64, _: usize) -> Option<u64> {
        None
    }

    fn write(&mut self, _: Space, _: u64, _: usize, _: u64) -> Option<()> {
        None
    }

    fn wait_us(&mut self, _: u64) {}

    fn now_in_100_ns(&mut self) -> u64 {
        0
    }

    fn notify(&mut self, _: &str, _: u64) {}
}
