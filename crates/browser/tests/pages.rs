#![allow(clippy::unwrap_used)]

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use browser::{Browser, Certificate, HttpRequest, Platform, Surface, load};
use js::Message;
use testkit::{Fold, Recording, Rng};

const WIDTH: usize = 960;
const HEIGHT: usize = 1400;

const LINKS: usize = 8;
const BATCHES: usize = 40;
const PAGES: usize = 25;
const FRAGMENTS: u32 = 24;

#[derive(Clone, Default)]
struct Disk {
    now: Rc<Cell<u64>>,
    random_page: Vec<u8>,
}

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name)
}

fn lines(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(folder("tests/recorded/pages").join(name)).unwrap();
    text.lines().map(str::to_owned).collect()
}

impl Platform for Disk {
    fn read_file(&mut self, name: &[u8], most: usize) -> Option<Vec<u8>> {
        let name = String::from_utf8_lossy(name).trim_start_matches('/').to_uppercase();
        let mut file = match name.as_str() {
            "RANDOM" => self.random_page.clone(),
            "" => Vec::new(),
            _ => std::fs::read(folder("disk").join(name)).ok()?,
        };
        file.truncate(most);
        Some(file)
    }

    fn write_file(&mut self, _: &[u8], _: &[u8]) -> bool {
        true
    }

    fn hundredths(&mut self) -> u64 {
        self.now.get()
    }

    fn clock(&mut self) -> [i64; 6] {
        [2026, 6, 13, 12, 34, 56]
    }

    fn random_seed(&mut self) -> u64 {
        12345
    }

    fn log(&mut self, _: &[u8]) {}

    fn request(&mut self, request: &HttpRequest) -> Option<Vec<u8>> {
        let mut response = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec();
        response.extend(self.read_file(request.path, usize::MAX)?);
        Some(response)
    }

    fn connect(&mut self, _: &[u8]) -> Option<i32> {
        None
    }

    fn exchange(&mut self, _: i32, _: &[Message]) -> Option<Vec<Message>> {
        None
    }
}

fn settle(browser: &mut Browser<Disk>, disk: &Disk) {
    for _ in 0..40 {
        disk.now.set(disk.now.get() + 3);
        if let Some(url) = browser.take_wanted() {
            let mut loaded = load(&mut |request| disk.clone().request(request), &url);
            loaded.failure = b"nothing there".to_vec();
            loaded.certificate = url.starts_with(b"https://").then(|| Certificate {
                name: b"demo".to_vec(),
                expiry: b"300101000000Z".to_vec(),
                is_anchored: true,
                is_checked: true,
                fits_host: true,
            });
            browser.deliver(loaded);
        }
        browser.poll();
    }
}

fn show(browser: &mut Browser<Disk>) -> Vec<u32> {
    let mut pixels = vec![0xFF_FFFF; WIDTH * HEIGHT];
    browser.render(&mut Surface::new(&mut pixels, WIDTH));
    pixels
}

fn hash(pixels: &[u32]) -> u64 {
    let mix = |hash: u64, &pixel: &u32| (hash ^ u64::from(pixel)).wrapping_mul(0x100_0000_01B3);
    pixels.iter().fold(0xCBF2_9CE4_8422_2325, mix)
}

fn save(name: &str, pixels: &[u32]) {
    let Some(folder) = std::env::var_os("DUMP") else { return };
    let mut ppm = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
    ppm.extend(pixels.iter().flat_map(|pixel| pixel.to_be_bytes()[1..].to_vec()));
    std::fs::write(PathBuf::from(folder).join(name), ppm).unwrap();
}

fn visit(name: &str, keys: &[u8], link: usize, random_page: &[u8]) -> Option<Vec<u32>> {
    let disk = Disk { now: Rc::new(Cell::new(1000)), random_page: random_page.to_vec() };
    let mut browser = Browser::new(disk.clone(), format!("file:/{name}").as_bytes());
    settle(&mut browser, &disk);
    show(&mut browser);
    if link > browser.link_count() {
        return None;
    }
    (0..link).for_each(|_| browser.key(b'\t'));
    if link > 0 {
        browser.key(b'\n');
    }
    for &key in keys {
        browser.key(key);
        if matches!(key, b'\n' | b'\t') {
            settle(&mut browser, &disk);
            show(&mut browser);
        }
    }
    settle(&mut browser, &disk);
    Some(show(&mut browser))
}

fn unescape(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        (bytes, rest) = match (first, after) {
            (b'\\', [b'x', high, low, after @ ..]) => {
                let digits = [*high, *low];
                bytes.push(u8::from_str_radix(std::str::from_utf8(&digits).unwrap(), 16).unwrap());
                (bytes, after)
            }
            (b'\\', [escape, after @ ..]) => {
                bytes.push(match escape {
                    b'n' => b'\n',
                    b't' => b'\t',
                    _ => *escape,
                });
                (bytes, after)
            }
            _ => {
                bytes.push(first);
                (bytes, after)
            }
        };
    }
    bytes
}

#[test]
fn pages_look_as_in_c() {
    let mut recording = Recording::open("pages");
    let mut fold = Fold::default();
    let mut names: Vec<_> =
        std::fs::read_dir(folder("disk")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    for name in names.iter().filter_map(|name| name.to_str()).filter(|name| name.ends_with(".HTM")) {
        for link in 0..=LINKS {
            let Some(pixels) = visit(name, b"", link, b"") else { break };
            save(&format!("{name}-{link}.ppm"), &pixels);
            fold.number(hash(&pixels).cast_signed());
        }
        recording.check_fold(name, &mut fold);
    }
    for line in lines("keys.txt") {
        let (name, keys) = line.split_once(' ').unwrap();
        let pixels = visit(name, &unescape(keys), 0, b"").unwrap();
        fold.number(hash(&pixels).cast_signed());
        recording.check_fold(&line, &mut fold);
    }
    let fragments = lines("fragments.txt");
    let mut rng = Rng::new(27);
    for batch in 0..BATCHES {
        for _ in 0..PAGES {
            let count = rng.below(FRAGMENTS) + 1;
            let words = (0..count).map(|_| fragments[rng.below(fragments.len() as u32)].clone() + "\n");
            let page = "<html>\n".to_owned() + &words.collect::<String>();
            let pixels = visit("RANDOM", b"", 0, page.as_bytes()).unwrap();
            fold.number(hash(&pixels).cast_signed());
        }
        recording.check_fold(&format!("random {batch}"), &mut fold);
    }
    recording.finish();
}
