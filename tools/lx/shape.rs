//! Compiled four times: with and without a fixed address, with and without shared libraries.

static WORDS: [u64; 256 << 10] = [0x5A; 256 << 10];

fn main() {
    let name = std::env::args().next().unwrap_or_default();
    let heap = vec![0xA5_u8; 192 << 10];
    let is_whole = std::hint::black_box(&WORDS).iter().all(|&word| word == 0x5A) && heap.iter().all(|&byte| byte == 0xA5);
    let is_low = (main as fn() as usize) < 1 << 30;
    let wants_low = name.contains("nopie");
    let result = if is_whole && is_low == wants_low { "ALL PASSED" } else { "FAILED" };
    println!("{}: {result} ({} arguments, main at {:#x})", name.trim_start_matches('/').to_uppercase(), std::env::args().count(), main as fn() as usize);
    std::process::exit(i32::from(result == "FAILED"))
}
