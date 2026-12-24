#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use browser::{Browser, Certificate, HttpRequest, Platform, Surface, load};
use js::Message;

const WIDTH: usize = 960;
const HEIGHT: usize = 1400;

struct Disk {
    folder: PathBuf,
    now: u64,
}

impl Platform for Disk {
    fn read_file(&mut self, name: &[u8], most: usize) -> Option<Vec<u8>> {
        let name = String::from_utf8_lossy(name).trim_start_matches('/').to_uppercase();
        let mut file = std::fs::read(self.folder.join(name)).ok()?;
        file.truncate(most);
        Some(file)
    }

    fn write_file(&mut self, _: &[u8], _: &[u8]) -> bool {
        true
    }

    fn hundredths(&mut self) -> u64 {
        self.now += 3;
        self.now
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
        match request.post {
            Some(post) => response.extend([post.content_type, b"|", post.body].concat()),
            None if request.path == b"/" => {}
            None => response.extend(self.read_file(request.path, usize::MAX)?),
        }
        Some(response)
    }

    fn connect(&mut self, _: &[u8]) -> Option<i32> {
        None
    }

    fn exchange(&mut self, _: i32, _: &[Message]) -> Option<Vec<Message>> {
        None
    }
}

fn disk() -> Disk {
    Disk { folder: std::env::var_os("PAGES").unwrap().into(), now: 1000 }
}

fn settle(browser: &mut Browser<Disk>) {
    for _ in 0..40 {
        if let Some(url) = browser.take_wanted() {
            let mut loaded = load(&mut |request| disk().request(request), &url);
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

#[test]
fn trace() {
    let mut names: Vec<_> = std::fs::read_dir(disk().folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.retain(|name| {
        name.ends_with("HTM") && std::env::var("ONLY").map_or(true, |only| only.split(' ').any(|only| only == name))
    });
    names.sort();
    for name in names {
        for link in 0..=8 {
            let mut browser = Browser::new(disk(), format!("file:/{name}").as_bytes());
            settle(&mut browser);
            show(&mut browser);
            if link > 0 {
                (0..link).for_each(|_| browser.key(b'\t'));
                browser.key(b'\n');
                settle(&mut browser);
            }
            let pixels = show(&mut browser);
            save(&format!("{name}-{link}.ppm"), &pixels);
            println!("{name} {link} {:016x}", hash(&pixels));
        }
    }
}
