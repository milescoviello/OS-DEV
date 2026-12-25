use super::{Kind, Result, Status, list, make_link, read_at, remove, resize, status, write};
use crate::log;

const FILE: &[u8] = b"/tmp/check.txt";
const LINK: &[u8] = b"/tmp/check.link";

fn holds(name: &[u8], offset: u64, content: &[u8]) -> bool {
    let mut out = [0; 64];
    read_at(name, offset, &mut out).is_ok_and(|len| out[..len] == *content)
}

fn is(name: &[u8], kind: Kind) -> bool {
    status(name, false).is_ok_and(|(status, _)| status.mode & Status::KIND == Status::new(kind, 0).mode)
}

fn check_memory() -> Result<bool> {
    write(FILE, b"0123456789")?;
    let mut works = holds(FILE, 0, b"0123456789") && holds(FILE, 7, b"789") && holds(FILE, 10, b"");
    works &= resize(FILE, 5).is_ok() && make_link(LINK, FILE).is_ok();
    works &= holds(FILE, 0, b"01234") && holds(LINK, 1, b"1234") && is(LINK, Kind::Link);
    let mut is_listed = false;
    list(b"/tmp", &mut |entry| {
        is_listed |= entry.name == b"check.txt" && entry.size == 5;
        true
    })?;
    remove(FILE)?;
    works &= is_listed && !holds(LINK, 0, b"01234") && status(FILE, true).is_err();
    remove(LINK)?;
    Ok(works)
}

fn check_system() -> bool {
    let mut out = [0; 16];
    let mut reads = |name, offset| read_at(name, offset, &mut out).ok();
    let is_stream = reads(b"/dev/urandom", 4096) == Some(16) && reads(b"/dev/null", 0) == Some(0);
    let has_text = reads(b"/proc/meminfo", 0) == Some(16) && reads(b"/proc/meminfo", 1 << 20) == Some(0);
    let is_missing =
        [&b"/dev/missing"[..], b"/proc/missing", b"/disk9/missing"].iter().all(|name| status(name, true).is_err());
    is_stream
        && has_text
        && is_missing
        && is(b"/proc/meminfo", Kind::File)
        && is(b"/dev/null", Kind::Device)
        && is(b"/proc", Kind::Directory)
        && is(b"/", Kind::Directory)
}

pub fn run() {
    let shown = |works| if works { "ok" } else { "FAIL" };
    log!("[ {} ] files: /tmp keeps, cuts, links, lists and removes files", shown(check_memory() == Ok(true)));
    log!("[ {} ] files: /proc and /dev say what they hold, and devices are streams", shown(check_system()));
}
