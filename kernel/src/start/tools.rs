use super::options::Options;
use super::steps::{Step, run, run_all};
use crate::processes::start;
use crate::{files, log};

const CLAUDE: &str = "/disk2/usr/bin/claude";
const NODE: &str = "/disk2/usr/bin/node";
const JAVA: &str = "/disk2/opt/jdk/bin/java";
const AS: &str = "/disk2/usr/bin/as";
const LD: &str = "/disk2/usr/bin/ld";
const MAKE: &str = "/disk2/usr/bin/make";

const ASSEMBLER: [Step; 4] = [
    Step::new("running the borrowed GNU assembler", AS, &["--version"], 120, "as --version"),
    Step::new("assembling /hello.s -> /t.o", AS, &["-o", "/t.o", "/hello.s"], 120, "as"),
    Step::new(
        "linking /t.o -> /t.elf",
        LD,
        &["--no-dynamic-linker", "-pie", "-e", "_start", "-o", "/t.elf", "/t.o"],
        120,
        "ld",
    ),
    Step::new("running the program OS-DEV just built", "/disk2/t.elf", &[], 60, "SELFBUILT exit"),
];

const COMPILER: [Step; 4] = [
    Step::new(
        "COMPILING /hello.c with real GCC (cc1)",
        "/disk2/usr/bin/cc1",
        &["-quiet", "-nostdinc", "/hello.c", "-o", "/t.s"],
        180,
        "cc1",
    ),
    Step::new("assembling the compiler's output", AS, &["-o", "/tc.o", "/t.s"], 120, "as(cc1 output)"),
    Step::new(
        "linking the compiler's output",
        LD,
        &["--no-dynamic-linker", "-pie", "-e", "_start", "-o", "/tc.elf", "/tc.o"],
        120,
        "ld(cc1 output)",
    ),
    Step::new("running the C program OS-DEV just compiled", "/disk2/tc.elf", &[], 60, "CCSELF exit"),
];

const BUILDER: [Step; 2] = [
    Step::new("running GNU make inside OS-DEV", MAKE, &["-f", "/Makefile.guest"], 240, "make"),
    Step::new("running what make built", "/disk2/mk.elf", &[], 60, "MAKEBUILT exit"),
];

const GCC: [Step; 3] = [
    Step::new("assembling a large .s", AS, &["-o", "/big.o", "/big.s"], 240, "as(big.s)"),
    Step::new(
        "compiling DOOM's p_enemy.c with the real gcc driver",
        "/disk2/usr/bin/gcc",
        &["-std=gnu11", "-ffreestanding", "-O2", "-w", "-I/doom/include", "-c", "/doom/p_enemy.c", "-o", "/enemy.o"],
        1200,
        "gcc(p_enemy.c)",
    ),
    Step::new("listing its symbols", "/disk2/usr/bin/nm", &["/enemy.o"], 60, "nm(enemy.o)"),
];

const JAVASCRIPT: [(&str, &str, u64, &str); 6] = [
    ("running JavaScript", include_str!("javascript/hello.js"), 600, "node -e"),
    ("running JavaScript that does FILE I/O", include_str!("javascript/files.js"), 600, "node fs"),
    ("running JavaScript that uses SOCKETS", include_str!("javascript/sockets.js"), 600, "node net"),
    ("running JavaScript that uses the NETWORK (DNS + HTTP)", include_str!("javascript/http.js"), 900, "node http"),
    (
        "running JavaScript that uses HTTPS (TLS via Node's OpenSSL)",
        include_str!("javascript/https.js"),
        900,
        "node https",
    ),
    ("running a JavaScript HEAP STRESS (hundreds of MB)", include_str!("javascript/memory.js"), 900, "node heap"),
];

const JAVA_STEPS: [Step; 3] = [
    Step::new("java -version", JAVA, &["-XX:-UsePerfData", "-version"], 300, "java -version exit"),
    Step::new(
        "LxJava under the Serial collector",
        JAVA,
        &[
            "-XX:-UsePerfData",
            "--enable-native-access=ALL-UNNAMED",
            "-XX:+UseSerialGC",
            "-Xmx512m",
            "-cp",
            "/opt/lxjava",
            "LxJava",
        ],
        600,
        "LxJava (SerialGC) exit",
    ),
    Step::new(
        "LxJava under the default collector",
        JAVA,
        &["-XX:-UsePerfData", "--enable-native-access=ALL-UNNAMED", "-Xmx512m", "-cp", "/opt/lxjava", "LxJava"],
        600,
        "LxJava (default GC) exit",
    ),
];

const CLAUDE_STEPS: [Step; 3] = [
    Step::new(
        "running CLAUDE CODE (214 MB non-PIE ET_EXEC at 0x200000)",
        CLAUDE,
        &["--version"],
        900,
        "claude --version",
    ),
    Step::new("running CLAUDE CODE --help (the full CLI, not a constant)", CLAUDE, &["--help"], 900, "claude --help"),
    Step::new("running CLAUDE CODE -p (config + DNS + TLS + HTTP)", CLAUDE, &["-p", "say hi"], 300, "claude -p"),
];

const CLAUDE_WITH_KEY: Step = Step::new(
    "running CLAUDE CODE -p WITH a (fake) key: DNS + TLS + HTTP for real",
    CLAUDE,
    &["-p", "say hi"],
    300,
    "claude -p (fake key)",
);

const OWN_KERNEL: Step = Step::new(
    "building OS-DEV's OWN KERNEL inside OS-DEV",
    "/disk2/usr/bin/bash",
    &["/src/tools/lx/build-kernel.sh"],
    4 * 3600,
    "the build",
);

const VERSIONS: [Step; 2] = [
    Step::new("running real Node.js", NODE, &["--version"], 600, "node --version"),
    Step::new("running CLAUDE CODE (214 MB single-file Node app)", CLAUDE, &["--version"], 900, "claude --version"),
];

/// The disk can hold results of an earlier run.
fn remove_results(names: &[&str]) {
    for name in names {
        let _ = files::remove(name.as_bytes());
    }
}

fn run_claude() {
    for (offset, wanted) in [(0, "7f454c46"), (64 << 20, "3741b801"), (128 << 20, "9f404025"), (192 << 20, "4f662874")]
    {
        let mut start = [0; 4];
        let len = files::read_at(CLAUDE.as_bytes(), offset, &mut start).unwrap_or(0);
        let start = u32::from_be_bytes(start);
        log!("[lxclaude] read@{offset} -> {len} bytes {start:08x} (want {wanted})");
    }
    run_all("lxclaude", &CLAUDE_STEPS);
    start::set_for_next(b"ANTHROPIC_API_KEY=not-a-real-key");
    CLAUDE_WITH_KEY.run("lxclaude");
}

fn ask_claude(options: &Options) {
    let question = if options.lxedit {
        "Create the file /src/OSDEV-EDIT.txt containing exactly the line OSDEV-EDIT-OK, then read it back with the \
         Read tool and reply with its contents."
    } else if options.lxbash {
        "Use the Bash tool to run exactly: echo OSDEV-BASH-OK"
    } else {
        "Reply with exactly: OS-DEV"
    };
    start::set_for_next(b"IS_SANDBOX=1");
    start::start_next_in(b"/disk2/src");
    log!("[lxask] PHASE 7 DEMO: claude -p, in /src, on this kernel...");
    let code = run(CLAUDE, &["--dangerously-skip-permissions", "--debug", "-p", question], 900);
    log!("[lxask] claude -p -> {code}");
}

fn run_javascript() {
    let [node, claude] = VERSIONS;
    node.run("lxnode");
    remove_results(&["/disk2/nodesock"]);
    for (does, script, most_s, result) in JAVASCRIPT {
        log!("[lxnode] {does}...");
        let code = run(NODE, &["-e", script], most_s);
        log!("[lxnode] {result} -> {code}");
    }
    claude.run("lxnode");
}

pub fn run_programs(options: &Options) {
    if options.lxclaudetest {
        run_claude();
    }
    if options.asks_claude() {
        ask_claude(options);
    }
    if options.lxjava {
        run_all("lxjava", &JAVA_STEPS);
    }
    if options.lxtooltest {
        remove_results(&["/disk2/t.o", "/disk2/t.elf", "/disk2/t.s", "/disk2/tc.o", "/disk2/tc.elf"]);
        remove_results(&["/disk2/mk.s", "/disk2/mk.o", "/disk2/mk.elf"]);
        run_all("lxtool", &ASSEMBLER);
        run_all("lxtool", &COMPILER);
        run_all("lxtool", &BUILDER);
    }
    if options.lxnodetest {
        run_javascript();
    }
    if options.lxbuildtest {
        OWN_KERNEL.run("lxbuild");
    }
    if options.lxgcctest {
        remove_results(&["/disk2/enemy.o", "/disk2/big.o"]);
        run_all("lxtool", &GCC);
    }
}
