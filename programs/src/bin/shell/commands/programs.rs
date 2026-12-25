use alloc::format;
use alloc::vec::Vec;

use shell::quote::unmarked;
use ulib::process::wait_for;
use ulib::system::*;

use super::super::words::Words;
use super::Takes::*;
use super::network::text;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("run", Something, launch),
    ("hexedit", Something, edit_bytes),
    ("apps", Nothing, list_programs),
    ("jail", Something, jail_program),
    ("linux", Something, start_linux),
    ("kill", Something, end_program),
    ("gzip", Something, pack),
    ("gunzip", Something, unpack),
    ("tar", Something, |shell, rest| extract(shell, rest, "tar", unpack_tar)),
    ("unzip", Something, |shell, rest| extract(shell, rest, "unzip", unpack_zip)),
    ("play", Something, play),
    ("stop", Nothing, |shell, _| {
        stop_sound();
        say!(shell, "stopped\n");
    }),
    ("tone", Anything, play_tone),
];

fn start(name: &[u8], argument: Option<&[u8]>) -> bool {
    match argument {
        Some(argument) => spawn_with(Name(name), Name(argument)),
        None => spawn(Name(name)),
    }
    .is_some()
}

fn launch(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let name = words.next().unwrap_or_default();
    if start(&name, words.next().as_deref()) {
        say!(shell, "launched ", name, "\n");
    } else {
        say!(shell, "run: no such program. type 'apps' for the list (or run a disk .elf)\n");
    }
}

fn edit_bytes(shell: &mut Shell, rest: &[u8]) {
    match Words(rest).next() {
        Some(name) if start(b"hexedit", Some(&name)) => say!(shell, "launched hexedit on ", name, "\n"),
        Some(_) => {
            say!(shell, "hexedit: launch failed\n");
            shell.status = 1;
        }
        None => {
            say!(shell, "usage: hexedit <file>\n");
            shell.status = 2;
        }
    }
}

fn list_programs(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 256];
    match text(&mut room, program_names) {
        Some(names) if !names.is_empty() => {
            let names = names.split(|&byte| byte == 0).next().unwrap_or_default();
            say!(shell, "apps: ", names, "\n(launch: run <name>, or the F9 Apps menu)\n");
        }
        _ => say!(shell, "apps: (none)\n"),
    }
}

fn jail_program(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let name = words.next().unwrap_or_default();
    let promises = unmarked(words.rest());
    if name.is_empty() || promises.is_empty() {
        say!(shell, "usage: jail <prog> <promise>...   (e.g. jail clock stdio rpath)\n");
    } else if jail(Name(&name), Name(&promises), Name(b"")).is_some() {
        say!(shell, "jailed ", name, " -> pledge(", promises, ")\n");
    } else {
        say!(shell, "jail: failed (bad promise or no such prog)\n");
        shell.status = 1;
    }
}

fn start_linux(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let Some(path) = words.next() else {
        say!(shell, "usage: linux <path> [args...]\n");
        shell.status = 2;
        return;
    };
    match run_linux(Name(&path), Name(&words.joined_arguments())) {
        Some(process) => say!(shell, "linux: started ", path, format!(" as pid {process}\n")),
        None => {
            say!(shell, "linux: could not start ", path, "\n");
            shell.status = 1;
        }
    }
}

fn end_program(shell: &mut Shell, rest: &[u8]) {
    let id = Words(rest).digits().and_then(|id| u32::try_from(id).ok()).filter(|&id| id > 0);
    let Some(id) = id else {
        say!(shell, "usage: kill <pid>   (run 'ps' for pids)\n");
        shell.status = 2;
        return;
    };
    if ask_to_end(id).is_some() {
        say!(shell, format!("asked pid {id} to close\n"));
    } else {
        say!(shell, format!("kill: no such process: {id}\n"));
        shell.status = 1;
    }
}

fn pack(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let Some(source) = words.next() else { return say!(shell, "usage: gzip <file> [out.gz]\n") };
    let target = words.next().unwrap_or_else(|| {
        let end = source.iter().rposition(|&byte| byte == b'.').unwrap_or(source.len());
        [&source[..end], b".GZ"].concat()
    });
    match gzip(Name(&source), Name(&target)) {
        Some(len) => say!(shell, "gzip: wrote ", target, format!(" ({len} bytes)\n")),
        None => say!(shell, "gzip: failed (missing or too big)\n"),
    }
}

fn unpack(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let Some(source) = words.next() else { return say!(shell, "usage: gunzip <file.gz> [out]\n") };
    let target = words.next().unwrap_or_else(|| match source.split_last_chunk::<3>() {
        Some((start, [b'.', b'g' | b'G', b'z' | b'Z'])) if !start.is_empty() => start.to_vec(),
        _ => b"OUT".to_vec(),
    });
    match gunzip(Name(&source), Name(&target)) {
        Some(len) => say!(shell, "gunzip: wrote ", target, format!(" ({len} bytes)\n")),
        None => say!(shell, "gunzip: failed (not a .gz, too big, or missing)\n"),
    }
}

fn extract(shell: &mut Shell, rest: &[u8], command: &str, unpack: fn(Name) -> Option<u64>) {
    let is_tar = command == "tar";
    let Some(name) = Words(rest).next() else {
        return say!(shell, "usage: ", command, if is_tar { " <file.tar|file.tgz>\n" } else { " <file.zip>\n" });
    };
    match unpack(Name(&name)) {
        Some(count) => say!(shell, command, format!(": extracted {count} file(s)\n")),
        None => {
            say!(shell, command, ": failed (not a ", if is_tar { "tar" } else { ".zip" }, ", too big, or missing)\n");
        }
    }
}

fn play(shell: &mut Shell, rest: &[u8]) {
    let Some(name) = Words(rest).next() else { return say!(shell, "usage: play <file.wav>\n") };
    let is_started = ulib::sound::play_file(&name);
    say!(
        shell,
        if is_started {
            "play: started in the background ('stop' to halt)\n"
        } else {
            "play: not a 16-bit PCM WAV (or no file)\n"
        }
    );
}

fn play_tone(shell: &mut Shell, rest: &[u8]) {
    const FRAMES_PER_SECOND: i64 = 48_000;
    const LONGEST_MS: i64 = 5000;
    const LOUDNESS: i16 = 8000;
    let mut words = Words(rest);
    let mut next = |usual| words.digits().filter(|&number| number > 0).unwrap_or(usual);
    let (hertz, ms) = (next(440), next(400).min(LONGEST_MS));
    let period = (FRAMES_PER_SECOND / hertz).max(2);
    let sample = |frame: i64| if frame % period < period / 2 { LOUDNESS } else { -LOUDNESS };
    let samples: Vec<_> = (0..FRAMES_PER_SECOND / 1000 * ms).flat_map(|frame| [sample(frame); 2]).collect();
    ulib::sound::play_samples(&samples);
    say!(shell, "tone: played\n");
}

impl Shell {
    fn find_linux_program(name: &[u8]) -> Option<Vec<u8>> {
        const DIRECTORIES: [&[u8]; 3] = [b"/usr/bin/", b"/bin/", b"/usr/local/bin/"];
        const KIND: u32 = 0xF000;
        const DIRECTORY: u32 = 0x4000;
        let own = name.starts_with(b"/").then(|| name.to_vec());
        let mut paths = own.into_iter().chain(DIRECTORIES.map(|directory| [directory, name].concat()));
        paths.find(|path| {
            let mut found = statx::empty();
            let is_there = about(Name(&[b"/disk2", &path[..]].concat()), &mut found).is_some();
            is_there && found.stx_mode & KIND != DIRECTORY
        })
    }

    fn run_linux_program(&mut self, path: &[u8], arguments: &[u8]) {
        const NOT_STARTED: i32 = 126;
        self.status = match run_linux(Name(path), Name(arguments)).and_then(|process| u32::try_from(process).ok()) {
            Some(process) => wait_for(process).unwrap_or(1),
            None => {
                say!(self, "could not start ", path, "\n");
                NOT_STARTED
            }
        };
    }

    pub fn run_unknown(&mut self, line: &[u8], name: &[u8]) {
        let name = unmarked(name);
        let mut words = Words(line.get(name.len()..).unwrap_or_default());
        if start(&name, words.next().as_deref()) {
            return;
        }
        if let Some(path) = Self::find_linux_program(&name) {
            let arguments = Words(line.get(name.len()..).unwrap_or_default()).joined_arguments();
            return self.run_linux_program(&path, &arguments);
        }
        self.write_in(ulib::Color::Red, [b"unknown command: ", line, b"  (try 'help')\n"].concat());
        self.status = 1;
    }
}
