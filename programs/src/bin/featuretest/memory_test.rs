use core::sync::atomic::Ordering::Release;

use ulib::memory::{
    COLD, EXECUTE, FORGET, JOIN_PAGES, Mapping, PAGE_OUT, READ, WRITE, supply, wait_on, wake, wanted_address,
};
use ulib::process::{Fork, fork, wait_for};
use ulib::system::*;
use ulib::{files, program};

use super::proc_test::number_after;
use super::process_test::in_child;
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("mseal: sealed memory cannot change", sealed_memory_stays),
    ("mmap: a private view of a file", file_view_is_private),
    ("userfaultfd: another process supplies a page", page_comes_from_another_process),
    ("mmap: memory keeps its content", memory_keeps_content),
    ("madvise: forgotten pages are empty", forgotten_pages_are_empty),
    ("madvise: pages go out and come back", pages_come_back),
    ("mincore: only used pages are present", used_pages_are_present),
    ("mlock: locked pages stay, up to a limit", locked_pages_stay),
    ("getrusage: page faults are counted", faults_are_counted),
    ("process memory: read by a child", child_reads_parent),
    ("process memory: written by the parent", parent_writes_child),
    ("process_madvise: advice for another process", advice_for_another_process),
    ("pagemap: it lists new pages", pagemap_lists_pages),
    ("huge pages: small ones become a large one", pages_become_huge),
    ("huge pages: one page fault for 2 MiB", huge_page_has_one_fault),
    ("mremap: memory grows here or elsewhere", memory_grows),
    ("mlockall: old and new memory stays", all_memory_stays),
    ("swap: pages come back from it", pages_come_back_from_swap),
    ("swap: a child gets the pages in it, and gives them back", swap_is_inherited),
    ("shared memory: names and their limit", shared_memory_has_names),
    ("shared view of a file: changes reach it", changes_reach_file),
    ("ring buffer: the end continues at the start", ring_continues),
];

const PAGE: usize = 4096;

fn pattern(index: usize) -> u8 {
    (index * 29 + 3) as u8
}

fn fill(memory: &mut Mapping) {
    memory.bytes_mut().iter_mut().enumerate().for_each(|(index, byte)| *byte = pattern(index));
}

fn is_filled(memory: &Mapping) -> bool {
    memory.bytes().iter().enumerate().all(|(index, &byte)| byte == pattern(index))
}

fn present(memory: &Mapping) -> usize {
    memory.present_pages().into_iter().filter(|&is_present| is_present).count()
}

fn memory_keeps_content() -> Outcome {
    let mut memory = expect(Mapping::new(16 * PAGE), "memory")?;
    fill(&mut memory);
    check(is_filled(&memory), "it has other content")?;
    check(memory.unmap().is_ok(), "it cannot be given back")
}

fn forgotten_pages_are_empty() -> Outcome {
    let mut memory = expect(Mapping::new(64 * PAGE), "memory")?;
    fill(&mut memory);
    check(memory.advise(FORGET).is_some_and(|count| count > 0), "no page was dropped")?;
    check(memory.bytes().iter().all(|&byte| byte == 0), "old content is left")
}

fn pages_come_back() -> Outcome {
    const PAGES: usize = 32;
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    fill(&mut memory);
    check(present(&memory) == PAGES, "pages are missing at first")?;
    check(memory.advise(PAGE_OUT) == Some(PAGES as u64), "not every page went out")?;
    check(present(&memory) == 0, "pages are still there")?;
    check(is_filled(&memory), "they came back with other content")
}

fn used_pages_are_present() -> Outcome {
    const PAGES: usize = 16;
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    check(present(&memory) == 0, "unused pages are present")?;
    memory.bytes_mut().chunks_mut(2 * PAGE).for_each(|pages| pages[0] = 1);
    let is_every_other =
        memory.present_pages().iter().enumerate().all(|(page, &is_present)| is_present == (page % 2 == 0));
    check(is_every_other, "other pages are present")?;
    memory.advise(FORGET);
    check(present(&memory) == 0, "forgotten pages are present")
}

fn locked_pages_stay() -> Outcome {
    const PAGES: usize = 8;
    let mut locked = expect(Mapping::new(PAGES * PAGE), "memory")?;
    let mut other = expect(Mapping::new(PAGES * PAGE), "memory")?;
    check(locked.lock(), "it cannot be locked")?;
    for memory in [&mut locked, &mut other] {
        fill(memory);
        memory.advise(FORGET);
    }
    check(present(&locked) == PAGES && present(&other) == 0, "the wrong pages were dropped")?;
    set_limit(RLIMIT_MEMLOCK, &rlimit { rlim_cur: PAGE as u64, rlim_max: PAGE as u64 });
    let can_lock = || Mapping::new(PAGE).is_some_and(|memory| memory.lock());
    check(!can_lock(), "the limit does not hold")
}

fn faults_are_counted() -> Outcome {
    const PAGES: usize = 100;
    let faults = || {
        let mut now = rusage::empty();
        usage(0, &mut now);
        now.ru_minflt
    };
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    let before = faults();
    fill(&mut memory);
    check(faults() - before >= PAGES as i64, "too few are counted")
}

fn child_reads_parent() -> Outcome {
    let mut memory = expect(Mapping::new(PAGE), "memory")?;
    fill(&mut memory);
    let parent = expect(process_id(), "own number")? as u32;
    let code = in_child(|| {
        let mut copy = [0; 64];
        memory.bytes_mut().fill(0);
        let len = read_process(parent, memory.start(), &mut copy);
        let is_same = copy.iter().enumerate().all(|(index, &byte)| byte == pattern(index));
        (len != Some(64) || !is_same).into()
    })?;
    check(code == 0, "the child read something else")
}

fn parent_writes_child() -> Outcome {
    let mut memory = expect(Mapping::new(PAGE), "memory")?;
    let ready = expect(Mapping::shared(b"written", PAGE), "shared memory")?;
    remove_shared_memory(Name(b"written"));
    memory.bytes_mut()[0] = 1;
    match expect(fork(), "child")? {
        Fork::Child => {
            wait_on(ready.word(), 0, 5000);
            program::exit((!memory.bytes().starts_with(b"from the parent")).into())
        }
        Fork::Parent { child } => {
            let len = write_process(child, memory.start(), b"from the parent");
            ready.word().store(1, Release);
            wake(ready.word(), 1);
            check(len == Some(15), "it cannot be written")?;
            check(wait_for(child) == Some(0), "the child sees something else")?;
            check(memory.bytes()[0] == 1, "the parent's copy changed")
        }
    }
}

fn advice_for_another_process() -> Outcome {
    const PAGES: usize = 8;
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    fill(&mut memory);
    let parent = expect(process_id(), "own number")? as u32;
    let code = in_child(|| {
        let advise = |process| advise_process(process, memory.start(), PAGES * PAGE, COLD);
        let pages = open_process(parent).and_then(|process| advise(process as i32));
        (pages != Some(PAGES as u64) || advise(2).is_some()).into()
    })?;
    check(code == 0, "the kernel advised other pages, or took a wrong descriptor")
}

fn count_in_file(name: &str, wanted: &[u8]) -> usize {
    const MOST_BYTES: usize = 256 << 10;
    let text = files::read_start(name, MOST_BYTES).unwrap_or_default();
    text.windows(wanted.len()).filter(|part| *part == wanted).count()
}

fn pagemap_lists_pages() -> Outcome {
    const PAGES: usize = 8;
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    let before = count_in_file("/proc/self/pagemap", b"pfn=");
    fill(&mut memory);
    check(count_in_file("/proc/self/pagemap", b"pfn=") >= before + PAGES, "they are not in the list")
}

fn pages_become_huge() -> Outcome {
    const PAGES: usize = 512;
    let mut memory = expect(Mapping::new(PAGES * PAGE), "memory")?;
    fill(&mut memory);
    check(memory.advise(JOIN_PAGES) == Some(PAGES as u64), "not every page was joined")?;
    check(is_filled(&memory), "the content changed")?;
    check(count_in_file("/proc/self/maps", b"mmap-huge") > 0, "the list does not call it huge")
}

fn sealed_memory_stays() -> Outcome {
    const RETURN_42: [u8; 6] = [0xB8, 42, 0, 0, 0, 0xC3];
    let mut code = expect(Mapping::new(PAGE), "memory")?;
    code.bytes_mut()[..RETURN_42.len()].copy_from_slice(&RETURN_42);
    check(code.protect(READ | EXECUTE), "the memory did not become executable")?;
    // SAFETY: a function that returns 42 is there.
    let function: extern "C" fn() -> i32 = unsafe { core::mem::transmute(code.start()) };
    check(function() == 42, "the code did not run")?;
    check(code.seal(), "it could not be sealed")?;
    check(!code.protect(READ | WRITE), "sealed memory became writable")?;
    check(code.unmap().is_err(), "sealed memory was unmapped")?;
    check(function() == 42, "the sealed code changed")?;
    let other = expect(Mapping::new(PAGE), "memory")?;
    check(other.protect(READ | WRITE) && other.unmap().is_ok(), "the seal holds for other memory, too")
}

fn file_view_is_private() -> Outcome {
    const FILE: &str = "/tmp/view.txt";
    check(files::write(FILE, b"first line\nsecond line\n"), "the file could not be written")?;
    let mut view = expect(Mapping::of_file(FILE.as_bytes(), PAGE, false), "view")?;
    check(view.bytes().starts_with(b"first line\nsecond line\n"), "the view shows something else")?;
    view.bytes_mut()[0] = b'#';
    check(view.bytes()[0] == b'#', "the view does not keep a change")?;
    check(files::read_start(FILE, 64).is_some_and(|text| text[0] == b'f'), "the change went to the file")
}

fn page_comes_from_another_process() -> Outcome {
    const TEXT: &[u8] = b"made when it was read";
    let region = expect(Mapping::new(PAGE), "memory")?;
    check(region.wait_for_supplier(), "it could not be registered")?;
    match expect(fork(), "child")? {
        Fork::Child => {
            let is_supplied = wanted_address().is_some_and(|address| supply(address, TEXT));
            program::exit((!is_supplied).into())
        }
        Fork::Parent { child } => {
            check(region.bytes().starts_with(TEXT), "the page has other content")?;
            check(wait_for(child) == Some(0), "the supplier failed")
        }
    }
}

fn huge_page_has_one_fault() -> Outcome {
    const LEN: usize = 2 << 20;
    let faults = || {
        let mut now = rusage::empty();
        usage(RUSAGE_SELF as i32, &mut now).map(|_| now.ru_minflt)
    };
    let mut memory = expect(Mapping::huge(LEN), "memory")?;
    check(memory.start().is_multiple_of(LEN as u64), "it is not aligned")?;
    let before = expect(faults(), "count")?;
    fill(&mut memory);
    check(faults().is_some_and(|now| now - before <= 2), "it has many page faults")?;
    check(is_filled(&memory), "it has other content")
}

fn memory_grows() -> Outcome {
    const LEN: usize = 4 * PAGE;
    let grow = |flags| {
        let mut memory = expect(Mapping::new(PAGE), "memory")?;
        fill(&mut memory);
        let start = memory.start();
        let mut memory = memory.resize(LEN, flags).map_err(|_| "it does not grow")?;
        memory.bytes_mut()[3 * PAGE] = 1;
        let is_kept = memory.bytes()[..PAGE].iter().enumerate().all(|(index, &byte)| byte == pattern(index));
        check(is_kept, "it lost its content").map(|()| memory.start() == start)
    };
    let below = expect(Mapping::new(PAGE), "memory")?;
    check(grow(0)?, "it moved, although it must not")?;
    check(below.resize(LEN, 0).is_err(), "it grew into other memory")?;
    grow(MREMAP_MAYMOVE).map(|_| ())
}

fn all_memory_stays() -> Outcome {
    const PAGES: usize = 8;
    let forget = |memory: &Mapping| {
        memory.advise(FORGET);
        present(memory)
    };
    let mut old = expect(Mapping::new(PAGES * PAGE), "memory")?;
    fill(&mut old);
    lock_all_memory(MCL_CURRENT | MCL_FUTURE);
    let mut new = expect(Mapping::new(PAGES * PAGE), "memory")?;
    fill(&mut new);
    check([&old, &new].map(forget) == [PAGES; 2], "locked pages are gone")?;
    unlock_all_memory();
    check([&old, &new].map(forget) == [0; 2], "pages stay without a lock")
}

fn pages_come_back_from_swap() -> Outcome {
    let mut memory = expect(Mapping::new(64 * PAGE), "memory")?;
    fill(&mut memory);
    check(memory.swap_out().is_some(), "they cannot go")?;
    check(files::read_start("/proc/swaps", 4096).is_some_and(|list| !list.is_empty()), "there is no list")?;
    check(is_filled(&memory), "they have other content")
}

fn swap_is_inherited() -> Outcome {
    let pages_in_swap = || number_after("/proc/swaps", "Resident:");
    let before = pages_in_swap();
    {
        let mut memory = expect(Mapping::new(64 * PAGE), "memory")?;
        fill(&mut memory);
        check(memory.swap_out().is_some(), "they cannot go")?;
        let own = pages_in_swap();
        check(own > before, "no page went")?;
        check(in_child(|| i32::from(!is_filled(&memory)))? == 0, "the child has other content")?;
        check(in_child(|| 0)? == 0, "a child that uses none of them fails")?;
        check(pages_in_swap() == own, "the children left pages")?;
        check(is_filled(&memory), "the parent has other content")?;
    }
    check(pages_in_swap() == before, "pages stayed")
}

fn shared_memory_has_names() -> Outcome {
    const MOST: usize = 8;
    let names: [[u8; 2]; MOST] = core::array::from_fn(|index| [b'X', b'0' + index as u8]);
    let open = |name| Mapping::shared(name, PAGE);
    let remove = |name| remove_shared_memory(Name(name)).is_some();
    let (mut one, other) = (expect(open(b"demo"), "memory")?, expect(open(b"demo"), "memory")?);
    one.bytes_mut()[..4].copy_from_slice(b"SHM!");
    check(one.start() != other.start() && other.bytes().starts_with(b"SHM!"), "both views differ")?;
    check(remove(b"demo") && one.bytes().starts_with(b"SHM!"), "it went with its name")?;
    check(open(b"demo").is_some_and(|new| new.bytes()[0] == 0), "a new one has old content")?;
    check(remove(b"demo") && !remove(b"nobody made this"), "another number of names")?;
    check(names.iter().all(|name| open(name).is_some()) && open(b"X9").is_none(), "there is room for another number")?;
    let are_removed = names.iter().all(|name| remove(name));
    check(are_removed && open(b"X9").is_some() && remove(b"X9"), "removed ones make no room")
}

fn changes_reach_file() -> Outcome {
    const FILE: &str = "/tmp/shared.txt";
    files::write(FILE, b"0123");
    let is_now = |content: &[u8]| files::read_start(FILE, 8).as_deref() == Some(content);
    let mut view = expect(Mapping::of_file(FILE.as_bytes(), PAGE, true), "view")?;
    view.bytes_mut()[0] = b'A';
    check(view.save() && is_now(b"A123"), "msync does not save it")?;
    view.bytes_mut()[1] = b'B';
    check(view.unmap().is_ok() && is_now(b"AB23"), "the end of the view does not save it")
}

fn ring_continues() -> Outcome {
    let mut ring = expect(Mapping::mirrored(PAGE), "ring")?;
    ring.bytes_mut()[PAGE - 3..PAGE + 2].copy_from_slice(b"MAGIC");
    check(ring.bytes().starts_with(b"IC") && ring.bytes()[..PAGE].ends_with(b"MAG"), "it does not")
}
