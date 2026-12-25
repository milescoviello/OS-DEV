use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ulib::Color::{self, *};
use ulib::system::*;
use ulib::{files, poll_key, process, sleep_ms};

use super::super::words::{Words, lines};
use super::Takes::*;
use super::network::text;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("ps", Nothing, show_tasks),
    ("history", Nothing, show_history),
    ("df", Nothing, show_disk_space),
    ("lspci", Nothing, show_devices),
    ("lsblk", Nothing, show_disks),
    ("mount", Nothing, show_volumes),
    ("losetup", Something, mount_file),
    ("dmesg", Nothing, show_log),
    ("measure", Nothing, |shell, _| show_file(shell, b"/proc/measure", "measure: unavailable\n")),
    ("top", Nothing, watch_tasks),
    ("rawkey", Nothing, read_one_key),
    ("syscount", Anything, count_system_calls),
    ("wss", Anything, show_used_memory),
    ("scores", Nothing, show_scores),
    ("screenshot", Anything, screenshot),
    ("wallpaper", Anything, wallpaper),
    ("mem", Nothing, show_summary),
    ("uptime", Nothing, show_uptime),
    ("uname", Anything, show_system),
    ("whoami", Nothing, |shell, _| say!(shell, "root\n")),
    ("id", Nothing, |shell, _| say!(shell, "uid=0(root) gid=0(root)\n")),
    ("ver", Nothing, |shell, _| say!(shell, "OS-DEV 0.1 (x86_64, built from scratch)\n")),
    ("pid", Nothing, |shell, _| say!(shell, format!("pid = {}\n", process_id().unwrap_or(0)))),
    ("hostname", Anything, name_host),
    ("free", Nothing, show_free_memory),
    ("neofetch", Nothing, show_overview),
    ("screenfetch", Nothing, show_overview),
    ("clear", Nothing, |_, _| ulib::clear()),
    ("reboot", Nothing, |shell, _| {
        say!(shell, "rebooting...\n");
        reboot();
    }),
    ("poweroff", Nothing, turn_off),
    ("shutdown", Nothing, turn_off),
    ("halt", Nothing, turn_off),
];

fn turn_off(shell: &mut Shell, _: &[u8]) {
    say!(shell, "powering off...\n");
    power_off();
}

fn show_file(shell: &mut Shell, name: &[u8], problem: &str) {
    match shell.read(name) {
        Some(text) => say!(shell, text),
        None => say!(shell, problem),
    }
}

fn split_word(line: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let blanks = line.iter().take_while(|&&byte| byte == b' ').count();
    let (before, rest) = line.split_at(blanks);
    let (word, rest) = rest.split_at(rest.iter().position(|&byte| byte == b' ').unwrap_or(rest.len()));
    (before, word, rest)
}

fn show_text(shell: &mut Shell, text: Option<&[u8]>, problem: &str, show: impl Fn(&mut Shell, &[u8])) {
    match text.filter(|text| !text.is_empty()) {
        Some(text) => lines(text).for_each(|line| {
            show(shell, line);
            say!(shell, "\n");
        }),
        None => say!(shell, problem),
    }
}

fn show_tasks(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 512];
    let tasks = process::list(&mut room);
    if !tasks.is_empty() {
        say!(shell, "  PID STATE  NAME\n");
    }
    show_text(shell, Some(tasks), "ps: none\n", |shell, line| {
        let (before_id, id, rest) = split_word(line);
        let (before_state, state, rest) = split_word(rest);
        let color = match state.first_chunk::<3>() {
            Some(b"run") => Lime,
            Some(b"rea") => Cyan,
            Some(b"blo" | b"sle" | b"wai") => Yellow,
            Some(b"sto" | b"zom" | b"dea") => Red,
            _ => Green,
        };
        say!(shell, before_id, id, before_state);
        shell.write_in(color, state);
        say!(shell, rest);
    });
}

fn show_history(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 640];
    let found = text(&mut room, history);
    show_text(shell, found, "  (no history yet)\n", |shell, line| {
        let (before, word, rest) = split_word(line);
        let digits = word.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let blanks = if digits == word.len() { rest.iter().take_while(|&&byte| byte == b' ').count() } else { 0 };
        let (number, command) = line.split_at(before.len() + digits + blanks);
        shell.write_in(Grey, number);
        say!(shell, command);
    });
}

fn numbers(text: &[u8]) -> impl Iterator<Item = i64> {
    let is_other = |byte: &u8| !byte.is_ascii_digit();
    text.split(is_other).filter(|digits| !digits.is_empty()).map(|digits| Words(digits).digits().unwrap_or(0))
}

fn show_usage(shell: &mut Shell, used: i64, all: i64) {
    const WIDTH: i64 = 20;
    if all <= 0 {
        return;
    }
    let used = used.clamp(0, all);
    let (percent, full) = (used * 100 / all, (used * WIDTH + all / 2) / all);
    let color = match percent {
        90.. => Red,
        70.. => Yellow,
        _ => Lime,
    };
    say!(shell, "      [");
    shell.write_in(color, "#".repeat(full as usize));
    shell.write_in(Grey, "-".repeat((WIDTH - full) as usize));
    say!(shell, "] ");
    shell.write_in(color, format!("{percent}%"));
    say!(shell, " used\n");
}

fn show_disk_space(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 96];
    let Some(found) = text(&mut room, disk_space).filter(|found| !found.is_empty()) else {
        return say!(shell, "df: no disk\n");
    };
    let start = found.iter().position(u8::is_ascii_digit).unwrap_or(found.len());
    let len = found[start..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    say!(shell, found[..start]);
    shell.write_in(Lime, &found[start..start + len]);
    say!(shell, found[start + len..]);
    let mut numbers = numbers(found);
    let (free, all) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    show_usage(shell, (all - free).max(0), all);
}

fn show_devices(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 4095];
    let found = text(&mut room, pci_devices);
    show_text(shell, found, "lspci: no devices\n", |shell, line| {
        let (before_place, place, rest) = split_word(line);
        let (before_id, id, rest) = split_word(rest);
        say!(shell, before_place);
        shell.write_in(Cyan, place);
        say!(shell, before_id);
        shell.write_in(Yellow, id);
        say!(shell, rest);
    });
}

fn show_disks(shell: &mut Shell, _: &[u8]) {
    let mut room = alloc::vec![0; 8191];
    let found = text(&mut room, disks);
    show_text(shell, found, "lsblk: no block devices\n", |shell, line| {
        let (before, name, rest) = split_word(line);
        say!(shell, before);
        shell.write_in(super::files::name_color(name), name);
        shell.write_in(Grey, rest);
    });
}

fn show_volumes(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 2047];
    let found = text(&mut room, volumes);
    let has_any = found.is_some_and(|found| !found.is_empty());
    show_text(shell, found, "mount: no disk volumes\n", |shell, line| {
        let (before, name, rest) = split_word(line);
        say!(shell, before);
        shell.write_in(Cyan, name);
        say!(shell, rest);
    });
    if has_any {
        say!(shell, "  (cd into one to browse, e.g. cd /disk2)\n");
    }
}

fn mount_file(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    match mount_image(Name(&name)) {
        Some(index) => {
            let number = index + 1;
            say!(shell, "losetup: mounted ", name, format!(" as /disk{number}  (cd /disk{number} to browse)\n"));
        }
        None => {
            say!(shell, "losetup: not a FAT/ext2 image (or unreadable / too big)\n");
            shell.status = 1;
        }
    }
}

fn log_color(tag: &[u8]) -> Color {
    let tag = super::super::words::trim_start(tag);
    if tag.starts_with(b"ok") {
        Lime
    } else if tag.starts_with(b"warn") {
        Yellow
    } else if tag.starts_with(b"err") || tag.starts_with(b"fail") {
        Red
    } else {
        Blue
    }
}

fn show_log(shell: &mut Shell, _: &[u8]) {
    const LAST_PLACE_FOR_A_TAG: usize = 10;
    let found = shell.read(b"/proc/kmsg");
    show_text(shell, found.as_deref(), "dmesg: kernel log unavailable\n", |shell, line| {
        let start = line.iter().take(LAST_PLACE_FOR_A_TAG).position(|&byte| byte == b'[');
        let tag = start.and_then(|start| {
            let len = line[start..].iter().position(|&byte| byte == b']').filter(|&len| len > 1)?;
            Some((start, start + len + 1))
        });
        let Some((start, end)) = tag else { return say!(shell, line) };
        say!(shell, line[..start]);
        shell.write_in(log_color(&line[start + 1..end - 1]), &line[start..end]);
        say!(shell, line[end..]);
    });
}

fn watch_tasks(shell: &mut Shell, _: &[u8]) {
    loop {
        ulib::clear();
        let Some(tasks) = shell.read(b"/proc/sched") else {
            return say!(shell, "top: /proc/sched unavailable\n");
        };
        say!(shell, tasks, "\n(press any key to exit)\n");
        for _ in 0..10 {
            if poll_key().is_some() {
                return;
            }
            sleep_ms(100);
        }
    }
}

fn read_one_key(shell: &mut Shell, _: &[u8]) {
    const KEYBOARD: i32 = 0;
    let mut before = termios::empty();
    if terminal_mode(&mut before).is_none() {
        say!(shell, "rawkey: tcgetattr failed\n");
        shell.status = 1;
        return;
    }
    set_terminal_mode(&termios { c_lflag: before.c_lflag & !ICANON, ..before });
    say!(shell, "raw mode on: press one key (NO Enter)... ");
    let mut key = [0];
    let count = read_line(KEYBOARD, &mut key);
    set_terminal_mode(&before);
    say!(shell, "\n");
    if count == Some(1) {
        let shown = if matches!(key[0], b' '..=b'~') { key } else { *b"?" };
        say!(shell, "read 1 byte unbuffered: '", shown, format!("' (0x{:02x})\n", key[0]));
        say!(shell, "TTY raw line discipline OK (cooked mode restored)\n");
    } else {
        say!(shell, "rawkey: nothing was read\n");
        shell.status = 1;
    }
}

fn count_system_calls(shell: &mut Shell, rest: &[u8]) {
    const LOAD: u8 = 1;
    const LOAD_NUMBER: u8 = 2;
    const RETURN: u8 = 9;
    const COUNT: u8 = 10;
    const STARTED: &str =
        "syscount: counting syscalls system-wide -- `cat /proc/syscalls` for the histogram, `syscount off` to stop\n";
    match rest {
        b"" | b"on" => {
            let program = [[LOAD_NUMBER, 0], [COUNT, 0], [LOAD, 1], [RETURN, 1]];
            let program: Vec<u8> = program
                .iter()
                .flat_map(|&[operation, register]| {
                    let value = u8::from(operation == LOAD);
                    [operation, register, 0, 0, value, 0, 0, 0]
                })
                .collect();
            if count_calls(&program).is_some() {
                say!(shell, STARTED);
            } else {
                say!(shell, "syscount: failed to load the probe\n");
                shell.status = 1;
            }
        }
        b"off" => {
            count_calls(&[]);
            say!(shell, "syscount: stopped (histogram cleared)\n");
        }
        _ => shell.run_unknown(&[b"syscount ", rest].concat(), b"syscount"),
    }
}

fn show_used_memory(shell: &mut Shell, rest: &[u8]) {
    let process = Words(rest).marked();
    let name = [b"/proc/", process.unwrap_or(b"self"), b"/wss"].concat();
    let Some(before) = shell.read(&name) else {
        say!(shell, "wss: no such pid (try 'ps')\n");
        shell.status = 1;
        return;
    };
    say!(shell, before);
    if process.is_none() {
        files::write("/proc/self/ctl", b"clearref");
        say!(shell, "-- clearref: cleared Accessed bits; re-reading after minimal activity --\n");
        let after = shell.read(&name).unwrap_or_default();
        say!(shell, after);
    }
}

fn show_scores(shell: &mut Shell, _: &[u8]) {
    const GAMES: [(&str, &str); 16] = [
        ("Snake", "SNAKE.HI"),
        ("Tetris", "TETRIS.HI"),
        ("Breakout", "BREAKOUT.HI"),
        ("2048", "2048.HI"),
        ("Minesweeper", "MINES.HI"),
        ("Flappy", "FLAPPY.HI"),
        ("Space Invaders", "SPACEINV.HI"),
        ("Frogger", "FROGGER.HI"),
        ("15-Puzzle", "FIFTEEN.HI"),
        ("Maze", "MAZE.HI"),
        ("Simon", "SIMON.HI"),
        ("Blackjack", "BJ.HI"),
        ("Typing", "TYPING.HI"),
        ("Yahtzee", "YAHTZEE.HI"),
        ("Video Poker", "VPOKER.HI"),
        ("Pac-Man", "PACMAN.HI"),
    ];
    say!(shell, "High scores (your bests):\n");
    let mut has_any = false;
    for (name, file) in GAMES {
        let text = shell.read(file.as_bytes()).unwrap_or_default();
        let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits > 0 {
            say!(shell, "  ", name, ": ", text[..digits], "\n");
            has_any = true;
        }
    }
    if !has_any {
        say!(shell, "  (none yet - go set some!)\n");
    }
}

fn screenshot(shell: &mut Shell, rest: &[u8]) {
    let name = shell::quote::unmarked(Words(rest).rest());
    let name = if name.is_empty() { b"SHOT.BMP".to_vec() } else { name };
    if save_screen(Name(&name)).is_some() {
        say!(shell, "saved screen to ", name, "\n");
    } else {
        say!(shell, "screenshot: failed\n");
    }
}

fn wallpaper(shell: &mut Shell, rest: &[u8]) {
    let name = shell::quote::unmarked(Words(rest).rest());
    if name.is_empty() {
        say!(shell, "usage: wallpaper <file>\n");
    } else if show_wallpaper(Name(&name)).is_some() {
        say!(shell, "wallpaper set to ", name, "\n");
    } else {
        say!(shell, "wallpaper: cannot load ", name, "\n");
    }
}

fn show_summary(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 128];
    let summary = process::system_information(&mut room);
    say!(shell, summary.split(|&byte| byte == 0).next().unwrap_or_default());
}

fn seconds_since_start(shell: &mut Shell) -> i64 {
    shell.read(b"/proc/uptime").and_then(|text| Words(&text).digits()).unwrap_or(0)
}

fn show_uptime(shell: &mut Shell, _: &[u8]) {
    let seconds = seconds_since_start(shell);
    let days = if seconds >= 86_400 { format!("{}d ", seconds / 86_400) } else { String::new() };
    let time = format!("{days}{}h {}m {}s", seconds % 86_400 / 3600, seconds % 3600 / 60, seconds % 60);
    say!(shell, "up ");
    shell.write_in(Cyan, time);
    if let Some(text) = shell.read(b"/proc/loadavg") {
        let load: Vec<_> = text.split(|&byte| byte == b' ').take(3).collect();
        say!(shell, ",  load average: ");
        shell.write_in(Yellow, load.join(&b", "[..]));
    }
    say!(shell, "\n");
}

fn field(field: &[i8]) -> Vec<u8> {
    field.iter().map(|&byte| byte.cast_unsigned()).take_while(|&byte| byte != 0).collect()
}

fn system() -> Option<utsname> {
    let mut system = utsname::empty();
    about_system(&mut system).map(|_| system)
}

fn show_system(shell: &mut Shell, rest: &[u8]) {
    let Some(system) = system() else {
        say!(shell, "uname: failed\n");
        shell.status = 1;
        return;
    };
    let name = field(&system.sysname);
    if rest.is_empty() {
        return say!(shell, name, "\n");
    }
    let others = [&system.nodename, &system.release, &system.version, &system.machine].map(|text| field(text));
    let all: Vec<_> = core::iter::once(name).chain(others).collect();
    say!(shell, all.join(&b' '), "\n");
}

fn own_host_name() -> Option<Vec<u8>> {
    let mut room = [0; 64];
    host_name(&mut room)?;
    room.split(|&byte| byte == 0).next().map(<[u8]>::to_vec)
}

fn name_host(shell: &mut Shell, rest: &[u8]) {
    match Words(rest).next() {
        None if rest.is_empty() => {
            if let Some(name) = own_host_name() {
                say!(shell, name, "\n");
            }
        }
        Some(name) if set_host_name(&name).is_some() => say!(shell, "hostname set to ", name, "\n"),
        _ => {
            say!(shell, "usage: hostname [NAME]\n");
            shell.status = 1;
        }
    }
}

struct Memory {
    all_kb: i64,
    free_kb: i64,
    used_kb: i64,
}

fn memory(shell: &mut Shell) -> Memory {
    let text = shell.read(b"/proc/meminfo").unwrap_or_default();
    let values = text.split(|&byte| byte == b':').skip(1).map(|value| Words(value).digits().unwrap_or(0));
    let values: Vec<_> = values.take(3).collect();
    let value = |index: usize| values.get(index).copied().unwrap_or(0);
    Memory { all_kb: value(0), free_kb: value(1), used_kb: value(2) }
}

fn show_free_memory(shell: &mut Shell, _: &[u8]) {
    let Memory { all_kb, free_kb, used_kb } = memory(shell);
    say!(shell, format!("Mem:  total {all_kb} kB,  used "));
    shell.write_in(Orange, format!("{used_kb}"));
    say!(shell, " kB,  free ");
    shell.write_in(Lime, format!("{free_kb}"));
    say!(shell, " kB\n");
    show_usage(shell, used_kb, all_kb);
}

fn show_overview(shell: &mut Shell, _: &[u8]) {
    const COLORS: [Color; 9] = [White, Red, Yellow, Cyan, Pink, Blue, Orange, Grey, Lime];
    let host = own_host_name().filter(|name| !name.is_empty()).unwrap_or_else(|| b"osdev".to_vec());
    let seconds = seconds_since_start(shell);
    let Memory { all_kb, used_kb, .. } = memory(shell);
    let processors = shell.read(b"/proc/cpuinfo").unwrap_or_default();
    let processors = processors.split(|&byte| byte == b':').nth(1).map(<[u8]>::trim_ascii_start);
    let processors = processors.and_then(|count| Words(count).digits()).unwrap_or(0);
    let mut room = [0; 96];
    let mut space = numbers(text(&mut room, disk_space).unwrap_or_default());
    let (free, all) = (space.next().unwrap_or(0), space.next().unwrap_or(0));

    shell.write_in(Blue, "    .--------------.\n");
    for name in ["OS-DEV", "x86_64"] {
        shell.write_in(Blue, "    |   ");
        shell.write_in(Cyan, name);
        shell.write_in(Blue, "     |\n");
    }
    shell.write_in(Blue, "    '--------------'\n       |______|\n");
    say!(shell, "\n  ");
    shell.write_in(Yellow, "root");
    shell.write_in(Grey, "@");
    shell.write_in(Cyan, host);
    say!(shell, "\n");
    let kernel =
        system().map_or_else(|| b"1.0".to_vec(), |system| [field(&system.release), field(&system.version)].join(&b' '));
    let count = match processors {
        ..=0 => String::new(),
        1 => " (1 core)".into(),
        count => format!(" ({count} cores)"),
    };
    let days = if seconds >= 86_400 { format!("{}d ", seconds / 86_400) } else { String::new() };
    let uptime = format!("{days}{}h {}m", seconds % 86_400 / 3600, seconds % 3600 / 60);
    let usage = |used: i64, all: i64| (format!("{}", used / 1024), format!(" / {} MB", all / 1024));
    let (memory, disk) = (usage(used_kb, all_kb), usage((all - free).max(0), all));
    let rows: [(&str, &str, &[u8]); 8] = [
        ("OS:      ", "", b"OS-DEV x86_64"),
        ("Kernel:  ", "", &kernel),
        ("CPU:     ", "", &[b"x86_64", count.as_bytes()].concat()),
        ("Uptime:  ", "", uptime.as_bytes()),
        ("Shell:   ", "", b"osdev-sh"),
        ("Memory:  ", &memory.0, memory.1.as_bytes()),
        ("Disk:    ", &disk.0, disk.1.as_bytes()),
        ("Term:    ", "", b"44x17"),
    ];
    for (label, used, value) in rows {
        say!(shell, "  ");
        shell.write_in(Cyan, label);
        shell.write_in(Orange, used);
        say!(shell, value, "\n");
    }
    say!(shell, "  ");
    for color in COLORS {
        shell.write_in(color, "###");
    }
    say!(shell, "\n");
}
