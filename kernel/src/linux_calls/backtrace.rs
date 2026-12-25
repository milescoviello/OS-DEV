use crate::bindings::registers;
use crate::processes::Process;
use crate::{log, mappings, user};

pub fn print(registers: &registers) {
    const MOST_FRAMES: usize = 16;
    const MOST_WORDS: usize = 24;
    const STACK: u64 = 1024;
    let registers { rip, rsp, rbp, .. } = *registers;
    log!("[linux] backtrace: rip={rip:#x} rsp={rsp:#x} rbp={rbp:#x}");
    let mut frame = rbp;
    for index in 0..MOST_FRAMES {
        let mut words = [0; 2];
        if !frame.is_multiple_of(8) || !user::read_words(frame, &mut words) || words[1] == 0 {
            break;
        }
        log!("    [{index}] {:#x}", words[1]);
        if words[0] <= frame {
            break;
        }
        frame = words[0];
    }
    let Some(process) = Process::current() else { return };
    log!("[linux] what looks like code on the stack:");
    let word = |address| {
        let mut word = [0];
        user::read_words(address, &mut word).then_some((address, word[0]))
    };
    let words = (rsp..rsp.saturating_add(STACK)).step_by(8).map_while(word);
    for (address, word) in words.filter(|&(_, word)| mappings::is_code(process, word)).take(MOST_WORDS) {
        log!("    +{}: {word:#x}", address - rsp);
    }
}
