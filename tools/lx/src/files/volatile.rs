use std::ffi::{CStr, OsString, c_char, c_int, c_ulong, c_void};
use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use crate::linux::Ending::Exit;
use crate::linux::{Map, in_child, result};
use crate::memory::MIB;
use crate::report::Report;

const SHARED: &str = "/dev/shm/lxvolatile";
const PLACE: &str = "/tmp/lxvolatile";
const EPERM: i32 = 1;
const EBUSY: i32 = 16;
const ENOSPC: i32 = 28;

unsafe extern "C" {
    #[link_name = "mount"]
    fn ask_mount(
        source: *const c_char,
        target: *const c_char,
        kind: *const c_char,
        flags: c_ulong,
        options: *const c_void,
    ) -> c_int;
    fn umount(target: *const c_char) -> c_int;
    fn statfs(path: *const c_char, out: *mut [u64; 15]) -> c_int;
}

fn space(path: &CStr) -> [u64; 15] {
    let mut out = [0; 15];
    // SAFETY: the kernel writes 120 bytes.
    result(unsafe { statfs(path.as_ptr(), &raw mut out) }).expect("statfs");
    out
}

fn check_shared_memory(report: &mut Report) {
    const LEN: usize = 20 * MIB;
    const IN_MEMORY: u64 = 0x0102_1994;
    let at = |name: &str| format!("{SHARED}/{name}");
    let is_for_everybody = fs::metadata("/dev/shm").is_ok_and(|status| status.mode() & 0o7777 == 0o1777);
    report.check(is_for_everybody, "everybody can use /dev/shm, and remove only what is their own");
    fs::create_dir(SHARED).expect(SHARED);
    let before = space(c"/dev/shm");
    report.check_eq(before[0], IN_MEMORY, "it is in memory");
    let bytes: Vec<u8> = (0..LEN).map(|at| (at ^ at >> 8 ^ at >> 16) as u8).collect();
    fs::write(at("large"), &bytes).expect("write");
    report.check(fs::read(at("large")).is_ok_and(|read| read == bytes), "a file there can have 20 MiB");
    let used = (before[3] - space(c"/dev/shm")[3]) * before[1];
    report.check((LEN as u64..LEN as u64 + 2 * MIB as u64).contains(&used), format_args!("...which take {used} bytes"));
    fs::set_permissions(at("large"), fs::Permissions::from_mode(0o666)).expect("chmod");
    fs::rename(at("large"), at("other")).expect("rename");
    symlink("other", at("link")).expect("symlink");
    let status = fs::metadata(at("link")).expect("stat");
    report.check_eq((status.len(), status.mode() & 0o777), (LEN as u64, 0o666), "it has rights, new names and links");
    let mut names: Vec<_> =
        fs::read_dir(SHARED).expect(SHARED).map(|entry| entry.expect("an entry").file_name()).collect();
    names.sort();
    report.check_eq(names, ["link", "other"].map(OsString::from).to_vec(), "...and is listed");
    let file = File::options().read(true).write(true).open(at("other")).expect("open");
    let map = Map::shared(file.as_fd(), LEN).expect("mmap");
    let child = in_child(|| {
        let file = File::options().read(true).write(true).open(at("other")).expect("open");
        Map::shared(file.as_fd(), LEN).expect("mmap").set(LEN - 1, 0x77_u8);
        0
    });
    report.check_eq((child.wait(), map.get::<u8>(LEN - 1)), (Exit(0), 0x77), "two programs share its memory");
    drop((map, file));
    fs::remove_dir_all(SHARED).expect(SHARED);
    let missing = before[3].saturating_sub(space(c"/dev/shm")[3]) * before[1];
    report.check(missing <= 64 << 10, format_args!("all of it is given back, up to {missing} bytes"));
}

fn mount(options: &CStr) -> Result<i32, i32> {
    let target = c"/tmp/lxvolatile/mount";
    // SAFETY: the kernel only reads.
    let answer = unsafe { ask_mount(c"none".as_ptr(), target.as_ptr(), c"tmpfs".as_ptr(), 0, options.as_ptr().cast()) };
    result(answer)
}

fn unmount() -> Result<i32, i32> {
    // SAFETY: the kernel only reads.
    result(unsafe { umount(c"/tmp/lxvolatile/mount".as_ptr()) })
}

fn check_mount(report: &mut Report) {
    let place = format!("{PLACE}/mount");
    fs::create_dir_all(&place).expect(PLACE);
    fs::write(format!("{place}/below"), "").expect("write");
    if mount(c"size=1m,mode=700") == Err(EPERM) {
        return report.say("only an administrator can mount a volume");
    }
    let is_empty = fs::read_dir(&place).is_ok_and(|mut entries| entries.next().is_none());
    let mode = fs::metadata(&place).map(|status| status.mode() & 0o7777).ok();
    report.check_eq(
        (is_empty, mode),
        (true, Some(0o700)),
        "a new volume is empty and has the rights that were asked for",
    );
    let mut file = File::create(format!("{place}/file")).expect("a file");
    let mut taken = 0;
    let refused = loop {
        match file.write(&[7; 4096]) {
            Ok(len) => taken += len,
            Err(error) => break error.raw_os_error(),
        }
    };
    let is_right = (MIB - MIB / 8..=MIB + MIB / 8).contains(&taken) && refused == Some(ENOSPC);
    report.check(is_right, format_args!("...and is full after {taken} bytes: {refused:?}"));
    report.check_eq(unmount(), Err(EBUSY), "nobody takes it away while a file is open");
    drop(file);
    let is_gone = unmount() == Ok(0) && fs::read_dir(&place).is_ok_and(|entries| entries.count() == 1);
    report.check(is_gone, "...and what was there before is there again");
}

pub fn lxvolatile(_: &[String]) -> i32 {
    let mut report = Report::new("LXVOLATILE");
    _ = fs::remove_dir_all(SHARED);
    _ = fs::remove_dir_all(PLACE);
    check_shared_memory(&mut report);
    check_mount(&mut report);
    fs::remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}
