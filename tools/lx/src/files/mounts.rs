use std::ffi::CString;
use std::fs::{
    File, Permissions, create_dir_all, metadata, read, read_dir, read_to_string, remove_dir_all, set_permissions, write,
};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::processes::start;
use crate::report::Report;
use crate::waits::{raw_call, syscall};

const READ_ONLY: usize = 1;
const CHANGES_FLAGS: usize = 32;
const SHOWS_DIRECTORY: usize = 4096;
const EROFS: i32 = 30;
const PLACE: &str = "/tmp/lxmount";

fn mount(source: &str, target: &str, kind: &str, flags: usize) -> Result<i32, i32> {
    const MOUNT: i64 = 165;
    let [source, target, kind] = [source, target, kind].map(|text| CString::new(text).expect("no zero"));
    raw_call(MOUNT, [source.as_ptr().addr(), target.as_ptr().addr(), kind.as_ptr().addr(), flags])
}

fn unmount(target: &str) -> Result<i32, i32> {
    const UNMOUNT: i64 = 166;
    let target = CString::new(target).expect("no zero");
    raw_call(UNMOUNT, [target.as_ptr().addr(), 0, 0, 0])
}

fn is_listed(target: &str) -> bool {
    let lines = read_to_string("/proc/mounts").expect("/proc/mounts");
    lines.lines().any(|line| line.split(' ').nth(1) == Some(target))
}

fn shown_flags(path: &str) -> u64 {
    const STATFS: i64 = 137;
    const FLAGS: usize = 10;
    let path = CString::new(path).expect("no zero");
    let mut words = [0_u64; 15];
    raw_call(STATFS, [path.as_ptr().addr(), words.as_mut_ptr().addr(), 0, 0]).expect("statfs");
    words[FLAGS]
}

fn error_of<T>(result: std::io::Result<T>) -> Option<i32> {
    result.err().and_then(|error| error.raw_os_error())
}

fn check_directories(report: &mut Report) {
    let [from, to] = ["from", "to"].map(|name| format!("{PLACE}/{name}"));
    [&from, &to].into_iter().for_each(|path| create_dir_all(path).expect("a directory"));
    write(format!("{from}/file"), "content").expect("a file");
    report.check_eq(mount(&from, &to, "", SHOWS_DIRECTORY), Ok(0), "a directory shows another one");
    let file = format!("{to}/file");
    report.check(read(&file).is_ok_and(|text| text == b"content") && is_listed(&to), "...with its files, in the list");
    let again = mount("none", &to, "", SHOWS_DIRECTORY | CHANGES_FLAGS | READ_ONLY);
    report.check_eq(again, Ok(0), "it can become read-only");
    let refused = [write(&file, "new"), write(format!("{to}/more"), ""), std::fs::remove_file(&file)].map(error_of);
    report.check_eq(refused, [Some(EROFS); 3], "...and then nothing changes there");
    report.check_eq([&from, &to].map(|path| shown_flags(path) & 1), [0, 1], "...as programs can see");
    let link = format!("{PLACE}/link");
    symlink(&to, &link).expect("a link");
    let [file_there, more] = ["file", "more"].map(|name| format!("{link}/{name}"));
    let refused = [write(&file_there, "new"), write(more, ""), std::fs::remove_file(&file_there)].map(error_of);
    report.check_eq(refused, [Some(EROFS); 3], "...nor behind a link");
    report.check(write(format!("{from}/file"), "newer").is_ok(), "...but where it comes from");
    report.check_eq((unmount(&to), unmount(&to)), (Ok(0), Err(EINVAL)), "it can be taken away, once");
    report.check(!Path::new(&file).exists() && !is_listed(&to), "...with everything in it");
    report.check_eq(mount("/no/such", &to, "", SHOWS_DIRECTORY), Err(ENOENT), "what is not there cannot be shown");
}

fn check_rules(report: &mut Report) {
    const MAKE_NODE: i64 = 133;
    const CHARACTERS: usize = 0o020_666;
    const NULL: usize = 0x103;
    const RULES: usize = 2 | 4 | 8;
    const OTHER: u32 = 2000;
    let [from, to] = ["from", "to"].map(|name| format!("{PLACE}/{name}"));
    let [program, node] = ["program", "node"].map(|name| format!("{to}/{name}"));
    let copy = format!("{from}/program");
    std::fs::copy(std::env::current_exe().expect("/proc/self/exe"), &copy).expect("a copy");
    set_permissions(&copy, Permissions::from_mode(0o4755)).expect("chmod");
    let name = CString::new(format!("{from}/node")).expect("no zero");
    raw_call(MAKE_NODE, [name.as_ptr().addr(), CHARACTERS, NULL, 0]).expect("mknod");
    mount(&from, &to, "", SHOWS_DIRECTORY | RULES).expect("mount");
    report.check_eq(shown_flags(&to) & RULES as u64, 0, "the rules of a directory come with a second call");
    let ids = |user: u32| Some(format!("{:?}", [OTHER, user, user]));
    report.check_eq(start(&program, OTHER, false), ids(0), "without them, a marked program runs as its owner");
    let change = |rules| mount("none", &to, "", SHOWS_DIRECTORY | CHANGES_FLAGS | rules).expect("mount");
    change(2);
    report.check_eq(start(&program, OTHER, false), ids(OTHER), "...and with nosuid it does not");
    report.check(File::open(&node).is_ok(), "a node leads to its device");
    change(RULES);
    report.check_eq(error_of(File::open(&node)), Some(13), "...but not with nodev");
    let refused = std::process::Command::new(&program).status();
    report.check_eq(error_of(refused), Some(13), "noexec refuses programs");
    let file = File::open(&program).expect("the program");
    let map = |protection: usize| {
        const MAP: i64 = 9;
        const PRIVATE: usize = 2;
        // SAFETY: the kernel chooses a free place.
        let answer = unsafe { syscall(MAP, 0_usize, 4096_usize, protection, PRIVATE, file.as_raw_fd(), 0_usize) };
        if answer == -1 { last_error() } else { 0 }
    };
    let child = in_child(|| i32::from([map(1), map(5)] != [0, 1]));
    report.check_eq(child.wait(), Exit(0), "...and mappings that can run");
    report.check_eq(shown_flags(&to) & 0xF, RULES as u64, "statfs shows the rules");
    let lines = read_to_string("/proc/mounts").expect("/proc/mounts");
    let line = lines.lines().find(|line| line.split(' ').nth(1) == Some(&to)).unwrap_or_default();
    report.check(line.contains(" rw,nosuid,nodev,noexec,relatime"), format_args!("so does the list: {line}"));
    drop(file);
    unmount(&to).expect("umount2");
}

fn check_own_mounts(report: &mut Report) {
    const UNSHARE: i64 = 272;
    const NEW_MOUNTS: usize = 0x2_0000;
    let [from, to] = ["from", "to"].map(|name| format!("{PLACE}/{name}"));
    let child = in_child(|| {
        raw_call(UNSHARE, [NEW_MOUNTS, 0, 0, 0]).expect("unshare");
        mount(&from, &to, "", SHOWS_DIRECTORY).expect("mount");
        i32::from(!Path::new(&format!("{to}/file")).exists())
    });
    report.check_eq(child.wait(), Exit(0), "a process can have mounts of its own");
    report.check(!Path::new(&format!("{to}/file")).exists(), "...which others do not see");
}

fn check_disk(report: &mut Report, name: &str) {
    const BYTES: usize = 0x8008_1272;
    const IOCTL: i64 = 16;
    let node = format!("/dev/{name}");
    let mut disk = File::open(&node).expect("the disk");
    let mut start = [0; 512];
    disk.read_exact(&mut start).expect("a sector");
    report.check(start[510..] == [0x55, 0xAA], "the first sector of a disk has its mark");
    let bytes = 0_u64;
    raw_call(IOCTL, [disk.as_raw_fd() as usize, BYTES, (&raw const bytes).addr(), 0]).expect("BLKGETSIZE64");
    let sectors = read_to_string(format!("/sys/block/{name}/size")).expect("size");
    // SAFETY: the kernel has written it.
    let bytes = unsafe { (&raw const bytes).read_volatile() };
    report.check_eq(Ok(bytes / 512), sectors.trim_end().parse(), "its size is that in /sys");
    let target = format!("{PLACE}/disk");
    create_dir_all(&target).expect("a directory");
    report.check_eq(mount(&node, &target, "ext2", READ_ONLY), Err(EINVAL), "a volume of another kind is refused");
    report.check_eq(mount(&node, &target, "vfat", READ_ONLY), Ok(0), "a disk can be mounted");
    let count = read_dir(&target).expect("the disk").count();
    report.check(count > 0 && is_listed(&target), format_args!("...with its {count} files"));
    report.check_eq(unmount(&target), Ok(0), "...and taken away");
    report.check_eq(read_dir(&target).expect("the directory").count(), 0, "...so that nothing is left");
}

pub fn lxmount(_: &[String]) -> i32 {
    let mut report = Report::new("LXMOUNT");
    _ = remove_dir_all(PLACE);
    create_dir_all(PLACE).expect(PLACE);
    if mount(PLACE, PLACE, "", SHOWS_DIRECTORY).is_err() {
        report.say("needs root, who can mount");
        return 0;
    }
    unmount(PLACE).expect("umount2");
    let places = ["/proc", "/dev", "/dev/shm", "/tmp", "/usr"];
    let volume = |path: &str| metadata(path).map(|directory| directory.dev()).ok();
    report.check_eq(
        places.map(is_listed),
        places.map(|path| volume(path) != volume("/")),
        "the list has what is mounted",
    );
    check_directories(&mut report);
    check_own_mounts(&mut report);
    check_rules(&mut report);
    let disks = read_dir("/sys/block").into_iter().flatten().flatten();
    let has_fat = |name: &String| {
        let mut start = [0; 512];
        let mut disk = File::open(format!("/dev/{name}")).ok()?;
        disk.read_exact(&mut start).ok()?;
        (start[82..87] == *b"FAT32").then_some(())
    };
    let name = disks.filter_map(|entry| entry.file_name().into_string().ok()).find(|name| has_fat(name).is_some());
    match name {
        Some(name) => check_disk(&mut report, &name),
        None => report.say("no disk with FAT32 is there"),
    }
    remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}
