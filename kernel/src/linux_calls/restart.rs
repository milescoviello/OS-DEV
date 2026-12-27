use super::errors::*;
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::acpi;
use crate::descriptors::programs::path_of;
use crate::lock::TaskLock;
use crate::log;
use crate::processes::capabilities::Capability::Restart;
use crate::start::next::{self, Prepared, Refused};

static NEXT: TaskLock<Option<Prepared>> = TaskLock::new(None);

fn load(a: &Arguments) -> Result<(), Errno> {
    const FORGET: u64 = 1;
    const WITHOUT_FILES: u64 = 4;
    const LONGEST_LINE: usize = 4096;
    if a.flag(4, FORGET) {
        *NEXT.lock() = None;
        return Ok(());
    }
    let len = a.len(2);
    if !a.flag(4, WITHOUT_FILES) || len > LONGEST_LINE {
        return Err(EINVAL);
    }
    let path = path_of(a.int(0)).ok_or(EBADF)?;
    let line = a.input(3, len)?;
    let line = line.split(|&byte| byte == 0).next().unwrap_or_default();
    drop(NEXT.lock().take());
    let next = next::prepare(path.bytes(), line).map_err(|refused| match refused {
        Refused::File => EIO,
        Refused::NotAKernel => ENOEXEC,
        Refused::Memory => ENOMEM,
    })?;
    *NEXT.lock() = Some(next);
    Ok(())
}

fn restart(a: &Arguments) -> Result<(), Errno> {
    const MAGIC: [u32; 2] = [0xFEE1_DEAD, 0x2812_1969];
    const RESTART: u32 = 0x0123_4567;
    const POWER_OFF: u32 = 0x4321_FEDC;
    const HALT: u32 = 0xCDEF_0123;
    const START_NEXT: u32 = 0x4558_4543;
    if [a.word(0) as u32, a.word(1) as u32] != MAGIC {
        return Err(EINVAL);
    }
    match a.word(2) as u32 {
        RESTART => acpi::restart(),
        POWER_OFF | HALT => acpi::power_off(),
        START_NEXT => {
            let next = NEXT.lock().take().ok_or(EINVAL)?;
            log!("[next] refused: {:?}", next::start(&next));
            Err(ENOMEM)
        }
        _ => Err(EINVAL),
    }
}

calls! {
    reboot 169 |a| => { check_can(a.process()?, Restart)?; restart(a)? };
    kexec_file_load 320 |a| => { check_can(a.process()?, Restart)?; load(a)? };
}
