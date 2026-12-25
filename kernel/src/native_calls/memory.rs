use super::{Arguments, calls};
use crate::mappings::{self, programs as own};
use crate::memory::{PAGE, space};
use crate::processes::memory_use;
use crate::{futex, user};

fn report_residency(a: &Arguments) -> Option<()> {
    let pages = Some(a.word(1).div_ceil(PAGE)).filter(|&pages| pages > 0)?;
    user::is_range_ready(a.word(2), pages).then_some(())?;
    own::report_residency(a.process?, a.word(0), a.word(1), a.word(2))
}

/// Nothing is mapped at 0, so that is what these answer when they fail.
fn or_zero(address: Option<u64>) -> u64 {
    address.unwrap_or(0)
}

pub fn resident_bytes(a: &Arguments) -> u64 {
    a.process.map_or(0, |process| space::working_set(process.root()).resident * PAGE)
}

calls! {
    SYS_sbrk STDIO |a| => own::app_sbrk(a.signed(0));
    SYS_mmap VM |a| => own::app_mmap(a.word(0));
    SYS_mmap_huge VM |a| => own::mmap_huge(a.word(0));
    SYS_mmap_file VM |a| => or_zero(a.path(0).and_then(|path| own::map_file(a.process?, path.bytes(), a.word(1), a.int(2) != 0)));
    SYS_shm_open VM |a| => or_zero(a.text(0).and_then(|name| mappings::map_named(a.process?, &name, a.word(1))));
    SYS_ringbuf NOTHING |a| => own::ringbuf(a.word(0));
    SYS_munmap VM |a| => own::app_munmap(a.word(0), a.word(1));
    SYS_mremap VM |a| => own::app_mremap(a.word(0), a.word(1), a.word(2), a.int(3));
    SYS_mprotect NOTHING |a| => own::app_mprotect(a.word(0), a.word(1), a.int(2));
    SYS_mseal VM |a| => own::mseal(a.word(0), a.word(1));
    SYS_msync VM |a| => own::app_msync(a.word(0), a.word(1));
    SYS_madvise VM |a| => own::app_madvise(a.word(0), a.word(1), a.int(2));
    SYS_process_madvise PROC |a| => own::process_madvise(a.int(0), a.word(1), a.word(2), a.int(3));
    SYS_mincore VM |a| => report_residency(a)?;
    SYS_mlock VM |a| => own::mlock(a.word(0), a.word(1));
    SYS_munlock VM |a| => own::munlock(a.word(0), a.word(1));
    SYS_mlockall VM |a| => own::mlockall(a.int(0));
    SYS_munlockall VM |_a| => own::munlockall();
    SYS_swapout VM waits |a| => own::swap_out(a.word(0), a.word(1));
    SYS_aslr STDIO |a| => own::aslr_base(a.int(0));
    SYS_uffd_register VM |a| => own::uffd_register(a.word(0), a.word(1));
    SYS_uffd_read VM waits |_a| => own::uffd_read();
    SYS_uffd_copy VM |a| => mappings::supply(a.word(0), a.input(1, a.len(2))?)?;
    SYS_futex VM |a| => futex::app_futex(a.word(0), a.int(1), a.int(2), a.signed(3));
    SYS_oom STDIO |a| => memory_use::oom(a.int(0), a.int(1));
}
