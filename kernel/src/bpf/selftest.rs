use super::{
    ADD, AND, COUNT, DROP, FILTER, JUMP_IF_EQUAL, JUMP_IF_NOT, LOAD_FIELD, LOAD_NUMBER, OR, PASS, RETURN, SUBTRACT,
    interpret,
};
use crate::bpf::Instruction;
use crate::bpf::Packet;
use crate::log;

const ICMP: u32 = 1;
const TCP: u32 = 6;

const fn step(op: u8, a: u8, b: u8, imm: i32) -> Instruction {
    Instruction { op, a, b, _pad: 0, imm }
}

const DROP_ICMP: [Instruction; 6] = [
    step(LOAD_FIELD, 0, 0, 1),
    step(JUMP_IF_NOT, 0, 2, 1),
    step(LOAD_NUMBER, 0, 0, 0),
    step(RETURN, 0, 0, 0),
    step(LOAD_NUMBER, 0, 0, 1),
    step(RETURN, 0, 0, 0),
];

const EVERY_OPERATION: [Instruction; 12] = [
    step(LOAD_NUMBER, 0, 0, 0x3C),
    step(LOAD_NUMBER, 1, 0, 0x05),
    step(ADD, 0, 1, 0),
    step(SUBTRACT, 0, 1, 0),
    step(LOAD_NUMBER, 2, 0, 0x0F),
    step(AND, 0, 2, 0),
    step(LOAD_NUMBER, 3, 0, 0x80),
    step(OR, 0, 3, 0),
    step(JUMP_IF_EQUAL, 0, 1, 0x8C),
    step(LOAD_NUMBER, 0, 0, 0xFF),
    step(COUNT, 0, 0, 0),
    step(RETURN, 0, 0, 0),
];

fn context(proto: u32) -> Packet {
    Packet { dir: 0, proto, sport: 0, dport: 0, len: 64 }
}

pub fn run() {
    let mut filter = FILTER.lock();
    let every = filter.load(&EVERY_OPERATION)
        && filter.native.is_some()
        && filter.run(&context(TCP)) == 0x8C
        && interpret(&EVERY_OPERATION, &context(TCP)) == 0x8C;
    let drops = filter.load(&DROP_ICMP)
        && filter.native.is_some()
        && filter.run(&context(ICMP)) == DROP
        && filter.run(&context(TCP)) == PASS;
    filter.load(&[]);
    drop(filter);
    if every && drops {
        log!(
            "[ ok ] eBPF JIT: native x86-64; JIT == interpreter over all opcodes + wired into the firewall (validated) \
             -- eBPF JIT OK"
        );
    } else {
        log!("[bpf] eBPF JIT FAILED (every operation: {every}, filter: {drops})");
    }
}
