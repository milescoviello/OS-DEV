use crate::processes::Title;
use core::fmt::{self, Write};

use crate::symbols;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
const READY: i32 = 0;
const DEAD: i32 = 3;
const LOAD_ONE: u64 = 1 << 11;
const TICK_MS: u64 = 10;

const LINES: [&str; 16] = [
    "timer", "keyboard", "cascade", "COM2", "COM1", "LPT2", "floppy", "LPT1", "RTC", "irq9", "irq10", "irq11", "mouse",
    "FPU", "ATA0", "ATA1",
];

pub struct Text<'a>(pub &'a [u8]);

impl fmt::Display for Text<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.utf8_chunks().try_for_each(|part| out.write_str(part.valid()))
    }
}

pub struct Task {
    pub id: i32,
    pub state: i32,
    pub title: Option<Title>,
    pub run_ms: u64,
    pub wait_ms: u64,
    pub switches: u64,
    pub nice: i32,
    pub policy: i32,
    pub priority: i32,
    pub waits_in: u64,
}

impl Task {
    fn state(&self) -> &'static str {
        let names = ["ready", "run  ", "block", "dead ", "stop "];
        names[usize::try_from(self.state).ok().filter(|&state| state < names.len()).unwrap_or(READY as usize)]
    }

    fn title(&self) -> Text<'_> {
        Text(self.title.as_deref().unwrap_or(b"(kernel)"))
    }
}

struct Policy(i32, i32);

impl fmt::Display for Policy {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self.0 {
            1 => write!(out, "FF{}", self.1),
            2 => write!(out, "RR{}", self.1),
            _ => write!(out, "OT"),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Times {
    pub user_ms: u64,
    pub system_ms: u64,
    pub idle_ms: u64,
}

pub struct Totals {
    pub uptime_ms: u64,
    pub now: u64,
    pub switches: u64,
    pub tasks_made: u64,
    pub running: u64,
    pub blocked: u64,
    pub cpus: usize,
}

pub fn memory(out: &mut impl Write, total: u64, free: u64, cached: u64) -> fmt::Result {
    let [total, free, cached] = [total, free, cached].map(|bytes| bytes / KIB);
    let used = total - free;
    for (name, amount) in [
        ("MemTotal:", total),
        ("MemFree:", free),
        ("MemUsed:", used),
        ("MemAvailable:", free + cached),
        ("Buffers:", 0),
        ("Cached:", cached),
        ("SwapCached:", 0),
        ("Active:", used),
        ("Inactive:", 0),
        ("SwapTotal:", 0),
        ("SwapFree:", 0),
        ("Shmem:", 0),
    ] {
        writeln!(out, "{name:<14}{amount} kB")?;
    }
    Ok(())
}

pub fn uptime(out: &mut impl Write, ms: u64) -> fmt::Result {
    let (seconds, hundredths) = (ms / 1000, ms % 1000 / 10);
    writeln!(out, "{seconds}.{hundredths:02} {seconds}.{hundredths:02}")
}

pub fn load(out: &mut impl Write, loads: [u64; 3], runnable: u64, tasks: u64) -> fmt::Result {
    for load in loads {
        write!(out, "{}.{:02} ", load / LOAD_ONE, load % LOAD_ONE * 100 / LOAD_ONE)?;
    }
    writeln!(out, "{runnable}/{tasks} 0")
}

pub fn processes(out: &mut impl Write, tasks: &[Task]) -> fmt::Result {
    writeln!(out, "  PID  STATE  NAME")?;
    let mut alive = tasks.iter().filter(|task| task.state != DEAD);
    alive.try_for_each(|task| writeln!(out, "  {}    {}  {}", task.id, task.state(), task.title()))
}

pub fn schedule(
    out: &mut impl Write,
    tasks: &[Task],
    count: u64,
    uptime_ms: u64,
    idle_ms: u64,
    memory: (u64, u64),
) -> fmt::Result {
    let uptime = uptime_ms.max(1);
    let (total, free) = (memory.0 / MIB, memory.1 / MIB);
    writeln!(out, "uptime_ms {uptime}  idle {}%", idle_ms.min(uptime) * 100 / uptime)?;
    writeln!(out, "mem {}/{total} MiB used  tasks {count}", total - free)?;
    writeln!(out, "  PID  STATE  CPU_MS   CPU%  WAIT_MS  SWITCHES  NI  POL   WCHAN              NAME")?;
    for task in tasks.iter().filter(|task| task.state != DEAD) {
        let (id, state, run_ms, percent) = (task.id, task.state(), task.run_ms, task.run_ms * 100 / uptime);
        write!(out, "  {id}    {state}  {run_ms}    {percent}%    {}    {}  ", task.wait_ms, task.switches)?;
        write!(out, "{}  {}  ", task.nice, Policy(task.policy, task.priority))?;
        writeln!(out, "{}  {}", WaitsIn(task.waits_in, "-"), task.title())?;
    }
    Ok(())
}

pub struct WaitsIn(pub u64, pub &'static str);

impl fmt::Display for WaitsIn {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        if self.0 == 0 { out.write_str(self.1) } else { symbols::FunctionName(self.0).fmt(out) }
    }
}

pub fn statistics(out: &mut impl Write, cpus: &[Times], totals: &Totals) -> fmt::Result {
    let line = |out: &mut dyn Write, times: Times| {
        let [user, system, idle] = [times.user_ms, times.system_ms, times.idle_ms].map(|ms| ms / TICK_MS);
        writeln!(out, " {user} 0 {system} {idle} 0 0 0 0 0 0")
    };
    let all = cpus.iter().fold(Times::default(), |all, cpu| Times {
        user_ms: all.user_ms + cpu.user_ms,
        system_ms: all.system_ms + cpu.system_ms,
        idle_ms: all.idle_ms + cpu.idle_ms,
    });
    write!(out, "cpu ")?;
    line(out, all)?;
    for (number, &times) in cpus.iter().enumerate() {
        write!(out, "cpu{number}")?;
        line(out, times)?;
    }
    let Totals { uptime_ms, now, switches, tasks_made, running, blocked, cpus } = totals;
    writeln!(out, "ctxt {switches}\nbtime {}\nprocesses {tasks_made}", now.saturating_sub(uptime_ms / 1000))?;
    writeln!(out, "procs_running {running}\nprocs_blocked {blocked}\nncpu {cpus}\nuptime_ms {uptime_ms}")
}

pub fn interrupts(out: &mut impl Write, count: impl Fn(usize) -> u64) -> fmt::Result {
    writeln!(out, "  IRQ  COUNT       NAME")?;
    for (line, name) in LINES.iter().enumerate() {
        let count = count(line);
        if count != 0 {
            writeln!(out, "  {line}    {count}    {name}")?;
        }
    }
    Ok(())
}

pub fn disks<'a>(out: &mut impl Write, disks: impl Iterator<Item = (&'a str, [u64; 4])>) -> fmt::Result {
    for (index, (name, [reads, sectors_read, writes, sectors_written])) in disks.enumerate() {
        writeln!(out, "   0 {index} {name} {reads} 0 {sectors_read} 0 {writes} 0 {sectors_written} 0 0 0 0")?;
    }
    Ok(())
}

pub fn cpus(
    out: &mut impl Write,
    count: usize,
    tested: Option<(i32, bool)>,
    cpuid: impl Fn(u32) -> [u32; 4],
) -> fmt::Result {
    const IN_ECX: [(u32, &str); 4] = [(0, "sse3"), (19, "sse4_1"), (28, "avx"), (30, "rdrand")];
    const IN_EDX: [(u32, &str); 8] =
        [(0, "fpu"), (4, "tsc"), (5, "msr"), (6, "pae"), (9, "apic"), (23, "mmx"), (25, "sse"), (26, "sse2")];
    const BRAND: core::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;
    let name = |words: &mut dyn Iterator<Item = u32>, out: &mut dyn Write| {
        let mut bytes = words.flat_map(u32::to_le_bytes).take_while(|&byte| byte != 0).skip_while(|&byte| byte == b' ');
        bytes.try_for_each(|byte| out.write_char(byte.into()))
    };
    writeln!(out, "processors\t: {count}")?;
    if let Some((cores, is_right)) = tested.filter(|_| count > 1) {
        let result = if is_right { "OK" } else { "FAIL" };
        writeln!(out, "smp parallel\t: {cores} cores, sum self-test {result}")?;
    }
    let [_, b, c, d] = cpuid(0);
    write!(out, "vendor_id\t: ")?;
    name(&mut [b, d, c].into_iter(), out)?;
    write!(out, "\nmodel name\t: ")?;
    name(&mut BRAND.flat_map(&cpuid), out)?;
    let [_, _, c, d] = cpuid(1);
    write!(out, "\nflags\t\t:")?;
    for (register, names) in [(d, &IN_EDX[..]), (c, &IN_ECX[..])] {
        for (_, name) in names.iter().filter(|(bit, _)| register >> bit & 1 != 0) {
            write!(out, " {name}")?;
        }
    }
    writeln!(out)
}
