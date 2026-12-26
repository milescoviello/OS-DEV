use std::fs::{File, remove_file, rename, write};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

use super::PAGE;
use crate::linux::{Map, PRIVATE, READ};
use crate::report::Report;

fn mapped(path: &str) -> Option<Map> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len() as usize;
    Map::new(len, READ, PRIVATE, Some((file.as_fd(), 0))).ok()
}

pub fn lxfmap(_: &[String]) -> i32 {
    const PATH: &str = "/tmp/lxfmap.bin";
    let mut report = Report::new("LXFMAP");
    let bytes: Vec<u8> = (0..4 * PAGE).map(|at| 0x10 + (at / PAGE) as u8).collect();
    write(PATH, bytes).expect(PATH);
    let file = File::open(PATH).expect(PATH);
    let map = Map::new(PAGE, READ, PRIVATE, Some((file.as_fd(), 2 * PAGE))).expect("a mapping at an offset");
    report.check(map.holds(0x12), "a mapping at offset 8192 shows the third page of the file");
    remove_file(PATH).expect(PATH);
    report.finish()
}

fn hash(map: &Map) -> u64 {
    let start = 0xCBF2_9CE4_8422_2325 ^ map.len as u64;
    (0..map.len).fold(start, |hash, at| (hash ^ u64::from(map.get::<u8>(at))).wrapping_mul(0x100_0000_01B3))
}

/// The build writes a line with length, hash and path for each file. The guest compares its own view with it.
const MANIFEST: &str = "/lxmapcmp.manifest";

fn compare_with_manifest(report: &mut Report, longest: usize) {
    let lines = std::fs::read_to_string(MANIFEST).expect(MANIFEST);
    for line in lines.lines() {
        let mut parts = line.split(' ');
        let (Some(Ok(len)), Some(hashed), Some(path)) = (parts.next().map(str::parse), parts.next(), parts.next())
        else {
            report.fail(format_args!("the line {line:?}"));
            continue;
        };
        if len <= longest {
            let found = mapped(path).map(|map| (map.len, hash(&map).to_string()));
            report.check_eq(found, Some((len, hashed.into())), format_args!("{path} is as the host saw it"));
        }
    }
}

fn compare_with_reads(report: &mut Report, path: &str, is_backwards: bool) {
    const AT_ONCE: usize = 1 << 20;
    let (Some(map), Ok(file)) = (mapped(path), File::open(path)) else { return };
    let mut starts: Vec<usize> = (0..map.len).step_by(AT_ONCE).collect();
    if is_backwards {
        starts.reverse();
    }
    let mut bytes = vec![0; AT_ONCE];
    let wrong = starts.into_iter().find_map(|start| {
        let bytes = &mut bytes[..AT_ONCE.min(map.len - start)];
        file.read_exact_at(bytes, start as u64).expect("pread");
        bytes.iter().zip(start..).find(|&(&byte, at)| byte != map.get(at)).map(|(_, at)| at)
    });
    let direction = if is_backwards { "backwards" } else { "forwards" };
    report.check_eq(wrong, None, format_args!("{path} mapped and read {direction} is the same"));
}

pub fn lxmapcmp(arguments: &[String]) -> i32 {
    let mut report = Report::new("LXMAPCMP");
    match arguments {
        [option, files @ ..] if option == "--gen" => {
            for file in files {
                let (name, path) = file.split_once('=').unwrap_or((file, file));
                if let Some(map) = mapped(path) {
                    println!("{} {} {name}", map.len, hash(&map));
                }
            }
            return 0;
        }
        [option, longest] if option == "--small" => {
            compare_with_manifest(&mut report, longest.parse().expect("a number of bytes"));
        }
        _ => {
            for path in ["/usr/lib64/firefox/libxul.so", "/usr/lib64/libgtk-3.so.0", "/usr/lib64/libc.so.6"] {
                compare_with_reads(&mut report, path, false);
                compare_with_reads(&mut report, path, true);
            }
            compare_with_manifest(&mut report, usize::MAX);
        }
    }
    report.finish()
}

/// An editor writes a file, writes it again shorter, and puts a new one in its place.
pub fn lxwrite(arguments: &[String]) -> i32 {
    let mut report = Report::new("LXWRITE");
    let folder = Path::new(arguments.first().map_or("/tmp", String::as_str));
    let [path, new] = ["OSDEV-LXWRITE.txt", "OSDEV-LXWRITE.tmp"].map(|name| folder.join(name));
    let put = |path: &Path, text: &str| {
        let mut file = File::create(path)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    };
    let holds = |text: &str| std::fs::read_to_string(&path).is_ok_and(|found| found == text);
    let long = "line one\nline two\nline three, longer than what replaces it\n";
    report.check(put(&path, long).is_ok() && holds(long), "a new file reads back");
    report.check(put(&path, "short\n").is_ok() && holds("short\n"), "a shorter text leaves nothing of the old one");
    let is_moved = put(&new, "renamed\n").and_then(|()| rename(&new, &path)).is_ok();
    report.check(is_moved && holds("renamed\n") && !new.exists(), "a file renamed over it takes its place");
    report.check(remove_file(&path).is_ok() && !path.exists(), "it is gone after unlink");
    report.finish()
}
