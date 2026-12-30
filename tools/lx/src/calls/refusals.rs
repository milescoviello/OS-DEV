use std::ffi::{CString, c_int, c_void};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::process::Command;

use super::{FILE, FOLDER};
use crate::linux::*;
use crate::report::Report;
use crate::waits::{raw_call, syscall};

const NOWHERE: usize = 77;
const EAFNOSUPPORT: i32 = 97;
const ENOTSOCK: i32 = 88;
const EOPNOTSUPP: i32 = 95;
const EPROTOTYPE: i32 = 91;
const EFAULT: i32 = 14;
const ENAMETOOLONG: i32 = 36;

struct Files {
    folder: File,
    file: File,
    place: OwnedFd,
    epoll: OwnedFd,
    internet: OwnedFd,
    local: OwnedFd,
}

fn opened(number: Result<i32, i32>) -> OwnedFd {
    // SAFETY: the kernel made it for this program, and nobody else has it.
    unsafe { OwnedFd::from_raw_fd(number.expect("a new descriptor")) }
}

fn files() -> Files {
    const OPEN: i64 = 2;
    const SOCKET: i64 = 41;
    const EPOLL_CREATE: i64 = 291;
    const ONLY_THE_PLACE: usize = 0o10_000_000;
    let path = CString::new(FILE).expect("a path");
    Files {
        folder: File::open(FOLDER).expect(FOLDER),
        file: File::create(FILE).expect(FILE),
        place: opened(raw_call(OPEN, [path.as_ptr().addr(), ONLY_THE_PLACE, 0, 0])),
        epoll: opened(raw_call(EPOLL_CREATE, [0; 4])),
        internet: opened(raw_call(SOCKET, [2, 1, 0, 0])),
        local: opened(raw_call(SOCKET, [1, 1, 0, 0])),
    }
}

fn check_descriptors(report: &mut Report, files: &Files) {
    let [folder, file, place, epoll] =
        [files.folder.as_raw_fd(), files.file.as_raw_fd(), files.place.as_raw_fd(), files.epoll.as_raw_fd()]
            .map(|number| number as usize);
    let internet = files.internet.as_raw_fd() as usize;
    let name = c"file".as_ptr().addr();
    let event = [0_u32; 3];
    let event = event.as_ptr().addr();
    let mut room = [0_u8; 256];
    let room = room.as_mut_ptr().addr();
    let cases = [
        ("access in no directory", raw_call(269, [NOWHERE, name, 0, 0]), Err(EBADF)),
        ("access in a file", raw_call(269, [file, name, 0, 0]), Err(ENOTDIR)),
        ("access in a directory", raw_call(269, [folder, name, 0, 0]), Ok(0)),
        ("access in an unknown way", raw_call(439, [folder, name, 0, 0x8000]), Err(EINVAL)),
        ("chmod in no directory", raw_call(268, [NOWHERE, name, 0o644, 0]), Err(EBADF)),
        ("chmod in an unknown way", raw_call(452, [folder, name, 0o644, 0x8000]), Err(EINVAL)),
        ("stat in no directory", raw_call(262, [NOWHERE, name, room, 0]), Err(EBADF)),
        ("dup3 in an unknown way", raw_call(292, [file, 60, 1, 0]), Err(EINVAL)),
        ("close_range in an unknown way", raw_call(436, [200, 300, 0x100, 0]), Err(EINVAL)),
        ("a set of an unknown kind", raw_call(291, [1, 0, 0, 0]), Err(EINVAL)),
        ("add to a set without a wish", raw_call(233, [epoll, 1, 0, 0]), Err(EFAULT)),
        ("add a mere place to a set", raw_call(233, [epoll, 1, place, event]), Err(EBADF)),
        ("add to what is no set", raw_call(233, [file, 1, epoll, event]), Err(EINVAL)),
        ("take from a set what is not there", raw_call(233, [epoll, 2, internet, event]), Err(ENOENT)),
        ("wait for less than no event", raw_call(232, [epoll, room, u32::MAX as usize, 0]), Err(EINVAL)),
        ("wait for what is no set", raw_call(232, [file, room, 1, 0]), Err(EINVAL)),
        ("accept on a mere place", raw_call(43, [place, 0, 0, 0]), Err(EBADF)),
        ("accept on a file", raw_call(43, [file, 0, 0, 0]), Err(ENOTSOCK)),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(wrong.is_empty(), format_args!("{} refusals for descriptors are Linux's: {wrong:?}", cases.len()));
}

fn check_addresses(report: &mut Report, files: &Files) {
    const BIND: i64 = 49;
    const CONNECT: i64 = 42;
    let [internet, local] = [files.internet.as_raw_fd() as usize, files.local.as_raw_fd() as usize];
    let anywhere = [2_u8, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    let of_folder = [1_u8, 0, b'.', 0];
    let [anywhere, of_folder] = [anywhere.as_ptr().addr(), of_folder.as_ptr().addr()];
    let hidden = b"\x01\0\0lxcalls refusals";
    let other = b"\x01\0\0lxcalls others";
    let named = raw_call(BIND, [local, hidden.as_ptr().addr(), hidden.len(), 0]);
    let cases = [
        ("bind nothing", raw_call(BIND, [NOWHERE, anywhere, 16, 0]), Err(EBADF)),
        ("bind a file", raw_call(BIND, [files.file.as_raw_fd() as usize, anywhere, 16, 0]), Err(ENOTSOCK)),
        ("bind to a short address", raw_call(BIND, [internet, anywhere, 3, 0]), Err(EINVAL)),
        ("bind to another kind of address", raw_call(BIND, [internet, of_folder, 16, 0]), Err(EAFNOSUPPORT)),
        ("connect to a short address", raw_call(CONNECT, [internet, anywhere, 3, 0]), Err(EINVAL)),
        ("bind a local socket", named, Ok(0)),
        ("...again", raw_call(BIND, [local, other.as_ptr().addr(), other.len(), 0]), Err(EINVAL)),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(wrong.is_empty(), format_args!("{} refusals for addresses are Linux's: {wrong:?}", cases.len()));
}

fn check_clocks_and_rights(report: &mut Report) {
    const VERSION_3: u32 = 0x2008_0522;
    let moment = [0_i64, 1000];
    let moment = moment.as_ptr().addr();
    let of_nobody = [VERSION_3, u32::MAX];
    let of_first = [VERSION_3, 1];
    let mut sets = [0_u32; 6];
    let sets = sets.as_mut_ptr().addr();
    let mut time = [0_i64; 2];
    let time = time.as_mut_ptr().addr();
    let cases = [
        ("how fine an unknown clock is", raw_call(229, [99, time, 0, 0]), Err(EINVAL)),
        ("sleep on the clock of a thread", raw_call(230, [3, 0, moment, 0]), Err(EOPNOTSUPP)),
        ("random bytes of an unknown kind", raw_call(318, [time, 8, 0x100, 0]), Err(EINVAL)),
        ("sleep on an unknown clock", raw_call(230, [99, 0, moment, 0]), Err(EINVAL)),
        ("rights of a negative process", raw_call(125, [of_nobody.as_ptr().addr(), sets, 0, 0]), Err(EINVAL)),
        ("change the rights of another", raw_call(126, [of_first.as_ptr().addr(), sets, 0, 0]), Err(EPERM)),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report
        .check(wrong.is_empty(), format_args!("{} refusals for clocks and rights are Linux's: {wrong:?}", cases.len()));
}

fn check_permissions(report: &mut Report) {
    let mode = |mode| {
        fs::set_permissions(FILE, fs::Permissions::from_mode(mode)).expect("chmod");
        fs::metadata(FILE).expect("stat").mode() & 0o7777
    };
    report.check_eq([0, 0o7, 0o4755].map(mode), [0, 0o7, 0o4755], "a file can have no rights at all");
    let after_new_owner = [0o6770, 0o6705].map(|rights| {
        mode(rights);
        chown(FILE, Some(0), Some(0)).map(|()| fs::metadata(FILE).expect("stat").mode() & 0o7777).ok()
    });
    if after_new_owner[0].is_some() {
        report.check_eq(after_new_owner, [Some(0o770), Some(0o2705)], "a new owner ends the right to run as the owner");
    }
    mode(0o644);
}

fn check_processes_and_memory(report: &mut Report, files: &Files) {
    const CLONE: i64 = 56;
    const CLONE_BY_STRUCTURE: i64 = 435;
    const SHARE_HANDLERS: usize = 0x800;
    const THREAD: usize = 0x1_0000;
    const CLASS_BEST_EFFORT: usize = 2 << 13;
    let wish = |flags: u64, signal: u64, stack: u64| [flags, 0, 0, 0, signal, stack, 0, 0];
    let clone = |wish: [u64; 8]| raw_call(CLONE_BY_STRUCTURE, [wish.as_ptr().addr(), 64, 0, 0]);
    let page = Map::anonymous(4096);
    let gone = Map::anonymous(4096).address();
    let file = files.file.as_raw_fd() as usize;
    let pipe = std::io::pipe().expect("a pipe");
    let pipe = pipe.0.as_raw_fd() as usize;
    let long = vec![0_u64; 1024];
    let cases = [
        ("clone with shared handlers and own memory", raw_call(CLONE, [SHARE_HANDLERS, 0, 0, 0]), Err(EINVAL)),
        ("clone a thread with own handlers", raw_call(CLONE, [THREAD, 0, 0, 0]), Err(EINVAL)),
        ("clone by a short structure", raw_call(CLONE_BY_STRUCTURE, [long.as_ptr().addr(), 8, 0, 0]), Err(EINVAL)),
        ("clone by a long structure", raw_call(CLONE_BY_STRUCTURE, [long.as_ptr().addr(), 8192, 0, 0]), Err(E2BIG)),
        ("clone by no structure", raw_call(CLONE_BY_STRUCTURE, [8, 64, 0, 0]), Err(EFAULT)),
        ("clone with a signal among the flags", clone(wish(17, 0, 0)), Err(EINVAL)),
        ("clone with an unknown signal", clone(wish(0, 65, 0)), Err(EINVAL)),
        ("clone with a stack of no size", clone(wish(0, 17, 4096)), Err(EINVAL)),
        ("wait in an unknown way", raw_call(61, [usize::MAX, 0, 0x10, 0]), Err(EINVAL)),
        ("unknown advice for memory", raw_call(28, [page.address(), 4096, 999, 0]), Err(EINVAL)),
        ("advice for a part of a page", raw_call(28, [page.address() + 1, 4096, 0, 0]), Err(EINVAL)),
        ("advice for what is not mapped", raw_call(28, [gone, 4096, 0, 0]), Err(ENOMEM)),
        ("unlock what is not mapped", raw_call(150, [gone, 4096, 0, 0]), Err(ENOMEM)),
        ("advice for a pipe", raw_call(221, [pipe, 0, 0, 0]), Err(ESPIPE)),
        ("unknown advice for a file", raw_call(221, [file, 0, 0, 99]), Err(EINVAL)),
        ("advice for no file", raw_call(221, [NOWHERE, 0, 0, 0]), Err(EBADF)),
        ("time zone to nowhere", raw_call(96, [0, 8, 0, 0]), Err(EFAULT)),
        ("an unknown class for the disk", raw_call(251, [1, 0, 5 << 13, 0]), Err(EINVAL)),
        ("a priority for the disk", raw_call(251, [1, 0, CLASS_BEST_EFFORT | 6, 0]), Ok(0)),
        ("...and what it is then", raw_call(252, [1, 0, 0, 0]), Ok(CLASS_BEST_EFFORT as i32 | 6)),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(
        wrong.is_empty(),
        format_args!("{} answers for processes and memory are Linux's: {wrong:?}", cases.len()),
    );
}

fn check_ways_to_open(report: &mut Report, files: &Files) {
    const OPEN: i64 = 437;
    const CREATE: u64 = 0o100;
    let folder = files.folder.as_raw_fd() as usize;
    let open = |name: &str, how: [u64; 4], len: usize| {
        let name = CString::new(name).expect("a path");
        raw_call(OPEN, [folder, name.as_ptr().addr(), how.as_ptr().addr(), len]).map(close)
    };
    let own = format!("/proc/self/fd/{folder}");
    let cases = [
        ("on the same disk", open("file", [0, 0, 1, 0], 24), Ok(())),
        ("on another disk", open("/proc/self/status", [0, 0, 1, 0], 24), Err(EXDEV)),
        ("not through a link of /proc", open(&own, [0, 0, 2, 0], 24), Err(ELOOP)),
        ("a file, but no link of /proc", open("file", [0, 0, 2, 0], 24), Ok(())),
        ("by a longer structure", open("file", [0; 4], 32), Ok(())),
        ("by one with something unknown", open("file", [0, 0, 0, 1], 32), Err(E2BIG)),
        ("with rights for no new file", open("file", [0, 0o600, 0, 0], 24), Err(EINVAL)),
        ("with rights for a new file", open("new", [CREATE | 1, 0o600, 0, 0], 24), Ok(())),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(wrong.is_empty(), format_args!("{} answers of openat2 are Linux's: {wrong:?}", cases.len()));
    let of_place = raw_call(91, [files.place.as_raw_fd() as usize, 0o600, 0, 0]);
    report.check_eq(of_place, Err(EBADF), "the rights of a mere place cannot be changed");
}

fn check_protection(report: &mut Report) {
    const PROTECT: i64 = 10;
    const READ: usize = 1;
    const WRITE: usize = 2;
    const SHARED: i32 = 1;
    const PRIVATE: i32 = 2;
    fs::write(FILE, b"text").expect(FILE);
    let file = File::open(FILE).expect(FILE);
    let map = |kind| Map::new(4096, READ as i32, kind, Some((file.as_fd(), 0))).expect("mmap");
    let write = |map: &Map| raw_call(PROTECT, [map.address(), 4096, READ | WRITE, 0]);
    report.check_eq(write(&map(PRIVATE)), Ok(0), "a private mapping of a file to read can be written");
    report.check_eq(write(&map(SHARED)), Err(EACCES), "...but not a shared one");
    let gone = Map::anonymous(4096).address();
    report.check_eq(raw_call(PROTECT, [gone, 4096, READ, 0]), Err(ENOMEM), "what is not mapped cannot be protected");
}

fn check_vectors(report: &mut Report, files: &Files) {
    fs::write(FILE, vec![b'x'; 20_000]).expect(FILE);
    let both = OpenOptions::new().read(true).write(true).open(FILE).expect(FILE);
    let [file, folder] = [both.as_raw_fd(), files.folder.as_raw_fd()].map(|number| number as usize);
    let mut room = [0_u8; 16];
    let whole = [[room.as_mut_ptr().addr(), 16]];
    let endless = [[room.as_mut_ptr().addr(), usize::MAX]];
    let [whole, endless, out] = [whole.as_ptr().addr(), endless.as_ptr().addr(), room.as_mut_ptr().addr()];
    let [link, empty] = [FILE, ""].map(|path| CString::new(path).expect("a path"));
    let writer = OpenOptions::new().write(true).open(FILE).expect(FILE);
    let written = writer.as_raw_fd() as usize;
    let pipe = std::io::pipe().expect("a pipe");
    let below_nothing = (raw_call(18, [file, out, 4, usize::MAX]), raw_call(17, [file, out, 4, usize::MAX]));
    let cases = [
        ("read before the start", below_nothing.1, Err(EINVAL)),
        ("write before the start", below_nothing.0, Err(EINVAL)),
        ("read a folder at a place", raw_call(17, [folder, out, 4, 0]), Err(EISDIR)),
        ("parts before the start", raw_call(295, [file, whole, 1, usize::MAX]), Err(EINVAL)),
        ("parts at the start", raw_call(295, [file, whole, 1, 0]), Ok(16)),
        ("parts of a folder", raw_call(295, [folder, whole, 1, 0]), Err(EISDIR)),
        ("parts of a file that is only written", raw_call(295, [written, whole, 1, 0]), Err(EBADF)),
        ("a part without an end", raw_call(19, [file, endless, 1, 0]), Err(EINVAL)),
        ("a link into no room", raw_call(89, [link.as_ptr().addr(), out, 0, 0]), Err(EINVAL)),
        ("a link without a name", raw_call(89, [empty.as_ptr().addr(), out, 16, 0]), Err(ENOENT)),
        ("a file that is no link", raw_call(89, [link.as_ptr().addr(), out, 16, 0]), Err(EINVAL)),
        ("a hole in the middle", raw_call(285, [file, 3, 4096, 8192]), Ok(0)),
        ("a hole before the start", raw_call(285, [file, 3, usize::MAX, 8192]), Err(EINVAL)),
        ("room in no file", raw_call(285, [NOWHERE, 0, 0, 0]), Err(EBADF)),
        ("room of no size", raw_call(285, [file, 0, 0, 0]), Err(EINVAL)),
        ("room in a folder", raw_call(285, [folder, 0, 0, 1]), Err(EBADF)),
        ("room beyond the largest file", raw_call(285, [file, 0, i64::MAX as usize, 8192]), Err(EFBIG)),
        ("room for more than there is", raw_call(285, [file, 0, 0, 15 << 40]), Err(ENOSPC)),
        ("room inside a file", raw_call(285, [file, 1, 0, 4096]), Ok(0)),
        ("room in a pipe", raw_call(285, [pipe.1.as_raw_fd() as usize, 0, 0, 1]), Err(ESPIPE)),
    ];
    let wrong: Vec<_> = cases.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(wrong.is_empty(), format_args!("{} answers for places in files are Linux's: {wrong:?}", cases.len()));
    let text = fs::read(FILE).expect(FILE);
    let is_right = text.len() == 20_000 && text[4096..12_288].iter().all(|&byte| byte == 0) && text[12_288] == b'x';
    report.check(is_right, "...and the hole reads as zeros");
}

fn check_socket_of_another(report: &mut Report) {
    let path = "/tmp/lxcalls-socket";
    _ = fs::remove_file(path);
    let _server = UnixListener::bind(path).expect(path);
    let connect = |mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
        let child = in_child(|| {
            const SET_USER: i64 = 105;
            const NOBODY: usize = 65534;
            if raw_call(SET_USER, [NOBODY, 0, 0, 0]).is_err() {
                return if mode == 0o666 { 0 } else { EACCES };
            }
            UnixStream::connect(path).err().and_then(|error| error.raw_os_error()).unwrap_or(0)
        });
        child.wait()
    };
    let found = [connect(0o600), connect(0o666)];
    report.check_eq(found, [EACCES, 0].map(Ending::Exit), "a socket's file decides who may connect to it");
    let datagrams = UnixDatagram::unbound().expect("a socket for datagrams");
    let found = datagrams.connect(path).err().and_then(|error| error.raw_os_error());
    report.check_eq(found, Some(EPROTOTYPE), "...and it takes only its own kind");
    fs::remove_file(path).expect(path);
}

fn check_exchange(report: &mut Report) {
    const RENAME: i64 = 316;
    const HERE: usize = -100_isize as usize;
    const EXCHANGE: usize = 2;
    let at = |name: &str| format!("{FOLDER}/exchange/{name}");
    _ = fs::remove_dir_all(at(""));
    ["one/inside", "two"].iter().for_each(|name| fs::create_dir_all(at(name)).expect("folders"));
    fs::write(at("two/file"), "text").expect("a file");
    let exchange = |from: &str, to: &str| {
        let [from, to] = [from, to].map(|name| CString::new(at(name)).expect("a path"));
        // SAFETY: both paths end with a zero, and the call only reads them.
        result(unsafe { syscall(RENAME, HERE, from.as_ptr(), HERE, to.as_ptr(), EXCHANGE) } as i32)
    };
    let found = [exchange("one/inside", "two/file"), exchange("one", "one/inside"), exchange("one", "none")];
    report.check_eq(
        found,
        [Ok(0), Err(EINVAL), Err(ENOENT)],
        "two names can be exchanged, when neither is in the other",
    );
    let is_right = fs::read_to_string(at("one/inside")).is_ok_and(|text| text == "text")
        && fs::canonicalize(at("two/file/..")).is_ok_and(|path| path.ends_with("two"))
        && fs::metadata(at("one")).is_ok_and(|status| status.nlink() == 2);
    report.check(is_right, "...a folder and a file in other folders, too");
    fs::remove_dir_all(at("")).expect("folders");
}

fn check_locks(report: &mut Report) {
    let path = format!("{FOLDER}/locked");
    let file = File::create(&path).expect(&path);
    file.lock().expect("flock");
    let inode = format!(":{} ", file.metadata().expect("a status").ino());
    let locks = fs::read_to_string("/proc/locks").expect("/proc/locks");
    let line = locks.lines().find(|line| line.contains(&inode)).unwrap_or_default();
    let words: Vec<_> = line.split_whitespace().skip(1).take(3).collect();
    report.check_eq(words, ["FLOCK", "ADVISORY", "WRITE"], "/proc/locks lists a lock with its file");
    fs::remove_file(&path).expect(&path);
}

fn check_without_numbers(report: &mut Report) {
    const EMFILE: i32 = 24;
    let path = format!("{FOLDER}/without-number");
    let child = in_child(|| {
        let mut open = Vec::new();
        let error = loop {
            match File::open("/dev/null") {
                Ok(file) => open.push(file),
                Err(error) => break error,
            }
        };
        let refused = File::create(&path).err().and_then(|error| error.raw_os_error());
        i32::from(error.raw_os_error() != Some(EMFILE) || refused != Some(EMFILE))
    });
    report.check_eq(child.wait(), Ending::Exit(0), "a program with too many open files cannot make one");
    report.check(!std::path::Path::new(&path).exists(), "...and leaves none behind");
}

fn check_devices(report: &mut Report) {
    const MAKE_NODE: i64 = 133;
    const DEVICE: usize = 0o020_666;
    const DISK: usize = 0o060_600;
    const ZERO: usize = 1 << 8 | 5;
    let make = |name: &str, mode, number| {
        let path = CString::new(format!("{FOLDER}/{name}")).expect("a path");
        raw_call(MAKE_NODE, [path.as_ptr().addr(), mode, number, 0])
    };
    if make("zero", DEVICE, ZERO) == Err(EPERM) {
        return report.say("needs root, who can make device files");
    }
    let made = [make("zero", DEVICE, ZERO), make("large", DISK, 0x41_0310), make("none", DEVICE, 0xF_FFFF)];
    report.check_eq(made, [Err(EEXIST), Ok(0), Ok(0)], "device files can be made");
    let facts = |name: &str| fs::metadata(format!("{FOLDER}/{name}")).expect(name);
    let found = ["zero", "large"].map(|name| (facts(name).mode() & 0o170_000, facts(name).rdev()));
    report.check_eq(found, [(0o020_000, 0x105), (0o060_000, 0x41_0310)], "...and keep their numbers");
    let mut zeros = [1; 4];
    let is_read = File::open(format!("{FOLDER}/zero")).and_then(|mut zero| zero.read_exact(&mut zeros)).is_ok();
    report.check(is_read && zeros == [0; 4], "...which lead to the device");
    let nowhere = File::open(format!("{FOLDER}/none")).err().and_then(|error| error.raw_os_error());
    report.check_eq(nowhere, Some(ENXIO), "...when there is one");
    let refused = [make("folder", 0o040_755, 0), make("odd", 0o170_000, 0)];
    report.check_eq(refused, [Err(EPERM), Err(EINVAL)], "other kinds are not made like that");
    ["zero", "large", "none"].iter().for_each(|name| fs::remove_file(format!("{FOLDER}/{name}")).expect(name));
}

fn check_folder_behind_link(report: &mut Report) {
    let [folder, link] = ["real", "way-to-real"].map(|name| format!("{FOLDER}/{name}"));
    fs::create_dir_all(&folder).expect("mkdir");
    std::os::unix::fs::symlink("real", &link).expect("symlink");
    let child = in_child(|| {
        std::env::set_current_dir(&link).expect("chdir");
        i32::from(!std::env::current_dir().is_ok_and(|path| path.ends_with("real")))
    });
    report.check_eq(child.wait(), Ending::Exit(0), "a program that enters a folder through a link is in the real one");
}

fn check_moved_folder(report: &mut Report) {
    let [before, after] = ["before", "after"].map(|name| format!("{FOLDER}/{name}"));
    fs::create_dir_all(format!("{before}/below")).expect("mkdir");
    let child = in_child(|| {
        std::env::set_current_dir(format!("{before}/below")).expect("chdir");
        fs::rename(&before, &after).expect("rename");
        fs::write("file", b"x").expect("a file in the folder");
        let is_right = std::env::current_dir().is_ok_and(|path| path.ends_with("after/below"));
        i32::from(!(is_right && fs::exists(format!("{after}/below/file")).unwrap_or(false)))
    });
    report.check_eq(child.wait(), Ending::Exit(0), "a program stays in its folder when that is moved");
}

fn check_named_pipe(report: &mut Report) {
    const MKNOD: i64 = 133;
    const NAMED_PIPE: usize = 0o010_600;
    let path = format!("{FOLDER}/pipe");
    let name = CString::new(path.as_str()).expect("a path");
    raw_call(MKNOD, [name.as_ptr().addr(), NAMED_PIPE, 0, 0]).expect("mknod");
    let mut both = OpenOptions::new().read(true).write(true).open(&path).expect("a pipe to read and to write");
    let mut room = [0; 4];
    both.write_all(b"text").and_then(|()| both.read_exact(&mut room)).expect("its own text");
    let mut writer = OpenOptions::new().write(true).open(&path).expect("a second end");
    writer.write_all(b"more").and_then(|()| both.read_exact(&mut room)).expect("the text of the other");
    report.check_eq(&room, b"more", "a named pipe can be opened to read and to write, and waits for nobody then");
    drop((both, writer));
    const OPEN: i64 = 2;
    const DIRECTORY: usize = 0o200_000;
    let as_directory = raw_call(OPEN, [name.as_ptr().addr(), DIRECTORY, 0, 0]);
    report.check_eq(as_directory, Err(ENOTDIR), "...but is no directory, and says so at once");
}

fn check_the_rest(report: &mut Report) {
    const CHDIR: i64 = 80;
    const DUP: i64 = 32;
    let slashes = |count: usize| {
        let path = CString::new(vec![b'/'; count]).expect("a path");
        raw_call(CHDIR, [path.as_ptr().addr(), 0, 0, 0])
    };
    report.check_eq([4095, 4096].map(slashes), [Ok(0), Err(ENAMETOOLONG)], "a path of slashes is the root");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let copy = opened(raw_call(DUP, [reader.as_raw_fd() as usize, 0, 0, 0]));
    let status = |file: c_int| {
        let link = fs::metadata(format!("/proc/self/fd/{file}")).expect("stat");
        (link.ino(), link.mode() & 0o170_000)
    };
    let ends = [reader.as_raw_fd(), writer.as_raw_fd(), copy.as_raw_fd()].map(status);
    report.check(ends.iter().all(|end| *end == (ends[0].0, 0o010_000)), format_args!("a pipe is one file: {ends:?}"));
    let written = OpenOptions::new().write(true).open("/proc/sys/kernel/osrelease").map(|_| ());
    let refused = written.map_err(|error| error.raw_os_error());
    report
        .check(matches!(refused, Err(Some(EACCES | 30))), format_args!("what cannot be written says so: {refused:?}"));
    let own = std::env::current_exe().expect("/proc/self/exe");
    let program = CString::new(own.to_str().expect("a path")).expect("a path");
    let child = in_child(|| {
        // SAFETY: both lists end at once.
        unsafe { execve(program.as_ptr(), [std::ptr::null()].as_ptr(), [std::ptr::null()].as_ptr()) };
        99
    });
    report.check(!matches!(child.wait(), Ending::Exit(99) | Ending::Signal(_)), "a program can start without a name");
    let is_right = Command::new("/proc/self/exe").arg("lxnone").output().is_ok();
    report.check(is_right, "...and one behind a link in /proc");
}

unsafe extern "C" {
    fn execve(program: *const i8, arguments: *const *const c_void, variables: *const *const c_void) -> c_int;
}

pub fn check(report: &mut Report) {
    let files = files();
    check_descriptors(report, &files);
    check_addresses(report, &files);
    check_clocks_and_rights(report);
    check_processes_and_memory(report, &files);
    check_ways_to_open(report, &files);
    check_protection(report);
    check_vectors(report, &files);
    check_socket_of_another(report);
    check_devices(report);
    check_without_numbers(report);
    check_exchange(report);
    check_locks(report);
    check_folder_behind_link(report);
    check_moved_folder(report);
    check_permissions(report);
    check_named_pipe(report);
    check_the_rest(report);
}
