use std::fs::{File, Permissions, create_dir, metadata, read_to_string, set_permissions};
use std::net::TcpListener;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;
use crate::waits::raw_call;

const FOLDER: &str = "/tmp/lxusers";
const USER: u32 = 1000;
const OTHER: u32 = 2000;
const GROUP: u32 = 100;

const SETUID: i64 = 105;
const SETGROUPS: i64 = 116;
const SETRESUID: i64 = 117;
const GETRESUID: i64 = 118;
const SETRESGID: i64 = 119;
const PRCTL: i64 = 157;

fn become_user(user: u32) {
    let groups = [GROUP];
    raw_call(SETGROUPS, [1, groups.as_ptr().addr(), 0, 0]).expect("setgroups");
    raw_call(SETRESGID, [user as usize; 4]).expect("setresgid");
    raw_call(SETRESUID, [user as usize; 4]).expect("setresuid");
}

fn users() -> [u32; 3] {
    let mut ids = [9; 3];
    let places = ids.each_mut().map(|id| std::ptr::from_mut(id).addr());
    raw_call(GETRESUID, [places[0], places[1], places[2], 0]).expect("getresuid");
    ids
}

fn place(name: &str) -> String {
    format!("{FOLDER}/{name}")
}

fn error_of<T>(result: std::io::Result<T>) -> Option<i32> {
    result.err().and_then(|error| error.raw_os_error())
}

fn as_user(report: &mut Report, user: u32, run: impl FnOnce(&mut Report)) {
    let child = in_child(|| {
        let mut report = Report::new("LXUSERS");
        become_user(user);
        run(&mut report);
        report.failures.min(100) as i32
    });
    match child.wait() {
        Exit(failures) => report.failures += failures as u32,
        ending => report.fail(format_args!("the child of user {user}: {ending:?}")),
    }
}

fn prepare() {
    _ = std::fs::remove_dir_all(FOLDER);
    create_dir(FOLDER).expect(FOLDER);
    let write = |name: &str, mode: u32, owner: u32| {
        std::fs::write(place(name), name).expect("a file");
        chown(place(name), Some(owner), Some(owner)).expect("chown");
        set_permissions(place(name), Permissions::from_mode(mode)).expect("chmod");
    };
    let make = |name: &str, mode: u32, owner: u32| {
        create_dir(place(name)).expect("a directory");
        chown(place(name), Some(owner), Some(owner)).expect("chown");
        set_permissions(place(name), Permissions::from_mode(mode)).expect("chmod");
    };
    set_permissions(FOLDER, Permissions::from_mode(0o755)).expect("chmod");
    write("public", 0o644, 0);
    write("secret", 0o600, 0);
    write("of-group", 0o640, 0);
    chown(place("of-group"), None, Some(GROUP)).expect("chown");
    make("closed", 0o700, 0);
    write("closed/file", 0o644, 0);
    make("own", 0o755, USER);
    make("shared", 0o1777, 0);
    write("shared/of-root", 0o666, 0);
    symlink(place("closed/file"), place("own/link")).expect("a link");
}

fn check_files(report: &mut Report) {
    let read = |name: &str| error_of(File::open(place(name)));
    let write = |name: &str| error_of(File::options().write(true).open(place(name)));
    let create = |name: &str| error_of(File::create_new(place(name)));
    report.check_eq((read("public"), write("public")), (None, Some(EACCES)), "a user reads what is public");
    report.check_eq((read("secret"), write("secret")), (Some(EACCES), Some(EACCES)), "...not what is secret");
    report.check_eq((read("of-group"), write("of-group")), (None, Some(EACCES)), "...and what a group shares");
    report.check_eq(
        (read("closed/file"), read("own/link"), error_of(metadata(place("closed/file")))),
        (Some(EACCES), Some(EACCES), Some(EACCES)),
        "a closed directory hides its files, behind a link too",
    );
    report.check_eq((create("new"), create("own/new")), (Some(EACCES), None), "files are made where a user may write");
    let new = metadata(place("own/new")).expect("the new file");
    report.check_eq((new.uid(), new.gid()), (USER, USER), "...and belong to that user");
    let remove = |name: &str| error_of(std::fs::remove_file(place(name)));
    report.check_eq((remove("public"), remove("own/new")), (Some(EACCES), None), "...who can remove them");
    report.check_eq(remove("shared/of-root"), Some(EPERM), "a shared directory keeps the files of others");
    let rename = std::fs::rename(place("shared/of-root"), place("own/taken"));
    report.check_eq(error_of(rename), Some(EPERM), "...also from being moved away");
    let mode = set_permissions(place("public"), Permissions::from_mode(0o666));
    report.check_eq(error_of(mode), Some(EPERM), "only an owner changes permissions");
    report.check_eq(error_of(chown(place("own"), Some(OTHER), None)), Some(EPERM), "...and nobody gives files away");
    report.check_eq(error_of(chown(place("own"), None, Some(GROUP))), None, "...but to an own group");
    report.check_eq(create("own/again"), None, "another file");
    let linked = std::fs::hard_link(place("own/again"), place("new"));
    report.check_eq(error_of(linked), Some(EACCES), "no name is made where a user may not write");
}

fn check_programs(report: &mut Report, parent: i32) {
    report.check_eq(users(), [USER; 3], "a program becomes a user");
    report.check_eq(raw_call(SETUID, [0; 4]), Err(EPERM), "...and never root again");
    report.check_eq(Child(parent).signal(0), Err(EPERM), "a user does not signal the programs of root");
    let environment = File::open(format!("/proc/{parent}/environ"));
    report.check_eq(error_of(environment), Some(EACCES), "...or read their variables");
    let status = read_to_string("/proc/self/status").expect("status");
    let line = format!("Uid:\t{USER}\t{USER}\t{USER}\t{USER}");
    report.check(status.lines().any(|own| own == line), "/proc/self/status has the user");
    report.check_eq(metadata(format!("/proc/{parent}")).map(|of| of.uid()).ok(), Some(0), "/proc shows whose they are");
}

pub fn start(program: &str, user: u32, never_gains: bool) -> Option<String> {
    const NEVER_GAIN: usize = 38;
    let mut command = Command::new(program);
    command.args(["lxusers", "named"]);
    // SAFETY: the calls only change the child.
    unsafe {
        command.pre_exec(move || {
            become_user(user);
            if never_gains {
                raw_call(PRCTL, [NEVER_GAIN, 1, 0, 0]).expect("prctl");
            }
            Ok(())
        })
    };
    let output = command.output().ok().filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

fn check_marked_program(report: &mut Report) {
    let program = place("program");
    std::fs::copy(std::env::current_exe().expect("/proc/self/exe"), &program).expect("a copy");
    chown(&program, Some(USER), Some(USER)).expect("chown");
    set_permissions(&program, Permissions::from_mode(0o4755)).expect("chmod");
    let told = |ids: [u32; 3]| Some(format!("{ids:?}"));
    report.check_eq(start(&program, OTHER, false), told([OTHER, USER, USER]), "a marked program runs as its owner");
    report.check_eq(start(&program, OTHER, true), told([OTHER; 3]), "...unless the user gave that up");
    set_permissions(&program, Permissions::from_mode(0o744)).expect("chmod");
    report.check_eq(start(&program, OTHER, false), None, "a user cannot run what is only for its owner");
}

fn check_capabilities(report: &mut Report) {
    const GET: i64 = 125;
    const SET: i64 = 126;
    const KEEP: usize = 8;
    const VERSION: i32 = 0x2008_0522;
    const SET_GROUPS: i32 = 1 << 6;
    let get = || {
        let (head, mut sets) = ([VERSION, 0], [0_i32; 6]);
        raw_call(GET, [(&raw const head).addr(), (&raw mut sets).addr(), 0, 0]).expect("capget");
        // SAFETY: the kernel has written them.
        unsafe { (&raw const sets).read_volatile() }
    };
    let child = in_child(|| {
        let has_all = get()[0] & SET_GROUPS != 0;
        raw_call(PRCTL, [KEEP, 1, 0, 0]).expect("prctl");
        raw_call(SETRESUID, [USER as usize; 4]).expect("setresuid");
        let is_off = get()[0] == 0 && raw_call(SETRESGID, [USER as usize; 4]) == Err(EPERM);
        let (head, sets) = ([VERSION, 0], [SET_GROUPS, SET_GROUPS, 0, 0, 0, 0]);
        raw_call(SET, [(&raw const head).addr(), (&raw const sets).addr(), 0, 0]).expect("capset");
        let is_on = raw_call(SETRESGID, [USER as usize; 4]) == Ok(0);
        let more = [-1, -1, 0, 0, 0, 0];
        let is_refused = raw_call(SET, [(&raw const head).addr(), (&raw const more).addr(), 0, 0]) == Err(EPERM);
        i32::from([has_all, is_off, is_on, is_refused].contains(&false))
    });
    report.check_eq(child.wait(), Exit(0), "a user keeps the capabilities of root that it asks for");
}

fn check_tool(report: &mut Report) {
    let output = Command::new("setpriv").args(["--reuid", "1000", "--regid", "1000", "--clear-groups", "id"]).output();
    if let Ok(output) = output {
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        report.check(text.starts_with("uid=1000"), format_args!("setpriv starts a program as a user: {text:?}"));
    }
}

fn check_for_a_while(report: &mut Report) {
    const KEEP: usize = u32::MAX as usize;
    let child = in_child(|| {
        raw_call(SETRESUID, [KEEP, USER as usize, KEEP, 0]).expect("seteuid");
        let is_refused = File::open(place("secret")).is_err();
        raw_call(SETRESUID, [KEEP, 0, KEEP, 0]).expect("seteuid");
        i32::from(!is_refused || File::open(place("secret")).is_err())
    });
    report.check_eq(child.wait(), Exit(0), "root acts as a user for a while");
}

fn check_root(report: &mut Report) {
    const CHROOT: i64 = 161;
    let jail = place("jail");
    create_dir(&jail).expect("a directory");
    std::fs::write(format!("{jail}/inside"), "in").expect("a file");
    symlink("/inside", format!("{jail}/link")).expect("a link");
    let path = std::ffi::CString::new(jail).expect("a path");
    let child = in_child(|| {
        raw_call(CHROOT, [path.as_ptr().addr(), 0, 0, 0]).expect("chroot");
        std::env::set_current_dir("/").expect("chdir");
        let read = |path: &str| read_to_string(path).unwrap_or_default();
        let is_in = ["/inside", "/link", "../../inside", "/../inside"].map(|path| read(path) == "in");
        let is_out = Path::new(FOLDER).exists();
        let directory = std::env::current_dir().expect("getcwd");
        i32::from(is_in.contains(&false) || is_out || directory != Path::new("/"))
    });
    report.check_eq(child.wait(), Exit(0), "a program can get another root, and does not leave it");
}

pub fn lxusers(arguments: &[String]) -> i32 {
    if arguments.first().is_some_and(|word| word == "named") {
        print!("{:?}", users());
        return 0;
    }
    let mut report = Report::new("LXUSERS");
    if users() != [0; 3] {
        report.say("needs root, who can become everyone");
        return 0;
    }
    prepare();
    let parent = std::process::id() as i32;
    as_user(&mut report, USER, check_files);
    as_user(&mut report, USER, |report| {
        check_programs(report, parent);
        let first = read_to_string("/proc/sys/net/ipv4/ip_unprivileged_port_start");
        if first.map_or(1024, |first| first.trim_end().parse().unwrap_or(0)) > 81 {
            let port = TcpListener::bind("127.0.0.1:81");
            report.check_eq(error_of(port), Some(EACCES), "the first ports are for root");
        }
    });
    check_for_a_while(&mut report);
    check_root(&mut report);
    check_capabilities(&mut report);
    check_tool(&mut report);
    check_marked_program(&mut report);
    report.check(Path::new(FOLDER).is_dir() && std::fs::remove_dir_all(FOLDER).is_ok(), "root removes all of it");
    report.finish()
}
