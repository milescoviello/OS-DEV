use super::{File, MOST, end_all};
use crate::memory::{PAGE, tables};
use crate::{log, task};

const WRITTEN: usize = 2304;
const GROWN: usize = 6912;

fn check() -> Result<(), &'static str> {
    let file = File::new(b"self-test").ok_or("no free place")?;
    let written = [0xA5; WRITTEN];
    file.write(0, &written).ok_or("no memory to write")?;
    let place = |file: File| (file.info().start, file.frame_at(0));
    let before = place(file);
    file.resize(GROWN as u64).ok_or("it did not grow")?;
    if place(file) != before {
        return Err("it moved when it grew");
    }
    let mut read = [1; GROWN];
    if file.read(0, &mut read) != GROWN || read[..WRITTEN] != written || read[WRITTEN..].iter().any(|&byte| byte != 0) {
        return Err("it does not hold what was written and zeros after it");
    }
    let mapped = |file: File| tables::translate(tables::root(), file.address() + PAGE).is_some();
    if !mapped(file) {
        return Err("its second page is missing");
    }
    file.release();
    end_all();
    let is_there = || File::get(file.index()).is_some() || mapped(file);
    let wait = || {
        task::sleep_ms(10);
        true
    };
    if (0..100).all(|_| is_there() && wait()) {
        return Err("it is still there after its last user left");
    }
    check_that_places_come_back()
}

fn check_that_places_come_back() -> Result<(), &'static str> {
    // Each place keeps its page table for good, so the test uses few of them.
    const PLACES: usize = 64;
    for number in 0..2 * MOST {
        let file = File::new(b"self-test").ok_or("the places of ended files do not come back")?;
        file.write(0, &[1]).ok_or("no memory for a small file")?;
        file.release();
        if number % PLACES == 0 {
            end_all();
        }
    }
    Ok(())
}

pub fn test() {
    match check() {
        Ok(()) => {
            log!("[ ok ] memory files: one of {MOST} grew in place, kept what was written and gave its pages back")
        }
        Err(wrong) => log!("[FAIL] memory files: {wrong}"),
    }
}
