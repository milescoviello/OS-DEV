use std::io::Write;
use std::process::{Command, Stdio};

use codec::deflate::{Matcher, deflate};
use codec::{gzip, inflate::inflate, tar, zip};
use testkit::Rng;

const ROOM: usize = 1 << 20;

/// `None` when this machine does not have the program.
fn output_of(program: &str, arguments: &[&str], input: &[u8]) -> Option<Vec<u8>> {
    let mut command = Command::new(program);
    let mut child = command.args(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
    child.stdin.take().expect("its input").write_all(input).expect("the input is taken");
    let output = child.wait_with_output().expect("the program ends");
    assert!(output.status.success(), "{program} failed");
    Some(output.stdout)
}

fn inputs() -> Vec<Vec<u8>> {
    const WORDS: [&[u8]; 6] = [b"the ", b"quick ", b"brown ", b"deflate ", b"kernel ", b"hello world "];
    let mut rng = Rng::new(0x1234_5678);
    let repeated = |period: usize| (0..50_000).map(|at| ((at % period) * 7 + 3) as u8).collect();
    let mut inputs: Vec<Vec<u8>> = (1..=300).step_by(37).map(repeated).collect();
    inputs.extend((0..18).map(|power| vec![0xAB; (1 << power) + 1]));
    inputs.extend((0..=4200).step_by(7).map(|len| (0..len).map(|at| (at * 31 + rng.below(16)) as u8).collect()));
    inputs.extend((0..6).map(|_| (0..rng.below(100_000)).map(|_| rng.byte()).collect()));
    inputs.push((0..20_000).flat_map(|_| WORDS[rng.below(6)]).copied().collect());
    inputs.push((0..199_999).map(|at| if at / 1000 % 2 == 1 { rng.byte() } else { 0x55 }).collect());
    inputs
}

#[test]
fn what_is_compressed_comes_back() {
    let mut matcher = Box::new(Matcher::new());
    let (mut packed, mut out) = (vec![0; ROOM], vec![0; ROOM]);
    for input in inputs() {
        let len = gzip::compress(&mut matcher, &input, &mut packed).expect("room");
        assert_eq!(gzip::decompress(&packed[..len], &mut out), Some(input.len()));
        assert!(out.starts_with(&input));
        let len = deflate(&mut matcher, &input, &mut packed).expect("room");
        assert_eq!(inflate(&packed[..len], &mut out), Some(input.len()));
        assert!(out.starts_with(&input));
    }
}

#[test]
fn too_little_room_is_an_error() {
    let mut matcher = Box::new(Matcher::new());
    let mut rng = Rng::new(9);
    for input in [b"compress me please, ".repeat(250), (0..1500).map(|_| rng.byte()).collect(), Vec::new()] {
        let mut packed = vec![0; ROOM];
        let len = gzip::compress(&mut matcher, &input, &mut packed).expect("room");
        assert!((0..len).all(|room| gzip::compress(&mut matcher, &input, &mut packed[..room]).is_none()));
        assert_eq!(gzip::compress(&mut matcher, &input, &mut packed[..len]), Some(len));
    }
}

#[test]
fn gzip_reads_what_is_compressed() {
    let input = b"DEFLATE interop: the quick brown fox. ".repeat(2000);
    let mut packed = vec![0; ROOM];
    let len = gzip::compress(&mut Box::new(Matcher::new()), &input, &mut packed).expect("room");
    if let Some(output) = output_of("gzip", &["-dc"], &packed[..len]) {
        assert_eq!(output, input);
    }
}

type Files = Vec<(Vec<u8>, Vec<u8>)>;

fn unzip(archive: &[u8]) -> Option<Files> {
    let mut files = Files::new();
    let count = zip::extract(archive, &mut vec![0; ROOM], |name, data| files.push((name.to_vec(), data.to_vec())))?;
    assert_eq!(count, files.len());
    Some(files)
}

fn untar(archive: &[u8]) -> Option<Files> {
    let mut files = Files::new();
    tar::extract(archive, |name, data| files.push((name.to_vec(), data.to_vec())))?;
    Some(files)
}

fn survives_damage(archive: &[u8], read: fn(&[u8]) -> Option<Files>, signatures: &[[u8; 4]]) {
    let mut rng = Rng::new(0xC0_FFEE);
    (0..archive.len()).for_each(|len| _ = read(&archive[..len]));
    let mut damaged = archive.to_vec();
    for at in 0..archive.len() {
        damaged[at] ^= 0xFF;
        read(&damaged);
        damaged[at] = archive[at];
    }
    for _ in 0..10_000 {
        let places: Vec<usize> = (0..=rng.below(4)).map(|_| rng.below(archive.len() as u32)).collect();
        places.iter().for_each(|&at| damaged[at] = rng.byte());
        read(&damaged);
        places.iter().for_each(|&at| damaged[at] = archive[at]);
    }
    for _ in 0..10_000 {
        let mut noise: Vec<u8> = (0..rng.below(2048)).map(|_| rng.byte()).collect();
        if let Some(place) = noise.last_chunk_mut().filter(|_| !signatures.is_empty()) {
            *place = signatures[rng.below(signatures.len() as u32)];
        }
        read(&noise);
    }
}

#[test]
fn archives_of_zip_are_read() {
    const SCRIPT: &[u8] = b"
import io, sys, zipfile
out = io.BytesIO()
with zipfile.ZipFile(out, 'w') as archive:
    for name, content, how in [('hello.txt', b'hi', 8), ('big.txt', b'ABCD' * 16384, 8), ('empty.txt', b'', 8),
                               ('sub/x.txt', b'nested', 8), ('stored.bin', bytes(range(256)) * 4, 0), ('sub/', b'', 0)]:
        archive.writestr(zipfile.ZipInfo(name), content, how)
    archive.comment = b'a comment at the end'
sys.stdout.buffer.write(out.getvalue())
";
    let Some(archive) = output_of("python3", &["-"], SCRIPT) else { return };
    let stored: Vec<u8> = (0..4).flat_map(|_| 0..=255).collect();
    let expected = [
        (&b"hello.txt"[..], &b"hi"[..]),
        (b"big.txt", &b"ABCD".repeat(16_384)),
        (b"empty.txt", b""),
        (b"sub/x.txt", b"nested"),
        (b"stored.bin", &stored),
    ];
    assert_eq!(unzip(&archive), Some(expected.map(|(name, data)| (name.to_vec(), data.to_vec())).to_vec()));
    assert_eq!(zip::extract(&archive, &mut [0], |_, _| {}), None);
    survives_damage(&archive, unzip, &[*b"PK\x05\x06", *b"PK\x01\x02", *b"PK\x03\x04"]);
}

#[test]
fn archives_of_tar_are_read() {
    const SCRIPT: &[u8] = b"
import io, sys, tarfile
with tarfile.open(fileobj=sys.stdout.buffer, mode='w|', format=tarfile.USTAR_FORMAT) as archive:
    for name, content in [('hello.txt', b'hello tar\\n'), ('big.txt', b'X' * 5000), ('sub/y.txt', b'nested tar file')]:
        entry = tarfile.TarInfo(name)
        entry.size = len(content)
        archive.addfile(entry, io.BytesIO(content))
";
    let Some(archive) = output_of("python3", &["-"], SCRIPT) else { return };
    let expected =
        [(&b"hello.txt"[..], &b"hello tar\n"[..]), (b"big.txt", &[b'X'; 5000]), (b"sub/y.txt", b"nested tar file")];
    assert_eq!(untar(&archive), Some(expected.map(|(name, data)| (name.to_vec(), data.to_vec())).to_vec()));
    survives_damage(&archive, untar, &[]);
}
