use std::ffi::CString;
use std::fs::{File, OpenOptions, create_dir_all, exists, read_to_string, write};
use std::io::{Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::process::Command;

use crate::linux::{EBUSY, EINVAL};
use crate::report::Report;
use crate::waits::raw_call;

const PLACE: &str = "/tmp/lxdisk";

fn open(disk: &str) -> Result<File, i32> {
    let opened = OpenOptions::new().read(true).write(true).open(disk);
    opened.map_err(|error| error.raw_os_error().unwrap_or(0))
}

fn mount(disk: &str) -> Result<i32, i32> {
    const MOUNT: i64 = 165;
    let [disk, place, kind] = [disk, PLACE, "ext2"].map(|text| CString::new(text).expect("a path"));
    raw_call(MOUNT, [disk.as_ptr().addr(), place.as_ptr().addr(), kind.as_ptr().addr(), 0])
}

fn unmount() -> Result<i32, i32> {
    const UNMOUNT: i64 = 166;
    let place = CString::new(PLACE).expect("a path");
    raw_call(UNMOUNT, [place.as_ptr().addr(), 0, 0, 0])
}

fn succeeds(program: &str, arguments: &[&str], disk: &str) -> bool {
    let output = Command::new(program).args(arguments).arg(disk).output();
    output.is_ok_and(|output| {
        if !output.status.success() {
            println!(
                "{program}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        output.status.success()
    })
}

fn makes_volume(disk: &str) -> bool {
    succeeds("mke2fs", &["-F", "-q", "-b", "4096", "-O", "^resize_inode,^dir_index,^ext_attr,^has_journal"], disk)
}

fn check_bytes(report: &mut Report, disk: &str) {
    const IS_READ_ONLY: usize = 0x125E;
    const IOCTL: i64 = 16;
    let text = b"over the edge of a sector";
    let mut file = open(disk).expect(disk);
    let mut answer = 1_i32;
    raw_call(IOCTL, [file.as_raw_fd() as usize, IS_READ_ONLY, (&raw mut answer).addr(), 0]).expect("BLKROGET");
    let size = file.seek(SeekFrom::End(0)).expect("the size of the disk");
    let mut found = [0; 25];
    let is_kept = file.write_all_at(text, 1000).is_ok()
        && file.sync_all().is_ok()
        && file.read_exact_at(&mut found, 1000).is_ok()
        && &found == text;
    report.check_eq((answer, is_kept), (0, true), "a disk keeps what is written to it");
    let at_the_end = [file.write_at(text, size - 10).ok(), file.write_at(text, size).ok()];
    report.check_eq(at_the_end, [Some(10), None], "...up to its end");
}

/// All that is on the disk is lost, so its path has to be given.
pub fn lxdisk(arguments: &[String]) -> i32 {
    let mut report = Report::new("LXDISK");
    let Some(disk) = arguments.first() else {
        report.say(format_args!("needs the path of a disk that nobody uses"));
        return report.finish();
    };
    create_dir_all(PLACE).expect(PLACE);
    check_bytes(&mut report, disk);
    report.check_eq(mount(disk), Err(EINVAL), "a disk without a volume is not mounted");
    report.check(makes_volume(disk), "mke2fs makes a volume");
    report.check_eq(mount(disk), Ok(0), "...that can be mounted");
    let file = format!("{PLACE}/file");
    write(&file, vec![7; 100_000]).expect("a file on the new volume");
    report.check_eq(open(disk).err(), Some(EBUSY), "nobody writes to the disk of a mounted volume");
    report.check_eq(unmount(), Ok(0), "it is unmounted");
    report.check(succeeds("e2fsck", &["-f", "-n"], disk), "e2fsck finds no damage on it");
    report.check(makes_volume(disk), "a new volume takes the place of the old one");
    report.check_eq((mount(disk), exists(&file).ok()), (Ok(0), Some(false)), "...without the old file");
    unmount().expect("umount");
    let mounts = read_to_string("/proc/mounts").expect("/proc/mounts");
    let root = mounts.lines().find(|line| line.split(' ').nth(1) == Some("/")).and_then(|line| line.split(' ').next());
    let root = root.filter(|root| root.starts_with("/dev/")).map(|root| open(root).err());
    report.check(matches!(root, None | Some(Some(EBUSY))), format_args!("nobody writes to the root's disk: {root:?}"));
    report.finish()
}
