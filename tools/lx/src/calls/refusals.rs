use std::ffi::{CString, c_int, c_void};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
use std::process::Command;

use super::{FILE, FOLDER};
use crate::linux::*;
use crate::report::Report;
use crate::waits::raw_call;

const NOWHERE: usize = 77;
const EAFNOSUPPORT: i32 = 97;
const ENOTSOCK: i32 = 88;
const EOPNOTSUPP: i32 = 95;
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
    check_permissions(report);
    check_named_pipe(report);
    check_the_rest(report);
}
