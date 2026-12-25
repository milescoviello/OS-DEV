use crate::bindings::SYS_beep;
use crate::calls::ask;

/// The program waits until the tone is over.
pub fn beep(hertz: u32, ms: u32) {
    ask(SYS_beep, [hertz.into(), ms.into()]);
}
