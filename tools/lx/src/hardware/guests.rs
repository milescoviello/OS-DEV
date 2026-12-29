mod code;
mod machine;

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::linux::Ending;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::signals::{Context, on_signal};
use crate::waits::{signal_thread, thread_id};
use code::*;
use machine::*;

fn out(port: u16, bytes: &[u8]) -> Exit {
    Exit::Out(port, std::array::from_fn(|at| bytes.get(at).copied().unwrap_or(0)))
}

fn exits_until_halt(cpu: &Cpu, answer: impl Fn(&Exit) -> Vec<u8>) -> Vec<Exit> {
    const MOST: usize = 100;
    let mut exits = Vec::new();
    while exits.len() < MOST {
        let exit = cpu.run().unwrap_or_else(|error| Exit::Other(u32::MAX, error as u64));
        exits.push(exit);
        match exit {
            Exit::In(..) => cpu.answer_in(&answer(&exit)),
            Exit::Read(..) => {
                let mut bytes = answer(&exit);
                bytes.resize(8, 0);
                cpu.answer_read(u64::from_le_bytes(bytes.try_into().expect("eight bytes")));
            }
            Exit::Halt | Exit::Other(..) | Exit::Shutdown => break,
            _ => {}
        }
    }
    exits
}

fn check_real_mode(report: &mut Report) {
    const PORT: u16 = 0x3F8;
    const OLD_SCREEN: u64 = 0xA_0000;
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.put(CODE, blob!(guest_ports guest_ports_end));
    machine.put(TEXT, b"guest");
    machine.set_region(0, 0, 0, 0, 0).expect("the region goes");
    machine.set_region(0, 0, OLD_SCREEN, machine.memory.address(), 0).expect("a smaller one comes");
    cpu.use_real_mode();
    let exits = exits_until_halt(&cpu, |exit| match exit {
        Exit::In(_, 1, _) => vec![0x41],
        Exit::In(_, bytes, count) => (0..*bytes as u32 * count).map(|at| at as u8 + 1).collect(),
        _ => vec![0x99],
    });
    let single = |exit: &Exit| matches!(exit, Exit::Out(..) | Exit::In(..));
    let (first, strings) = exits.split_at(exits.len().min(3));
    report.check_eq(
        first,
        [Exit::In(PORT, 1, 1), out(PORT, &[0x42]), out(PORT, &0x89AB_CDEF_u32.to_le_bytes())],
        "a guest in real mode uses a port",
    );
    let written: Vec<u8> = strings
        .iter()
        .take_while(|exit| matches!(exit, Exit::Out(..)))
        .flat_map(|exit| {
            if let Exit::Out(_, bytes) = exit {
                bytes.iter().copied().filter(|&byte| byte != 0).collect()
            } else {
                vec![]
            }
        })
        .collect();
    report.check_eq(written, b"guest", "...writes a string to it");
    let taken = machine.word(TAKEN).to_le_bytes();
    let is_whole = strings.iter().any(|exit| matches!(exit, Exit::In(_, 2, 4)));
    let expected = if is_whole { [1, 2, 3, 4, 5, 6, 7, 8] } else { [1, 2, 1, 2, 1, 2, 1, 2] };
    report.check_eq(taken, expected, "...and reads one");
    let devices: Vec<_> = exits.iter().filter(|exit| !single(exit)).collect();
    let expected = [&Exit::Write(0xA_0010, 2, 0x1234), &Exit::Read(0xA_0020, 1), &Exit::Halt];
    report.check_eq(devices, expected, "it writes and reads where there is no memory, and halts");
    let after = exits_until_halt(&cpu, |_| vec![]);
    report.check_eq(after, [out(PORT, &[7]), Exit::Halt], "...and goes on behind the halt");
}

fn check_devices(report: &mut Report) {
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.fill_tables();
    machine.put(CODE, blob!(guest_devices guest_devices_end));
    for (at, number) in (NUMBERS..).step_by(8).zip([11_u64, 22, 33]) {
        machine.put(at, &number.to_le_bytes());
    }
    cpu.use_long_mode(STACK);
    let exits = exits_until_halt(&cpu, |exit| {
        let Exit::Read(address, _) = *exit else { return vec![] };
        match address - DEVICE {
            16 => u64::MAX.to_le_bytes().to_vec(),
            6 => 0x8001_u16.to_le_bytes().to_vec(),
            offset => (0xC0_u64 + offset).to_le_bytes().to_vec(),
        }
    });
    let write = |offset, bytes, value| Exit::Write(DEVICE + offset, bytes, value);
    let read = |offset, bytes| Exit::Read(DEVICE + offset, bytes);
    let expected = [
        write(0, 4, 0x1122_3344),
        read(8, 4),
        read(16, 8),
        write(16, 8, 4),
        read(3, 1),
        read(6, 2),
        read(24, 4),
        write(24, 4, 0xDA),
        write(0x100, 8, 11),
        write(0x108, 8, 22),
        write(0x110, 8, 33),
        read(0x200, 4),
        read(0x204, 4),
        read(40, 4),
        Exit::Halt,
    ];
    report.check_eq(exits, expected, "a guest in long mode uses a device in memory");
    let registers = cpu.registers();
    let found = [registers[RAX], registers[R8], registers[R8 + 1], registers[R8 + 2]];
    report.check_eq(found, [0xC8, 0xD8, 0xFFFF_FFFF_FFFF_8001, 1], "...and gets what it answers");
    report.check_eq(machine.word(COPIES), 0x2C4_0000_02C0, "...also into its memory");
}

fn check_state(report: &mut Report) {
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.fill_tables();
    machine.put(CODE, blob!(guest_state guest_state_end));
    machine.put(NUMBERS, &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0]);
    cpu.use_long_mode(STACK);
    let exits = exits_until_halt(&cpu, |_| vec![]);
    report.check_eq(exits, [Exit::Halt], "a guest changes its own state without its program");
    let registers = cpu.registers();
    report.check_eq(registers[R8], 0xFFFF_FFFF_0000_1234, "...a numbered register");
    report.check_eq(registers[R8 + 1], u64::from(u32::from_le_bytes(*b"KVMK")), "...cpuid says where it runs");
    report.check_eq(registers[R8 + 2], 0x620, "...a control register");
    report.check_eq(
        [machine.word(COPIES), machine.word(COPIES + 8)],
        [0x4_0000_0002, 0x8_0000_0006],
        "...SSE registers",
    );
    report.check_eq([registers[R8 + 4], registers[R8 + 5]], [0x5555, 0], "...a debug register and the priority");
    let own: u32 = {
        let mut value = 0;
        // SAFETY: copies the lower half of a register that the ABI lets a function use.
        unsafe { std::arch::asm!("movd xmm15, {0:e}", "movd {0:e}, xmm15", inout(reg) value, out("xmm15") _) };
        value += 1;
        value
    };
    report.check_eq(own, 1, "the registers of the program stay its own");
}

fn check_events(report: &mut Report) {
    const HANDLERS: usize = 4;
    const WANTS_WINDOW: usize = 0;
    const IS_READY: usize = 12;
    const VECTOR: u32 = 0x40;
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    let code = blob!(guest_faults guest_faults_end);
    machine.fill_tables();
    machine.put(CODE, code);
    let first = CODE + (code.len().next_multiple_of(64) - 64 * HANDLERS) as u64;
    for (vector, address) in [6, 14, 13, VECTOR as usize].into_iter().zip((first..).step_by(64)) {
        machine.set_vector(vector, address);
    }
    cpu.use_long_mode(STACK);
    machine.put_segments(STACK + 0x100);
    cpu.set_table(STACK + 0x100, 0x17);
    let mut sent = 0;
    let mut windows = 0;
    let end = Instant::now() + Duration::from_secs(5);
    let last = loop {
        cpu.shared.set(WANTS_WINDOW, u8::from(sent < 3));
        match cpu.run() {
            Ok(Exit::WindowIsOpen) if sent < 3 => {
                windows += 1;
                assert_eq!(cpu.shared.get::<u8>(IS_READY), 1);
                cpu.interrupt(VECTOR).expect("KVM_INTERRUPT");
                sent += 1;
            }
            other if Instant::now() > end => break other,
            Ok(Exit::WindowIsOpen) => {}
            other => break other,
        }
    };
    report.check_eq(last, Ok(Exit::Halt), "a guest handles its own exceptions");
    let count = |vector: u64| machine.word(COUNTS + 8 * vector);
    report.check_eq([count(6), count(14), count(13)], [1, 1, 1], "...an unknown instruction, a page and a register");
    let details = [machine.word(COUNTS + 0x800), machine.word(COUNTS + 0x808), machine.word(COUNTS + 0x810)];
    report.check_eq(details, [NOWHERE + 8, 0, 0], "...with their address and error code");
    report.check_eq((windows, count(VECTOR.into())), (3, 3), "...and three interrupts when it lets them in");
}

fn check_two(report: &mut Report) {
    let machine = Machine::new().expect("a machine");
    machine.fill_tables();
    machine.put(CODE, blob!(guest_count guest_count_end));
    let cpus = [machine.cpu(0), machine.cpu(1)];
    let ended = scope(|scope| {
        let threads = [0, 1].map(|number| {
            let cpu = &cpus[number];
            scope.spawn(move || {
                cpu.use_long_mode(STACK + 0x1000 * number as u64);
                cpu.run()
            })
        });
        threads.map(|thread| thread.join().ok())
    });
    report.check_eq(ended, [Some(Ok(Exit::Halt)); 2], "two virtual CPUs run at once");
    report.check_eq(machine.word(COUNTS), 400_000, "...and count together");
}

fn check_memory(report: &mut Report) {
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.fill_tables();
    machine.put(CODE, blob!(guest_exchange guest_exchange_end));
    machine.put(NUMBERS, &5_u64.to_le_bytes());
    cpu.use_long_mode(STACK);
    let number = || match cpu.run() {
        Ok(Exit::Out(_, bytes)) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        _ => u32::MAX,
    };
    machine.take_written();
    report.check_eq([number(), number()], [5, 6], "a guest sees the memory of its program");
    report.check_eq(machine.word(COPIES), 6, "...and the program that of the guest");
    let written = machine.take_written();
    report.check(written.contains(&(COPIES / PAGE as u64)), "the page that the guest wrote is known as written");
    report.check_eq(machine.take_written().contains(&(COPIES / PAGE as u64)), false, "...once");
    number();
    number();
    report.check(machine.take_written().contains(&(COPIES / PAGE as u64)), "...and again after the next write");
    let child = in_child(|| {
        sleep(Duration::from_millis(100));
        i32::from(machine.word(NUMBERS) != 5)
    });
    machine.put(NUMBERS, &70_u64.to_le_bytes());
    let after_fork = [number(), number()];
    report.check_eq((after_fork, machine.word(COPIES)), ([70, 71], 71), "they still share it after a fork");
    report.check_eq(child.wait(), Ending::Exit(0), "...and the child keeps what it had");
    let more = Map::anonymous(PAGE);
    let place = |start| machine.set_region(1, start, PAGE as u64, more.address(), 0);
    report.check_eq(place(0x1000), Err(EEXIST), "two regions cannot overlap");
    report.check_eq([place(0x20_0000), machine.set_region(1, 0x20_0000, 0, 0, 0)], [Ok(0); 2], "one comes and goes");
}

fn check_leaving(report: &mut Report) {
    const SIGNAL: i32 = 10;
    const LEAVES_AT_ONCE: usize = 1;
    const LONGEST_START: Duration = Duration::from_secs(10);
    extern "C" fn note(_: i32, _: *mut u8, _: *mut Context) {}
    on_signal(SIGNAL, note);
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.fill_tables();
    machine.put(CODE, blob!(guest_forever guest_forever_end));
    cpu.use_long_mode(STACK);
    cpu.shared.set(LEAVES_AT_ONCE, 1_u8);
    report.check_eq((cpu.run(), machine.word(COUNTS)), (Err(EINTR), 0), "a program can ask to come back at once");
    cpu.shared.set(LEAVES_AT_ONCE, 0_u8);
    let thread = thread_id();
    let ended = scope(|scope| {
        let signal = scope.spawn(|| {
            let start = Instant::now();
            while machine.word(COUNTS) == 0 && start.elapsed() < LONGEST_START {
                sleep(Duration::from_millis(1));
            }
            signal_thread(thread, SIGNAL).expect("tgkill");
            Instant::now()
        });
        let ended = cpu.run();
        signal.join().map(|sent| (ended, sent.elapsed())).expect("the thread that sends the signal")
    });
    report.check_eq(ended.0, Err(EINTR), "a signal ends the run of a guest that never stops");
    report.check(ended.1 < Duration::from_millis(500), format_args!("...after {:.0?}", ended.1));
    report.check(machine.word(COUNTS) > 0, "...which had run until then");
}

fn check_storm(report: &mut Report) {
    const SIGNAL: i32 = 10;
    const VECTOR: u32 = 0x40;
    const PART: u64 = 0x10_0000;
    const WANTS_WINDOW: usize = 0;
    const LONGEST: Duration = Duration::from_secs(20);
    extern "C" fn note(_: i32, _: *mut u8, _: *mut Context) {}
    on_signal(SIGNAL, note);
    let machine = Machine::new().expect("a machine");
    let code = blob!(guest_storm guest_storm_end);
    machine.fill_tables();
    machine.put(CODE, code);
    machine.set_vector(VECTOR as usize, CODE + (code.len().next_multiple_of(64) - 64) as u64);
    machine.put_segments(STACK + 0x100);
    let cpus = [machine.cpu(0), machine.cpu(1)];
    let is_over = AtomicBool::new(false);
    let threads = [const { AtomicI32::new(0) }; 2];
    let start = Instant::now();
    let run = |number: usize| {
        let cpu = &cpus[number];
        cpu.use_long_mode(STACK - 0x800 * number as u64);
        cpu.set_table(STACK + 0x100, 0x17);
        threads[number].store(thread_id(), SeqCst);
        let mut turns = 0_u64;
        loop {
            cpu.shared.set(WANTS_WINDOW, u8::from(turns.is_multiple_of(16)));
            match cpu.run() {
                Ok(Exit::Halt) => break Ok(turns),
                Ok(Exit::WindowIsOpen) => _ = cpu.interrupt(VECTOR),
                Ok(Exit::Other(kind, detail)) => break Err((kind, detail)),
                Ok(Exit::Shutdown) => break Err((0, 0)),
                Ok(_) | Err(_) if start.elapsed() < LONGEST => {}
                Ok(_) | Err(_) => break Err((1, turns)),
            }
            turns += 1;
        }
    };
    let ended = scope(|scope| {
        let runs = [0, 1].map(|number| {
            let run = &run;
            scope.spawn(move || run(number))
        });
        let changes = scope.spawn(|| {
            let mut changes = 0;
            while !is_over.load(SeqCst) {
                let more = Map::anonymous(PAGE);
                machine.set_region(2, PART * 2, PAGE as u64, more.address(), 0).expect("a region");
                machine.set_region(2, PART * 2, 0, 0, 0).expect("a region goes");
                machine.take_written();
                for thread in threads.iter().map(|thread| thread.load(SeqCst)).filter(|&thread| thread != 0) {
                    signal_thread(thread, SIGNAL).ok();
                }
                changes += 1;
                sleep(Duration::from_micros(300));
            }
            changes
        });
        let ended = runs.map(|run| run.join().unwrap_or(Err((2, 0))));
        is_over.store(true, SeqCst);
        (ended, changes.join().unwrap_or(0))
    });
    let is_right = ended.0.iter().all(Result::is_ok);
    report.check(is_right, format_args!("two virtual CPUs stay well in a storm: {ended:?} in {:.0?}", start.elapsed()));
}

fn check_chips(report: &mut Report) {
    const SIGNAL: i32 = 10;
    /// A stop of the guest takes a millisecond when this system runs in a virtual machine itself.
    const ALARM: Duration = Duration::from_secs(10);
    const PORT: u16 = 0x3F8;
    const LINE_OF_BOTH: u32 = 5;
    const OLD_LINE: u32 = 6;
    const FROM_OLD_CHIP: u64 = 0x56;
    extern "C" fn note(_: i32, _: *mut u8, _: *mut Context) {}
    on_signal(SIGNAL, note);
    let machine = Machine::with_chips();
    let code = blob!(guest_chips guest_chips_end);
    machine.fill_tables();
    machine.put(CODE, code);
    machine.put(SECOND, blob!(guest_second guest_second_end));
    machine.put_segments(STACK + 0x100);
    let first = CODE + (code.len().next_multiple_of(64) - 64 * 3) as u64;
    for (vector, address) in [0x40, 0x41, FROM_OLD_CHIP as usize].into_iter().zip((first..).step_by(64)) {
        machine.set_vector(vector, address);
    }
    let cpus = [machine.cpu(0), machine.cpu(1)];
    let second = AtomicI32::new(0);
    let is_over = AtomicBool::new(false);
    let start = Instant::now();
    let own = thread_id();
    let (exits, last) = scope(|scope| {
        let waits = scope.spawn(|| {
            second.store(thread_id(), SeqCst);
            loop {
                let ended = cpus[1].run();
                if is_over.load(SeqCst) || !matches!(ended, Err(EINTR | EAGAIN)) {
                    break ended;
                }
            }
        });
        let alarm = scope.spawn(|| {
            while !is_over.load(SeqCst) && start.elapsed() < ALARM {
                sleep(Duration::from_millis(5));
            }
            if !is_over.load(SeqCst) {
                signal_thread(own, SIGNAL).ok();
            }
        });
        cpus[0].use_long_mode(STACK);
        cpus[0].set_table(STACK + 0x100, 0x17);
        let mut exits = Vec::new();
        loop {
            let exit = cpus[0].run();
            exits.push(exit);
            match exit {
                Ok(Exit::Out(PORT, [1, ..])) => machine.pulse(LINE_OF_BOTH),
                Ok(Exit::Out(PORT, [2, ..])) => machine.pulse(OLD_LINE),
                _ => break,
            }
        }
        is_over.store(true, SeqCst);
        signal_thread(second.load(SeqCst), SIGNAL).expect("tgkill");
        alarm.join().ok();
        (exits, waits.join().ok())
    });
    let expected = [1, 2, 3].map(|number| Ok(out(PORT, &[number])));
    let counts = [COUNTS + 0x200, COUNTS + 0x208, COUNTS + 0x2B0].map(|at| machine.word(at));
    report.check_eq(exits, expected, "a guest uses interrupt controllers that are in the kernel");
    report.check_eq(machine.word(COUNTS + 0x100) as u32, 0x55, "...starts its second CPU itself");
    report.check(counts[0] >= 5, format_args!("...wakes up for {} ticks of its timer", counts[0]));
    report.check_eq([counts[1], counts[2]], [1, 1], "...and for the lines of devices, new and old");
    report.check_eq(last, Some(Err(EINTR)), "a CPU that halts for good stays in the kernel until a signal");
    let time = start.elapsed();
    report.check(time < ALARM * 8 / 10, format_args!("all that takes {time:.0?}"));
}

fn check_refusals(report: &mut Report) {
    const UNKNOWN: u64 = 0xAEFF;
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    report.check_eq([machine.ask(UNKNOWN, 0), cpu.ask(UNKNOWN, 0)], [Err(EINVAL); 2], "unknown requests are refused");
    report.check_eq([machine.has(3), machine.has(9999)], [1, 0], "...and unknown extensions are not there");
    let child = in_child(|| match cpu.run() {
        Err(5) => 0,
        _ => 1,
    });
    report.check_eq(child.wait(), Ending::Exit(0), "another process cannot run a virtual CPU");
}

fn measure(report: &mut Report) {
    const COUNT: u32 = 20_000;
    let machine = Machine::new().expect("a machine");
    let cpu = machine.cpu(0);
    machine.fill_tables();
    let time = |code: &[u8]| {
        machine.put(CODE, code);
        cpu.use_long_mode(STACK);
        let start = Instant::now();
        let mut exits = 0;
        while !matches!(cpu.run(), Ok(Exit::Halt) | Err(_)) {
            exits += 1;
        }
        (start.elapsed() / COUNT, exits)
    };
    let (port, exits) = time(blob!(guest_ports_fast guest_ports_fast_end));
    let (cpuid, _) = time(blob!(guest_cpuid_fast guest_cpuid_fast_end));
    report.check_eq(exits, COUNT, format_args!("a port takes {port:.0?} with its program, cpuid {cpuid:.0?} without"));
}

pub fn lxkvm(_: &[String]) -> i32 {
    let mut report = Report::new("LXKVM");
    let Some(machine) = Machine::new() else {
        report.say("needs a CPU that can run virtual machines");
        return 0;
    };
    report.check_eq(machine.ask(0xAE00, 0), Ok(12), "the interface has the version that programs know");
    drop(machine);
    check_real_mode(&mut report);
    check_devices(&mut report);
    check_state(&mut report);
    check_events(&mut report);
    check_two(&mut report);
    check_memory(&mut report);
    check_leaving(&mut report);
    check_storm(&mut report);
    check_chips(&mut report);
    check_refusals(&mut report);
    measure(&mut report);
    report.finish()
}
