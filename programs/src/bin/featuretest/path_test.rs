use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ulib::system::*;
use ulib::{files, sleep_ms};

use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("access: files that are there and others", access_finds_files),
    ("truncate: shorter and longer", files_change_length),
    ("seek: data and the hole at the end", data_and_hole_are_found),
    ("times of a file: by path, file and directory", times_can_be_set),
    ("symbolic links: where they lead", links_have_targets),
    ("hard links: this file system has none", hard_links_are_refused),
    ("paths from a directory", paths_start_at_directory),
    ("file system: its size", file_system_has_size),
    ("current directory", directory_changes),
    ("inotify: which file changed", changes_are_reported),
    ("inotify: a copy of the list still works", copied_list_works),
    ("file: read, seek, append", file_moves_on),
    ("FIFO: two processes", fifo_connects),
];

fn directory(name: &[u8]) -> Result<i32, String> {
    Ok(expect(open(Name(name), O_RDONLY), "directory")? as i32)
}

fn access_finds_files() -> Outcome {
    const THERE: &[u8] = b"/MOTD.TXT";
    const MISSING: &[u8] = b"/NOPE.XYZ";
    let is_there = |path, rights| can_use(Name(path), rights).is_some();
    check(is_there(THERE, F_OK) && is_there(THERE, R_OK) && is_there(b"/", X_OK), "a file is missing")?;
    check(!is_there(MISSING, F_OK), "a missing file is there")?;
    let root = directory(b"/")?;
    for (from, start) in [(AT_FDCWD, 0), (root, 1)] {
        let is_there = |path: &[u8], rights| can_use_at(from, Name(&path[start..]), rights, 0).is_some();
        check(is_there(THERE, R_OK) && !is_there(MISSING, F_OK), "the call with a directory differs")?;
    }
    Ok(())
}

fn files_change_length() -> Outcome {
    const FILE: &str = "/tmp/T.TXT";
    let content = || files::read_start(FILE, 32);
    files::write(FILE, b"hello world");
    let set = |len| set_len_of(Name(FILE.as_bytes()), len).is_some();
    check(set(5) && content().as_deref() == Some(b"hello"), "it is not shorter")?;
    check(set(8) && content().as_deref() == Some(b"hello\0\0\0"), "it is not longer")?;
    let file = directory(FILE.as_bytes())?;
    check(set_len(file, 3).is_some() && content().as_deref() == Some(b"hel"), "an open file is not shorter")
}

fn data_and_hole_are_found() -> Outcome {
    const FILE: &[u8] = b"/tmp/SK.TXT";
    const LEN: i64 = 200;
    files::write(FILE, b"0123456789");
    set_len_of(Name(FILE), LEN);
    let file = directory(FILE)?;
    let find = |from, what| seek(file, from, what).map(u64::cast_signed);
    check(find(0, SEEK_DATA) == Some(0) && find(150, SEEK_DATA) == Some(150), "the data is elsewhere")?;
    check(find(0, SEEK_HOLE) == Some(LEN), "the hole is not at the end")?;
    check(find(LEN, SEEK_DATA).is_none() && find(LEN, SEEK_HOLE).is_none(), "there is something behind the end")
}

fn times_can_be_set() -> Outcome {
    const FILE: Name = Name(b"/tmp/UT.TXT");
    const KEEP: i64 = UTIME_OMIT as i64;
    files::write("/tmp/UT.TXT", b"hi");
    let changed = || {
        let mut now = statx::empty();
        about(FILE, &mut now).map(|_| now.stx_mtime.cast_signed())
    };
    check(set_times(FILE, KEEP, 0x4000_0000).is_some() && changed() == Some(0x4000_0000), "not by path")?;
    set_times(FILE, KEEP, UTIME_NOW as i64);
    check(changed().is_some_and(|time| time > 0x4000_0000), "it is not now")?;
    set_times_of(directory(FILE.0)?, KEEP, 0x5000_0000);
    check(changed() == Some(0x5000_0000), "not by file")?;
    set_times_at(AT_FDCWD, FILE, KEEP, 0x6000_0000);
    check(changed() == Some(0x6000_0000), "not by full path")?;
    set_times_at(directory(b"/tmp")?, Name(b"UT.TXT"), KEEP, 0x7000_0000);
    check(changed() == Some(0x7000_0000), "not by directory and name")
}

fn links_have_targets() -> Outcome {
    const TARGET: &[u8] = b"/tmp/RL_TARGET.TXT";
    let target = |read: &dyn Fn(&mut [u8]) -> Option<u64>| {
        let mut room = [0; 64];
        read(&mut room).map(|len| room[..len as usize].to_vec())
    };
    let start = directory(b"/tmp")?;
    for name in [b"/tmp/RL1.LNK", b"/tmp/RL2.LNK", b"/tmp/RL3.LNK"] {
        delete(Name(name));
    }
    check(link(Name(b"/tmp/RL1.LNK"), Name(TARGET)).is_some(), "no link by path")?;
    check(link_at(Name(TARGET), AT_FDCWD, Name(b"/tmp/RL2.LNK")).is_some(), "no link by full path")?;
    check(link_at(Name(TARGET), start, Name(b"RL3.LNK")).is_some(), "no link by directory and name")?;
    let targets = [
        target(&|room| link_target(Name(b"/tmp/RL1.LNK"), room)),
        target(&|room| link_target_at(AT_FDCWD, Name(b"/tmp/RL2.LNK"), room)),
        target(&|room| link_target_at(start, Name(b"RL3.LNK"), room)),
    ];
    check(targets.iter().all(|target| target.as_deref() == Some(TARGET)), "one leads elsewhere")?;
    check(target(&|room| link_target(Name(b"/tmp"), room)).is_none(), "a directory leads somewhere")
}

fn hard_links_are_refused() -> Outcome {
    files::write("/tmp/LA.TXT", b"x");
    let start = directory(b"/tmp")?;
    let by_path = second_name_at(AT_FDCWD, Name(b"/tmp/LA.TXT"), AT_FDCWD, Name(b"/tmp/LA1.TXT"));
    let by_directory = second_name_at(start, Name(b"LA.TXT"), start, Name(b"LA2.TXT"));
    check(by_path.is_none() && by_directory.is_none(), "one was made")
}

fn paths_start_at_directory() -> Outcome {
    const FULL: Name = Name(b"/tmp/AT.TXT");
    const SHORT: Name = Name(b"AT.TXT");
    let is_there = || about_at(AT_FDCWD, FULL, &mut statx::empty(), 0).is_some();
    let start = directory(b"/tmp")?;
    for (from, name) in [(AT_FDCWD, FULL), (start, SHORT)] {
        let file = expect(open_at(from, name, O_CREAT | O_WRONLY), "new file")? as i32;
        write(file, b"at");
        close(file);
        check(is_there(), "the file was made elsewhere")?;
        let rights = set_rights_at(from, name, 0o600).or(set_owner_at(from, name, 7, 8));
        check(rights.is_none(), "it has an owner and rights, which this file system cannot store")?;
        check(delete_at(AT_FDCWD, FULL, 0).is_some() && !is_there(), "it cannot be removed")?;
    }
    Ok(())
}

fn file_system_has_size() -> Outcome {
    let mut size = statvfs::empty();
    check(about_file_system(Name(b"/"), &mut size).is_some(), "no answer")?;
    check(size.f_bsize > 0 && size.f_blocks > 0 && size.f_namemax > 0, "a size is 0")?;
    check(size.f_bavail <= size.f_blocks, "more is free than there is")?;
    check(about_file_system(Name(b"/NOPE.XYZ"), &mut size).is_none(), "a missing file has a file system")
}

fn is_in(path: &[u8]) -> bool {
    let mut room = [0; 160];
    current_directory(&mut room).is_some() && room.strip_prefix(path).is_some_and(|rest| rest[0] == 0)
}

fn directory_changes() -> Outcome {
    for path in [&b"/tmp"[..], b"/proc", b"/"] {
        check(chdir(Name(path)).is_some() && is_in(path), "it is another one")?;
    }
    check(current_directory(&mut [0]).is_none(), "it fits into one byte")?;
    let start = directory(b"/tmp")?;
    check(enter_directory(start).is_some() && is_in(b"/tmp"), "an open directory cannot be entered")?;
    files::write("/tmp/FCD.TXT", b"x");
    check(enter_directory(directory(b"/tmp/FCD.TXT")?).is_none(), "a file can be entered")?;
    check(open(Name(b"/README.TXT"), O_RDONLY).is_some(), "a full path depends on the directory")?;
    let line = |name| files::read_start(name, 64).map(|text| text.trim_ascii().to_vec());
    check(line("/proc/self/cwd").as_deref() == Some(b"/tmp"), "/proc/self/cwd differs")?;
    check(line("/proc/self/root").as_deref() == Some(b"/"), "/proc/self/root differs")
}

const CHANGED: u32 = 2;
const WATCH_ENDED: u32 = 0x8000;

fn next_change(list: i32) -> Option<(i32, u32, Vec<u8>)> {
    const START: usize = 16;
    let mut room = [0; 64];
    let len = read(list, &mut room)? as usize;
    let number = |at: usize| room[at..].first_chunk().map(|bytes| u32::from_le_bytes(*bytes));
    (len >= START).then_some((number(0)?.cast_signed(), number(4)?, room[START..len].to_vec()))
}

fn changes_are_reported() -> Outcome {
    let list = expect(file_events(), "list")? as i32;
    let first = expect(watch_name(list, Name(b"/tmp"), CHANGED), "watch")? as i32;
    files::write("/tmp/INOTI.TXT", b"hi");
    let (watch, change, name) = expect(next_change(list), "change")?;
    check(watch == first && change == CHANGED && name.starts_with(b"INO"), "another change")?;
    let second = expect(watch_name(list, Name(b"/tmp/INOTI2.TXT"), CHANGED), "watch")? as i32;
    check(stop_watching(list, first).is_some(), "the watch stays")?;
    check(next_change(list).is_some_and(|(watch, change, _)| (watch, change) == (first, WATCH_ENDED)), "no end")?;
    files::write("/tmp/INOTI.TXT", b"again");
    files::write("/tmp/INOTI2.TXT", b"hi2");
    check(next_change(list).is_some_and(|(watch, ..)| watch == second), "the removed watch reports")?;
    check(!super::descriptor_test::is_ready(list, POLLIN, 0), "one change too many")
}

fn copied_list_works() -> Outcome {
    let list = expect(file_events(), "list")? as i32;
    expect(watch_name(list, Name(b"/tmp/DUPAL.TXT"), CHANGED), "watch")?;
    let copy = expect(duplicate(list), "copy")? as i32;
    close(list);
    files::write("/tmp/DUPAL.TXT", b"hi");
    check(next_change(copy).is_some(), "the change does not show")
}

fn file_moves_on() -> Outcome {
    const FILE: Name = Name(b"/tmp/fw.txt");
    let file = expect(open(FILE, O_WRONLY | O_CREAT | O_TRUNC), "new file")? as i32;
    write(file, b"Hello World");
    seek(file, 6, SEEK_SET);
    write(file, b"There");
    close(file);
    let file = expect(open(FILE, O_WRONLY | O_APPEND), "file to append to")? as i32;
    write(file, b"!");
    close(file);
    let file = directory(FILE.0)?;
    let next = |most: usize| {
        let mut room = [0; 8];
        read_line(file, &mut room[..most]).map(|len| room[..len as usize].to_vec())
    };
    check(next(5).as_deref() == Some(b"Hello") && next(4).as_deref() == Some(b" The"), "other content")?;
    check(seek(file, 10, SEEK_SET) == Some(10) && next(8).as_deref() == Some(b"e!"), "another end")?;
    check(next(8).as_deref() == Some(b""), "it goes on behind the end")?;
    check(seek(file, -2, SEEK_END) == Some(10) && next(8).as_deref() == Some(b"e!"), "not from the end")
}

fn fifo_connects() -> Outcome {
    use super::descriptor_test::next;
    use super::process_test::{start_check, went_well};
    let name = format!("featuretest{}.pipe", process_id().unwrap_or(0));
    let name = Name(name.as_bytes());
    check(make_fifo(name).is_some(), "it cannot be made")?;
    for reader_waits_ms in [0, 60] {
        let child = start_check(|| open_fifo(name, 1).is_some_and(|end| write(end as i32, b"fifo!") == Some(5)))?;
        sleep_ms(reader_waits_ms);
        let end = expect(open_fifo(name, 0), "reading end")? as i32;
        check(next(end).as_deref() == Some(b"fifo!") && next(end).as_deref() == Some(b""), "other data came")?;
        check(went_well(child), "the child could not write")?;
        close(end);
    }
    Ok(())
}
