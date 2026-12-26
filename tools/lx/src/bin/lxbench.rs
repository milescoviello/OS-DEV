use std::ffi::{c_int, c_long};
use std::fs::{File, remove_file};
use std::io::{Read, Write, pipe};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const BLOCK: usize = 64 << 10;
const MIB: usize = 1 << 20;

unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn fork() -> c_int;
    fn waitpid(id: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn _exit(code: c_int) -> !;
    fn mmap(at: usize, len: usize, protection: c_int, flags: c_int, file: c_int, offset: i64) -> *mut u8;
    fn munmap(at: *mut u8, len: usize) -> c_int;
}

fn report(name: &str, value: f64, unit: &str) {
    println!("BENCH {name} {value:.3} {unit}");
}

fn per_time(time: Duration, times: usize) -> f64 {
    time.as_secs_f64() / times as f64
}

fn mib_per_second(bytes: usize, time: Duration) -> f64 {
    bytes as f64 / MIB as f64 / time.as_secs_f64()
}

fn in_child(run: impl FnOnce() -> std::io::Result<()>) -> Child {
    // SAFETY: the child uses its copy of the memory and leaves at once.
    let id = unsafe { fork() };
    assert!(id >= 0, "fork");
    if id == 0 {
        let code = run().is_err().into();
        // SAFETY: always sound.
        unsafe { _exit(code) };
    }
    Child(id)
}

struct Child(c_int);

impl Child {
    fn end(self) {
        let mut status = 0;
        // SAFETY: the kernel writes one int.
        assert_eq!((unsafe { waitpid(self.0, &mut status, 0) }, status), (self.0, 0), "the child");
    }
}

fn system_calls() {
    const TIMES: usize = 1_000_000;
    const GETPPID: c_long = 110;
    let start = Instant::now();
    // SAFETY: always sound.
    (0..TIMES).for_each(|_| _ = unsafe { syscall(GETPPID) });
    report("system_call", per_time(start.elapsed(), TIMES) * 1e9, "ns");
}

fn switches() -> std::io::Result<()> {
    const TIMES: usize = 20_000;
    let (mut there, mut to_child) = pipe()?;
    let (mut back, mut to_parent) = pipe()?;
    let child =
        in_child(|| (0..TIMES).try_for_each(|_| there.read_exact(&mut [0]).and_then(|()| to_parent.write_all(&[0]))));
    let start = Instant::now();
    (0..TIMES).try_for_each(|_| to_child.write_all(&[0]).and_then(|()| back.read_exact(&mut [0])))?;
    report("pipe_round_trip", per_time(start.elapsed(), TIMES) * 1e6, "us");
    child.end();
    Ok(())
}

fn read_all(mut from: impl Read, most: usize) -> std::io::Result<usize> {
    let mut block = vec![0; BLOCK];
    let mut all = 0;
    while all < most {
        match from.read(&mut block)? {
            0 => break,
            len => all += len,
        }
    }
    Ok(all)
}

fn pipe_throughput() -> std::io::Result<()> {
    const LEN: usize = 256 * MIB;
    let (reader, mut writer) = pipe()?;
    let block = vec![0; BLOCK];
    let child = in_child(|| (0..LEN / BLOCK).try_for_each(|_| writer.write_all(&block)));
    drop(writer);
    let start = Instant::now();
    let all = read_all(reader, usize::MAX)?;
    report("pipe", mib_per_second(all, start.elapsed()), "MiB/s");
    child.end();
    Ok(())
}

fn memory() {
    const ROUNDS: usize = 8;
    const LEN: usize = 64 * MIB;
    const PAGE: usize = 4096;
    let start = Instant::now();
    for _ in 0..ROUNDS {
        // SAFETY: the kernel picks an unused place, and nothing keeps a pointer to it.
        unsafe {
            let area = mmap(0, LEN, 3, 0x22, -1, 0);
            assert_ne!(area.addr(), usize::MAX, "mmap");
            (0..LEN).step_by(PAGE).for_each(|at| area.add(at).write_volatile(1));
            munmap(area, LEN);
        }
    }
    report("new_page", per_time(start.elapsed(), ROUNDS * (LEN / PAGE)) * 1e9, "ns");
}

fn processes() {
    const TIMES: usize = 500;
    let start = Instant::now();
    (0..TIMES).for_each(|_| in_child(|| Ok(())).end());
    report("fork_and_wait", per_time(start.elapsed(), TIMES) * 1e6, "us");
}

fn files() -> std::io::Result<()> {
    const LEN: usize = 64 * MIB;
    let mut file = File::create("/tmp/bench")?;
    let block = vec![0; BLOCK];
    let start = Instant::now();
    (0..LEN / BLOCK).try_for_each(|_| file.write_all(&block))?;
    file.sync_all()?;
    report("ext2_write", mib_per_second(LEN, start.elapsed()), "MiB/s");
    let program = File::open("/usr/bin/node")?;
    let start = Instant::now();
    let all = read_all(program, LEN)?;
    report("ext2_read", mib_per_second(all, start.elapsed()), "MiB/s");
    remove_file("/tmp/bench")
}

fn network() -> std::io::Result<()> {
    const LEN: usize = 64 * MIB;
    let server = TcpListener::bind("127.0.0.1:7777")?;
    let serve = std::thread::spawn(move || {
        let (mut client, _) = server.accept()?;
        read_all(&mut client, usize::MAX)?;
        client.write_all(&[1])
    });
    let mut client = TcpStream::connect("127.0.0.1:7777")?;
    let block = vec![0; BLOCK];
    let start = Instant::now();
    (0..LEN / BLOCK).try_for_each(|_| client.write_all(&block))?;
    client.shutdown(Shutdown::Write)?;
    client.read_exact(&mut [0])?;
    report("tcp_loopback", mib_per_second(LEN, start.elapsed()), "MiB/s");
    serve.join().expect("the server")
}

fn main() -> std::io::Result<()> {
    system_calls();
    switches()?;
    pipe_throughput()?;
    memory();
    processes();
    files()?;
    network()?;
    println!("BENCH end");
    Ok(())
}
