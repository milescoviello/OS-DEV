use ulib::process::{Fork, fork, wait_for};
use ulib::system::*;
use ulib::{files, program, sleep_ms, uptime_ms};

use super::process_test::{start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("fanotify: a process makes up a file", file_is_made_on_demand),
    ("events: a file wakes another process", event_wakes),
    ("overlay: changes go to the upper directory", overlay_copies_up),
    ("locks: a whole file", file_is_locked),
    ("locks: parts of a file", parts_are_locked),
    ("locks: waiting for a part", lock_is_awaited),
    ("copy_file_range: the whole file", file_is_copied),
    ("memory file: seals", seals_hold),
    ("fsync: only for files on a disk", files_are_saved),
    ("reading and writing at a place", place_does_not_move),
    ("buffers at a place", buffers_at_place),
    ("many open files", many_files_are_open),
    ("extended attributes: this file system has none", labels_are_refused),
    ("directory entries", directory_has_entries),
    ("a long name, and one that is too long", long_names_are_kept),
    ("a large file in pieces", large_file_is_whole),
    ("images: one without a volume is refused", junk_is_no_volume),
];

fn file_is_made_on_demand() -> Outcome {
    match expect(fork(), "child")? {
        Fork::Child => {
            serve_files();
            let mut room = [0; 79];
            let len = wait_for_file_request(0, &mut room).unwrap_or(0) as usize;
            let content = [b"made for ", &room[..len]].concat();
            let is_answered = len > 0 && answer_file_request(&content).is_some();
            sleep_ms(100);
            program::exit((!is_answered).into())
        }
        Fork::Parent { child } => {
            sleep_ms(300);
            let text = expect(files::read_start("/fan/greeting", 160), "file")?;
            check(text.starts_with(b"made for ") && text.ends_with(b"greeting"), "the file has other content")?;
            check(wait_for(child) == Some(0), "the server failed")
        }
    }
}

fn event_wakes() -> Outcome {
    match expect(fork(), "child")? {
        Fork::Child => {
            sleep_ms(200);
            program::exit((!files::write("/event/fb", b"1")).into())
        }
        Fork::Parent { child } => {
            check(wait_for_events(b"/event/fa\0/event/fb\0", 2, 5000) == Some(1), "the wrong file woke it")?;
            check(wait_for_events(b"/event/never\0", 1, 100).is_none(), "a silent file woke it")?;
            check(wait_for(child) == Some(0), "the child could not write")
        }
    }
}

fn overlay_copies_up() -> Outcome {
    const CHANGED: &[u8] = b"from above";
    let read = |name: &str| files::read_start(name, 64);
    let lower_file = "/proc/version";
    check(overlay(Name(b"/proc"), Name(b"/tmp")).is_some(), "no overlay")?;
    let below = expect(read(lower_file), "lower file")?;
    check(read("/over/version").as_ref() == Some(&below), "the lower file does not show")?;
    check(files::write("/over/version", CHANGED), "it cannot be changed")?;
    check(read("/over/version").as_deref() == Some(CHANGED), "the change does not show")?;
    chdir(Name(b"/over"));
    let list = files::list(4096);
    check(list.windows(7).filter(|part| *part == b"version").count() == 1, "the list has it twice or not at all")?;
    check(delete(Name(b"/over/version")).is_some(), "it cannot be removed")?;
    check(read("/over/version").is_none(), "it is still there")?;
    check(read(lower_file).as_ref() == Some(&below), "the lower file changed")
}

fn file_is_locked() -> Outcome {
    const FILE: Name = Name(b"/tmp/lck");
    let try_in_child = || start_check(|| lock_file(FILE, LOCK_EX | LOCK_NB).is_some()).map(went_well);
    check(lock_file(FILE, LOCK_EX).is_some(), "it cannot be locked")?;
    check(!try_in_child()?, "two processes have the lock")?;
    lock_file(FILE, LOCK_UN);
    check(try_in_child()?, "the lock is not free again")
}

fn part(kind: u32, start: i64, len: i64) -> flock {
    flock { l_type: kind as i16, l_whence: 0, l_start: start, l_len: len, l_pid: 0 }
}

fn twenty_bytes(name: &'static str) -> Result<i32, alloc::string::String> {
    files::write(name, b"0123456789abcdefghij");
    Ok(expect(open(Name(name.as_bytes()), O_RDONLY), "file")? as i32)
}

fn parts_are_locked() -> Outcome {
    let file = twenty_bytes("/tmp/LK.TXT")?;
    check(lock_range(file, F_SETLK, &mut part(F_WRLCK, 0, 10)).is_some(), "it cannot be locked")?;
    let child = start_check(|| {
        let take = |start| lock_range(file, F_SETLK, &mut part(F_WRLCK, start, 10));
        let mut other = part(F_WRLCK, 0, 5);
        lock_range(file, F_GETLK, &mut other);
        let has_owner = other.l_type == F_WRLCK as i16 && other.l_pid > 0;
        take(5).is_none() && take(10).is_some() && has_owner
    })?;
    check(went_well(child), "parts that overlap are free, or others are not")
}

fn lock_is_awaited() -> Outcome {
    const FILE: &str = "/tmp/LKW.TXT";
    let file = twenty_bytes(FILE)?;
    lock_range(file, F_SETLK, &mut part(F_WRLCK, 0, 10));
    let child = start_check(|| {
        let Some(file) = open(Name(FILE.as_bytes()), O_RDONLY) else { return false };
        let start = uptime_ms();
        lock_range(file as i32, F_SETLKW, &mut part(F_WRLCK, 5, 10)).is_some() && uptime_ms() - start >= 150
    })?;
    sleep_ms(200);
    lock_range(file, F_SETLK, &mut part(F_UNLCK, 0, 10));
    check(went_well(child), "it did not wait, or did not get the lock")
}

fn file_is_copied() -> Outcome {
    let copy = "/tmp/copy";
    let content = expect(files::read_start("MOTD.TXT", 65536), "file")?;
    let len = copy_file(Name(b"MOTD.TXT"), Name(copy.as_bytes()), 0);
    check(len == Some(content.len() as u64), "the copy has another length")?;
    check(files::read_start(copy, 65536) == Some(content), "the copy has other content")
}

fn seals_hold() -> Outcome {
    let file = expect(memory_file(Name(b"scratch"), MFD_ALLOW_SEALING), "memory file")? as i32;
    let seal = |seal| seal_memory_file(file, seal).is_some();
    let content = || {
        seek(file, 0, SEEK_SET);
        super::descriptor_test::next(file)
    };
    write(file, b"hello world");
    check(content().as_deref() == Some(b"hello world"), "it has other content")?;
    check(seal(F_SEAL_GROW) && set_len(file, 100).is_none(), "it grows")?;
    check(set_len(file, 5).is_some(), "it does not shrink")?;
    check(seal(F_SEAL_SHRINK) && set_len(file, 2).is_none(), "it shrinks")?;
    check(seal(F_SEAL_WRITE), "it cannot be sealed")?;
    seek(file, 0, SEEK_SET);
    check(write(file, b"X").is_none() && content().as_deref() == Some(b"hello"), "it changes")?;
    check(seal(F_SEAL_SEAL) && !seal(F_SEAL_WRITE), "it takes more seals")
}

fn files_are_saved() -> Outcome {
    let file = twenty_bytes("/tmp/FS.TXT")?;
    let is_saved = save_file(file).is_some() && save_content(file).is_some() && save_range(file, 0, 7, 0).is_some();
    check(is_saved, "a file cannot be saved")?;
    let in_memory = expect(memory_file(Name(b"m"), 0), "memory file")? as i32;
    check(save_file(in_memory).is_none(), "a file in memory was saved")?;
    save_all();
    Ok(())
}

fn at_start(descriptor: i32) -> bool {
    seek(descriptor, 0, SEEK_CUR) == Some(0)
}

fn place_does_not_move() -> Outcome {
    const FILE: Name = Name(b"/tmp/PW.TXT");
    let reader = twenty_bytes("/tmp/PW.TXT")?;
    let writer = expect(open_at(AT_FDCWD, FILE, O_WRONLY), "file")? as i32;
    check(write_at(writer, b"BBBB", 4096) == Some(4) && write_at(writer, b"AAAA", 0) == Some(4), "it is not written")?;
    let mut room = [0; 20];
    check(read_at(reader, &mut room, 0) == Some(20) && &room == b"AAAA456789abcdefghij", "the start is different")?;
    check(read_at(reader, &mut room, 4096) == Some(4) && room.starts_with(b"BBBB"), "the end is different")?;
    check(read_at(reader, &mut room, 4100) == Some(0), "there is something behind the end")?;
    check(at_start(writer) && at_start(reader), "the place moved")
}

fn buffers_at_place() -> Outcome {
    let reader = twenty_bytes("/tmp/PIOV.TXT")?;
    let writer = expect(open_at(AT_FDCWD, Name(b"/tmp/PIOV.TXT"), O_WRONLY), "file")? as i32;
    check(write_parts(writer, [b"WXYZ", b"!@#"], Some(5)) == Some(7), "not all was written")?;
    let (mut first, mut second) = ([0; 6], [0; 7]);
    check(read_parts(reader, [&mut first, &mut second], Some(0)) == Some(13), "not all was read")?;
    check(&first == b"01234W" && &second == b"XYZ!@#c", "other data came")?;
    check(at_start(writer) && at_start(reader), "the place moved")
}

fn many_files_are_open() -> Outcome {
    const MANY: usize = 100;
    files::write("/tmp/CAP.TXT", b"x");
    let count = (0..MANY).take_while(|_| open(Name(b"/tmp/CAP.TXT"), O_RDONLY).is_some()).count();
    check(count == MANY, "there is room for fewer")
}

fn labels_are_refused() -> Outcome {
    const LABEL: Name = Name(b"user.x");
    let mut room = [0; 32];
    let file = twenty_bytes("/tmp/FX.TXT")?;
    let in_memory = expect(memory_file(Name(b"mx"), 0), "memory file")? as i32;
    let answers = [
        set_file_label(file, LABEL, b"v"),
        file_label(file, LABEL, &mut room),
        file_labels(file, &mut room),
        remove_file_label(file, LABEL),
        set_label(Name(b"/tmp/FX.TXT"), LABEL, b"v"),
        set_file_label(in_memory, LABEL, b"v"),
    ];
    check(answers.iter().all(Option::is_none), "one was accepted")
}

fn directory_has_entries() -> Outcome {
    const START: usize = 19;
    make_directory(Name(b"/GDT"));
    make_directory(Name(b"/GDT/SUB"));
    files::write("/GDT/F.TXT", b"x");
    check(chdir(Name(b"/GDT")).is_some(), "the directory was not made")?;
    let mut room = [0; 2048];
    let len = expect(directory_entries(&mut room, 0), "list")? as usize;
    let mut rest = &room[..len];
    let (mut has_directory, mut has_file) = (false, false);
    while rest.len() > START {
        let (entry, after) =
            rest.split_at_checked(u16::from_le_bytes([rest[16], rest[17]]).into()).unwrap_or((rest, &[]));
        let (kind, name) = (u32::from(entry[18]), &entry[START..]);
        has_directory |= kind == DT_DIR && name.starts_with(b"SUB\0");
        has_file |= kind == DT_REG && name.starts_with(b"F.TXT\0");
        rest = after;
    }
    chdir(Name(b"/"));
    for name in ["/GDT/SUB", "/GDT/F.TXT", "/GDT"] {
        delete(Name(name.as_bytes()));
    }
    check(has_directory && has_file, "an entry is missing")
}

fn long_names_are_kept() -> Outcome {
    let name = |len| [b"/tmp/", &[b'n'; 300][..len]].concat();
    let (long, too_long) = (name(50), name(300));
    check(
        files::write(&long, b"content") && files::read_start(&long, 16).as_deref() == Some(b"content"),
        "it is lost",
    )?;
    check(open(Name(&long), O_RDONLY).is_some() && delete(Name(&long)).is_some(), "it cannot be used")?;
    check(!files::write(&too_long, b"content"), "a name that is too long was cut")
}

fn large_file_is_whole() -> Outcome {
    const PIECE: usize = 64 << 10;
    const LEN: usize = 1 << 20;
    const FILE: Name = Name(b"/tmp/large");
    let byte = |at: usize| (at * 31 + 7 + (at >> 16)) as u8;
    let file = expect(open(FILE, O_WRONLY | O_CREAT | O_TRUNC), "file")? as i32;
    for start in (0..LEN).step_by(PIECE) {
        let piece: alloc::vec::Vec<u8> = (start..start + PIECE).map(byte).collect();
        check(write_at(file, &piece, start as u64) == Some(PIECE as u64), "a piece was not written")?;
    }
    let file = expect(open(FILE, O_RDONLY), "file")? as i32;
    for start in [0, PIECE + 5, LEN / 2, LEN - 8] {
        let mut room = [0; 8];
        check(read_at(file, &mut room, start as u64) == Some(8), "a part is missing")?;
        check((start..).zip(room).all(|(at, now)| now == byte(at)), "a part has other content")?;
    }
    let mut room = [0; 8];
    check(read_at(file, &mut room, LEN as u64) == Some(0), "there is something behind the end")?;
    check(delete(FILE).is_some(), "it cannot be removed")
}

fn junk_is_no_volume() -> Outcome {
    const JUNK: &str = "/JUNK.IMG";
    const MORE_THAN_THERE_ARE: usize = 10;
    check(files::write(JUNK, &[0x5A; 4096]), "the file was not written")?;
    let is_refused = (0..MORE_THAN_THERE_ARE).all(|_| mount_image(Name(JUNK.as_bytes())).is_none());
    delete(Name(JUNK.as_bytes()));
    check(is_refused, "it was mounted")
}
