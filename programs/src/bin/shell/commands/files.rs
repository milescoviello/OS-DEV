use alloc::format;
use alloc::vec::Vec;
use core::cmp::Reverse;

use documents::diff::apply;
use shell::format::{mode, short_size, time};
use shell::path;
use shell::quote::unmarked;
use ulib::Color::{self, *};
use ulib::files;
use ulib::system::*;

use super::super::words::{Words, lines, trim_end};
use super::Takes::*;
use super::network::text;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("ls", Anything, list),
    ("cat", Something, show),
    ("patch", Something, patch),
    ("hexdump", Something, show_bytes),
    ("find", Something, find),
    ("tree", Nothing, show_tree),
    ("mkdir", Something, make_directories),
    ("ln", Something, make_link),
    ("stat", Something, describe),
    ("cd", Anything, change_directory),
    ("pwd", Nothing, |shell, _| {
        let directory = shell.directory.clone();
        say!(shell, directory, "\n");
    }),
    ("rm", Something, remove),
    ("touch", Something, touch),
    ("cp", Something, |shell, rest| copy(shell, rest, "cp")),
    ("mv", Something, |shell, rest| copy(shell, rest, "mv")),
    ("edit", Something, edit),
    ("write", Something, write),
    ("basename", Something, base_name),
    ("dirname", Something, directory_name),
    ("file", Something, show_kinds),
    ("fiemap", Something, show_extents),
    ("fallocate", Something, punch_hole),
    ("bind", Something, bind_path),
    ("xattr", Something, labels),
];

pub fn name_color(name: &[u8]) -> Color {
    if name.ends_with(b"/") {
        return Blue;
    }
    let ending = name.iter().rposition(|&byte| byte == b'.').map_or(&b""[..], |dot| &name[dot + 1..]);
    match &ending.to_ascii_uppercase()[..] {
        b"ELF" | b"SH" => Lime,
        b"PNG" | b"JPG" | b"GIF" | b"BMP" | b"SVG" => Pink,
        b"ZIP" | b"GZ" | b"TGZ" | b"TAR" | b"PAK" | b"WAD" => Red,
        b"WAV" => Cyan,
        b"C" | b"H" | b"JS" => Yellow,
        b"NES" | b"GB" => Orange,
        _ => Green,
    }
}

#[derive(Clone, Copy, Default)]
struct Order {
    is_long: bool,
    has_short_sizes: bool,
    is_by_size: bool,
    is_by_time: bool,
    is_reversed: bool,
}

fn details(name: &[u8]) -> Option<statx> {
    let mut found = statx::empty();
    about(Name(name), &mut found).map(|_| found)
}

fn show_entry(shell: &mut Shell, name: &[u8], order: Order) {
    let found = if order.is_long { details(name) } else { None };
    if let Some(found) = &found {
        let size = if order.has_short_sizes { short_size(found.stx_size) } else { format!("{}", found.stx_size) };
        say!(
            shell,
            format!("{} {} ", mode(found.stx_mode), found.stx_nlink),
            " ".repeat(8_usize.saturating_sub(size.len()))
        );
        shell.write_in(Grey, format!("{size} {}  ", time(found.stx_mtime)));
    }
    if order.is_long && found.is_none() {
        say!(shell, name);
    } else {
        shell.write_in(name_color(name), name);
    }
    say!(shell, "\n");
}

fn list_directory(shell: &mut Shell, directory: Option<&[u8]>, order: Order) {
    const MOST_BYTES: usize = 8191;
    if directory.is_some_and(|directory| chdir(Name(directory)).is_none()) {
        shell.error("ls: no such directory: ");
        say!(shell, directory.unwrap_or_default(), "\n");
        shell.status = 1;
        return;
    }
    let text = files::list(MOST_BYTES);
    let first_word = |line| Words(line).0.split(|&byte| byte == b' ').next().filter(|name| !name.is_empty());
    if !(order.is_long || order.is_by_size || order.is_by_time || order.is_reversed) {
        for line in lines(&text) {
            let name = first_word(line).unwrap_or_default();
            shell.write_in(name_color(name), name);
            shell.write_in(Grey, &line[name.len()..]);
            say!(shell, "\n");
        }
    } else {
        let mut names: Vec<_> = lines(&text).filter_map(first_word).collect();
        if order.is_by_size || order.is_by_time {
            let key = |found: statx| if order.is_by_size { found.stx_size } else { found.stx_mtime };
            names.sort_by_cached_key(|name| Reverse(details(name).map_or(0, key)));
        }
        if order.is_reversed {
            names.reverse();
        }
        names.into_iter().for_each(|name| show_entry(shell, name, order));
    }
    if directory.is_some() {
        chdir(Name(&shell.directory));
    }
}

pub fn is_directory(shell: &Shell, path: &[u8]) -> bool {
    let is_directory = chdir(Name(path)).is_some();
    if is_directory {
        chdir(Name(&shell.directory));
    }
    is_directory
}

fn list(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let mut order = Order::default();
    let mut paths = Vec::new();
    while let Some(word) = words.marked() {
        let [b'-', flags @ ..] = word else {
            paths.push(unmarked(word));
            continue;
        };
        for flag in flags {
            match flag {
                b'l' => order.is_long = true,
                b'h' => order.has_short_sizes = true,
                b'S' => (order.is_by_size, order.is_by_time) = (true, false),
                b't' => (order.is_by_size, order.is_by_time) = (false, true),
                b'r' => order.is_reversed = true,
                _ => {}
            }
        }
    }
    if paths.is_empty() {
        return list_directory(shell, None, order);
    }
    for path in &paths {
        if is_directory(shell, path) {
            if paths.len() > 1 {
                say!(shell, path, ":\n");
            }
            list_directory(shell, Some(path), order);
        } else if files::read_start(path, 1).is_none() {
            shell.no_file("ls", path);
            shell.status = 1;
        } else if order.is_long {
            show_entry(shell, path, order);
        } else {
            say!(shell, path, "\n");
        }
    }
}

fn show(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    if words.is_empty() {
        say!(shell, "usage: cat <file>...\n");
    }
    while let Some(name) = words.next() {
        if let Some(text) = shell.read_or_complain("cat", &name) {
            say!(shell, text);
        }
    }
}

fn patch(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let (Some(name), Some(patch_name)) = (words.next(), words.next()) else {
        say!(shell, "usage: patch TARGET PATCHFILE  (apply a unified diff in place)\n");
        shell.status = 2;
        return;
    };
    let Some(text) = shell.read_or_complain("patch", &name) else { return };
    let Some(patch) = shell.read_or_complain("patch", &patch_name) else { return };
    shell.status = 1;
    match apply(&text, &patch) {
        None => say!(shell, "patch: a hunk does not match ", name, " -- not applied\n"),
        Some(text) if files::write(&name, &text) => {
            say!(shell, "patched ", name, "\n");
            shell.status = 0;
        }
        Some(_) => {
            shell.error("patch: write failed: ");
            say!(shell, name, "\n");
        }
    }
}

fn show_bytes(shell: &mut Shell, rest: &[u8]) {
    super::text::each_file(shell, "hexdump", Words(rest), |shell, bytes| {
        for (line, bytes) in bytes.chunks(8).enumerate() {
            let numbers: Vec<_> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            let shown = |&byte: &u8| if matches!(byte, b' '..=b'~') { byte } else { b'.' };
            shell.write_in(Grey, format!("{:08x}", line as u32 * 8));
            say!(shell, format!("  {:<25}", numbers.join(" ")));
            shell.write_in(Cyan, [&bytes.iter().map(shown).collect::<Vec<_>>()[..], b"\n"].concat());
        }
    });
}

fn show_paths(shell: &mut Shell, text: &[u8]) {
    let is_name_start = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/');
    for line in lines(text) {
        let (before, name) = line.split_at(line.iter().position(is_name_start).unwrap_or(line.len()));
        shell.write_in(Grey, before);
        shell.write_in(name_color(name), name);
        say!(shell, "\n");
    }
}

fn find(shell: &mut Shell, rest: &[u8]) {
    let wanted = unmarked(rest);
    let mut room = [0; 2047];
    match text(&mut room, |room| find_files(Name(&wanted), room)) {
        Some(found) if !found.is_empty() => show_paths(shell, found),
        _ if shell.is_captured() => {}
        _ => say!(shell, "(no matches)\n"),
    }
}

fn show_tree(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 2047];
    match text(&mut room, file_tree) {
        Some(found) if !found.is_empty() => show_paths(shell, found),
        _ => say!(shell, "(empty)\n"),
    }
}

fn make_directories(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let makes_parents = matches!(words.rest(), b"-p" | [b'-', b'p', b' ', ..]) && words.take(b"-p");
    if words.is_empty() {
        say!(shell, "usage: mkdir [-p] <dir>...\n");
    }
    while let Some(name) = words.next() {
        if makes_parents {
            let ends = (1..=name.len()).filter(|&end| name.get(end).is_none_or(|&byte| byte == b'/'));
            ends.for_each(|end| _ = make_directory(Name(&name[..end])));
        } else if make_directory(Name(&name)).is_some() {
            say!(shell, "created ", name, "/\n");
        } else {
            shell.error("mkdir: failed (exists?): ");
            say!(shell, name, "\n");
            shell.status = 1;
        }
    }
}

fn make_link(shell: &mut Shell, rest: &[u8]) {
    const USAGE: &str =
        "usage: ln [-s] <a> <b>   (-s: symlink b->a under /tmp or ext2; else a hard link, same ext2 /diskN mount)\n";
    let mut words = Words(rest);
    let is_symbolic = words.take(b"-s");
    let (Some(target), Some(name)) = (words.next(), words.next()) else { return say!(shell, USAGE) };
    let (is_made, problem) = if is_symbolic {
        let is_made = link(Name(&name), Name(&target)).is_some();
        (is_made, "ln: symlink failed (linkpath under /tmp or an ext2 /diskN mount)\n")
    } else {
        let is_made = second_name(Name(&target), Name(&name)).is_some();
        (is_made, "ln: hard link failed (both paths must be on the same ext2 /diskN mount)\n")
    };
    if !is_made {
        shell.error(problem);
        shell.status = 1;
    } else if !is_symbolic {
        say!(shell, name, " -> ", target, "\n");
    }
}

fn describe(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    let Some(found) = details(&name) else {
        shell.no_file("stat", &name);
        shell.status = 1;
        return;
    };
    let kind = match found.stx_mode & 0xF000 {
        0x4000 => "directory",
        0xA000 => "symlink",
        _ => "regular file",
    };
    let parts = [
        ("  File: ", [&name[..], b"\n"].concat()),
        ("  Type: ", format!("{kind}\n").into_bytes()),
        ("  Size: ", format!("{}", found.stx_size).into_bytes()),
        ("   Blocks: ", format!("{}", found.stx_blocks).into_bytes()),
        ("   Links: ", format!("{}\n", found.stx_nlink).into_bytes()),
        ("  Mode: 0", format!("{:03o}", found.stx_mode & 0o777).into_bytes()),
        ("   Mtime(epoch): ", format!("{}\n", found.stx_mtime).into_bytes()),
    ];
    for (label, value) in parts {
        shell.write_in(Cyan, label);
        say!(shell, value);
    }
}

fn change_directory(shell: &mut Shell, rest: &[u8]) {
    let path = unmarked(trim_end(Words(rest).rest()));
    if path == b"-" {
        if shell.previous_directory.is_empty() {
            say!(shell, "cd: no previous directory\n");
            shell.status = 1;
        } else if chdir(Name(&shell.previous_directory)).is_none() {
            say!(shell, "cd: previous directory gone\n");
            shell.status = 1;
        } else {
            core::mem::swap(&mut shell.directory, &mut shell.previous_directory);
            let directory = shell.directory.clone();
            say!(shell, directory, "\n");
        }
        return;
    }
    let path = if path.is_empty() { b"/".to_vec() } else { path };
    if chdir(Name(&path)).is_none() {
        say!(shell, "cd: no such directory\n");
        shell.status = 1;
        return;
    }
    let next = path::resolve(&shell.directory, &path);
    shell.previous_directory = core::mem::replace(&mut shell.directory, next);
}

fn remove(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let (mut has_name, mut is_forced) = (false, false);
    while let Some(name) = words.next() {
        if name == b"-f" {
            is_forced = true;
            continue;
        }
        has_name = true;
        if delete(Name(&name)).is_some() {
            say!(shell, "removed ", name, "\n");
        } else if !is_forced {
            shell.error("rm: no such file, or dir not empty: ");
            say!(shell, name, "\n");
            shell.status = 1;
        }
    }
    if !has_name && !is_forced {
        say!(shell, "usage: rm <file>...\n");
    }
}

fn touch(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    if words.is_empty() {
        say!(shell, "usage: touch <file>...\n");
    }
    while let Some(name) = words.next() {
        if files::read_start(&name, 1).is_some() {
            continue;
        }
        if files::write(&name, b"") {
            say!(shell, "created ", name, "\n");
        } else {
            say!(shell, "touch: failed: ", name, "\n");
            shell.status = 1;
        }
    }
}

fn inside(directory: &[u8], source: &[u8]) -> Vec<u8> {
    let separator: &[u8] = if directory.ends_with(b"/") || directory.is_empty() { b"" } else { b"/" };
    [directory, separator, path::file_name(source)].concat()
}

fn copy_many(shell: &mut Shell, words: Words, command: &str) {
    let mut words = words;
    let mut names: Vec<_> = core::iter::from_fn(|| words.next()).collect();
    let directory = names.pop().unwrap_or_default();
    if !is_directory(shell, &directory) {
        say!(shell, command, ": target is not a directory: ", directory, "\n");
        shell.status = 1;
        return;
    }
    for source in names {
        let Some(text) = shell.read(&source) else {
            say!(shell, command, ": no such file: ", source, "\n");
            continue;
        };
        let target = inside(&directory, &source);
        if !files::write(&target, &text) {
            say!(shell, command, ": write failed: ", target, "\n");
            shell.status = 1;
            continue;
        }
        if command == "mv" {
            delete(Name(&source));
        }
        say!(shell, if command == "mv" { "moved " } else { "copied " }, source, " -> ", target, "\n");
    }
}

fn copy(shell: &mut Shell, rest: &[u8], command: &str) {
    const LARGEST: usize = 32 << 20;
    let mut words = Words(rest);
    let mut others = words;
    if core::iter::from_fn(|| others.marked()).nth(2).is_some() {
        return copy_many(shell, words, command);
    }
    let is_move = command == "mv";
    let source = words.next().unwrap_or_default();
    let target = unmarked(words.rest());
    if source.is_empty() || target.is_empty() {
        return say!(shell, "usage: ", command, " <src> <dst>\n");
    }
    let is_renamed = |target: &[u8]| is_move && source != target && rename(Name(&source), Name(target)).is_some();
    if is_directory(shell, &source) {
        if is_renamed(&target) {
            say!(shell, "moved ", source, " -> ", target, "\n");
        } else {
            const PROBLEM: &str = " is a directory (cp/mv -r unsupported; rename only within an ext2 mount)\n";
            say!(shell, command, ": ", source, PROBLEM);
            shell.status = 1;
        }
        return;
    }
    let Some(text) = files::read_start(&source, LARGEST) else { return say!(shell, "no such file\n") };
    if text.len() == LARGEST {
        return say!(shell, "cp/mv: file too large to copy\n");
    }
    let target = if is_directory(shell, &target) { inside(&target, &source) } else { target };
    if !is_renamed(&target) {
        if !files::write(&target, &text) {
            return say!(shell, "write failed\n");
        }
        if is_move && source != target {
            delete(Name(&source));
        }
    }
    say!(shell, if is_move { "moved " } else { "copied " }, source, " -> ", target, "\n");
}

fn edit(shell: &mut Shell, name: &[u8]) {
    const LONGEST_LINE: usize = 128;
    let name = unmarked(name);
    shell.write_in(Grey, "-- editor: type lines, '.' on its own line to save --\n");
    let mut text = Vec::new();
    loop {
        shell.write_in(Cyan, "> ");
        let mut room = [0; LONGEST_LINE];
        let line = ulib::console::read_line(&mut room);
        if line == b"." {
            break;
        }
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    if files::write(&name, &text) {
        shell.write_in(Lime, [b"saved ", &name[..]].concat());
        say!(shell, "\n");
    } else {
        shell.error("edit: write failed\n");
    }
}

fn write(shell: &mut Shell, rest: &[u8]) {
    let (name, text) = rest.split_at(rest.iter().position(|&byte| byte == b' ').unwrap_or(rest.len()));
    let name = unmarked(name);
    if files::write(&name, &unmarked(text.strip_prefix(b" ").unwrap_or(text))) {
        say!(shell, "wrote ", name, "\n");
    } else {
        say!(shell, "write: failed\n");
    }
}

fn base_name(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let mut path = words.next().unwrap_or_default();
    while path.len() > 1 && path.ends_with(b"/") {
        path.pop();
    }
    let name = path::file_name(&path);
    let ending = words.next().unwrap_or_default();
    let short = name.strip_suffix(&ending[..]).filter(|short| !short.is_empty());
    say!(shell, "  ", short.unwrap_or(name), "\n");
}

fn directory_name(shell: &mut Shell, rest: &[u8]) {
    let path = Words(rest).next().unwrap_or_default();
    let directory = match path.iter().rposition(|&byte| byte == b'/') {
        None => b".",
        Some(0) => b"/",
        Some(end) => &path[..end],
    };
    say!(shell, "  ", directory, "\n");
}

fn kind(start: &[u8]) -> &'static str {
    const KINDS: [(&[u8], &str); 7] = [
        (b"\x89PNG", "PNG image"),
        (b"GIF8", "GIF image"),
        (b"\xFF\xD8\xFF", "JPEG image"),
        (b"BM", "BMP image"),
        (b"<SVG", "SVG image"),
        (b"\x1F\x8B", "gzip compressed data"),
        (b"PK\x03\x04", "Zip archive"),
    ];
    const CORE: u8 = 4;
    let is_kind = |mark: &[u8]| {
        start.starts_with(mark)
            || mark == b"<SVG" && start.get(..4).is_some_and(|start| start.eq_ignore_ascii_case(mark))
    };
    let known = KINDS.into_iter().find(|(mark, _)| is_kind(mark));
    let is_text = |byte: &u8| matches!(byte, b'\n' | b'\r' | b'\t' | b' '..=b'~');
    if let Some((_, name)) = known {
        name
    } else if start.get(257..262) == Some(b"ustar") {
        "tar archive"
    } else if start.starts_with(b"\x7FELF") && start.len() >= 18 {
        if start[16] == CORE { "ELF core dump" } else { "ELF executable" }
    } else if start.iter().all(is_text) {
        "ASCII text"
    } else {
        "data"
    }
}

fn show_kinds(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    if words.is_empty() {
        say!(shell, "usage: file <name>...\n");
    }
    while let Some(name) = words.next() {
        if let Some(start) = files::read_start(&name, 512) {
            say!(shell, name, ": ", kind(&start), "\n");
        } else {
            say!(shell, name, ": no such file\n");
            shell.status = 1;
        }
    }
}

fn show_extents(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    let mut extents = [fiemap_extent::empty(); 16];
    let count = if name.is_empty() { None } else { extents_of(Name(&name), &mut extents, 16) };
    let Some(count) = count else {
        say!(shell, "fiemap: not an ext2-mount file (try /disk2/FILE), or absent\n");
        shell.status = 1;
        return;
    };
    say!(shell, name, format!(": {count} extent{}\n", if count == 1 { "" } else { "s" }));
    for extent in extents.iter().take(count as usize) {
        let end = if extent.fe_flags & FIEMAP_EXTENT_LAST != 0 { "  [last]\n" } else { "\n" };
        let [logical, physical, length] = [extent.fe_logical, extent.fe_physical, extent.fe_length];
        say!(shell, format!("  logical {logical}  physical {physical}  length {length}{end}"));
    }
}

fn punch_hole(shell: &mut Shell, rest: &[u8]) {
    const USAGE: &str = "usage: fallocate punch <path> <offset> <len>\n";
    let mut words = Words(rest);
    if !words.take(b"punch ") {
        return say!(shell, USAGE);
    }
    let name = words.next().unwrap_or_default();
    let (start, len) = (words.digits().unwrap_or(0) as u64, words.digits().unwrap_or(0) as u64);
    if name.is_empty() || len == 0 {
        return say!(shell, USAGE);
    }
    match allocate(Name(&name), FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE, start, len) {
        Some(count) => say!(shell, format!("punched {count} block{} (hole)\n", if count == 1 { "" } else { "s" })),
        None => {
            shell.error("fallocate: failed (ext2 /diskN file only)\n");
            shell.status = 1;
        }
    }
}

fn bind_path(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let (Some(from), Some(to)) = (words.next(), words.next()) else {
        return say!(shell, "usage: bind <from> <to>   (both absolute; e.g. bind /tmp /scratch)\n");
    };
    if bind(Name(&from), Name(&to)).is_some() {
        say!(shell, "bound ", to, " -> ", from, "\n");
    } else {
        say!(shell, "bind: failed (absolute paths only, table full?)\n");
        shell.status = 1;
    }
}

fn labels(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let command = words.marked().unwrap_or_default();
    let path = words.marked().unwrap_or_default();
    let mut room = [0; 511];
    let path = Name(path);
    let result = match command {
        _ if path.0.is_empty() => None,
        b"list" => Some(match text(&mut room, |room| label_names(path, room)) {
            Some([]) => Ok(b"(no attributes)\n".to_vec()),
            Some(names) => {
                let names = names.split(|&byte| byte == 0).take_while(|name| !name.is_empty());
                Ok(names.flat_map(|name| [name, b"\n"]).collect::<Vec<_>>().concat())
            }
            None => Err("xattr: not an ext2 file (or no EA region)\n"),
        }),
        b"get" => {
            let name = words.marked().unwrap_or_default();
            let value = text(&mut room, |room| label(path, Name(name), room));
            Some(value.map(|value| [value, b"\n"].concat()).ok_or("xattr: not found\n"))
        }
        b"set" => {
            const PROBLEM: &str = "xattr: set failed (needs an ext2 256-byte-inode file; name=user.* ; small value)\n";
            let name = words.marked().unwrap_or_default();
            Some(set_label(path, Name(name), words.rest()).map(|_| b"xattr set\n".to_vec()).ok_or(PROBLEM))
        }
        b"rm" | b"remove" => {
            let removed = remove_label(path, Name(words.marked().unwrap_or_default()));
            Some(removed.map(|_| b"xattr removed\n".to_vec()).ok_or("xattr: remove failed (not found?)\n"))
        }
        _ => None,
    };
    match result {
        Some(Ok(text)) => say!(shell, text),
        Some(Err(problem)) => {
            say!(shell, problem);
            shell.status = 1;
        }
        None => say!(shell, "usage: xattr get|set|rm|list PATH [user.NAME [VALUE]]\n"),
    }
}
