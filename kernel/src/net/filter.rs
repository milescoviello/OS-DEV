use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use net::filter::{Direction, Filter, Packet};

use crate::bindings::bpf_ctx;
use crate::bpf;
use crate::lock::Lock;

static FILTER: Lock<Filter> = Lock::new(Filter::new());
static HAS_RULES: AtomicBool = AtomicBool::new(false);

pub fn allows(direction: Direction, frame: &[u8]) -> bool {
    let has_program = bpf::has_filter();
    if !has_program && !HAS_RULES.load(Relaxed) {
        return true;
    }
    let Some(packet) = Packet::of(frame) else { return true };
    if has_program {
        return bpf::filter(&bpf_ctx {
            dir: u32::from(direction == Direction::Out),
            proto: packet.protocol.into(),
            sport: packet.from_port.into(),
            dport: packet.to_port.into(),
            len: frame.len() as u32,
        });
    }
    FILTER.lock().allows(direction, &packet)
}

pub fn control(line: &[u8]) {
    let mut filter = FILTER.lock();
    filter.control(line);
    HAS_RULES.store(!filter.is_empty(), Relaxed);
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    FILTER.lock().print(out)
}
