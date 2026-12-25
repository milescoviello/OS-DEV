use testkit::{Fold, Recording, Rng};
use web::url;

const ALPHABET: &[u8] = b"htps:/.com?#=&abcXY01//data:file:";
const URLS: [&str; 26] = [
    "http://example.com/path?q=1",
    "https://a.b.c/",
    "https://host",
    "nohostonly",
    "http://x.com",
    "https://",
    "http://",
    "///",
    "h",
    "",
    "https://very-long-host-name-that-exceeds-small-buffers.example.com/p",
    "://x",
    "/",
    "example.com:8080",
    "h:",
    "h:0",
    "h:65535",
    "h:65536",
    "h:80x",
    "h:8x0",
    "/page.html#section",
    "/search?q=x#top",
    "/p#a#b",
    "http://e.com/a/b/p.html",
    "http://e.com/login?next=/acct/settings",
    "https://e.com/a/b?old=1#x/y",
];
const REFERENCES: [&str; 18] = [
    "img.png",
    "/root.png",
    "http://other.com/a.png",
    "HTTPS://Other.com/a/../b",
    "//cdn.com/a/./b/../c.png",
    "?page=2",
    "data:image/png;base64,AAAA",
    "FILE:///etc/passwd",
    "../up.png",
    "../../top.png",
    "./here.png",
    "../../../x.png",
    "..",
    ".",
    "a/..",
    "/..//../a",
    "http://o.com/a/../b.png?x=../y#../z",
    "",
];

fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn split(fold: &mut Fold, url: &[u8], size: usize) {
    let (host, path) = url::split(url, size - 1);
    fold.bytes(host);
    fold.bytes(path.unwrap_or(b"/"));
}

fn host_port(fold: &mut Fold, authority: &[u8], size: usize, default: i32) {
    let (host, port) = url::host_port(authority, size - 1, default);
    fold.bytes(host);
    fold.number(port);
}

fn request_path(fold: &mut Fold, path: &[u8], size: usize) {
    let target = url::request_path(path);
    fold.bytes(&target[..target.len().min(size - 1)]);
}

fn resolve(fold: &mut Fold, base: &[u8], reference: &[u8], size: usize) {
    let mut out = vec![0; size - 1];
    let len = url::resolve(base, reference, &mut out);
    fold.number(i32::from(len.is_some()));
    if let Some(len) = len {
        fold.bytes(&out[..len]);
    }
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("url");
    let mut fold = Fold::default();
    for url in URLS.map(str::as_bytes) {
        for size in 1..=80 {
            split(&mut fold, url, size);
            host_port(&mut fold, url, size, 443);
            request_path(&mut fold, url, size);
        }
    }
    recording.check_fold("urls", &mut fold);
    for base in URLS.map(str::as_bytes) {
        for reference in REFERENCES.map(str::as_bytes) {
            (1..=80).for_each(|size| resolve(&mut fold, base, reference, size));
        }
    }
    recording.check_fold("sources", &mut fold);

    let mut rng = Rng::new(0x1234);
    for batch in 0..40 {
        for _ in 0..10_000 {
            let (len, base_len, plain) = (rng.below(48), rng.below(32), rng.below(2) == 1);
            let text: Vec<u8> =
                (0..len).map(|_| if plain { rng.pick(ALPHABET) } else { rng.below(256) as u8 }).collect();
            let base: Vec<u8> = (0..base_len).map(|_| rng.pick(ALPHABET)).collect();
            split(&mut fold, c_string(&text), 1 + rng.below(32));
            host_port(&mut fold, c_string(&text), 1 + rng.below(16), 80);
            request_path(&mut fold, c_string(&text), 1 + rng.below(24));
            resolve(&mut fold, &base, &text, 1 + rng.below(40));
        }
        recording.check_fold(&format!("random {batch}"), &mut fold);
    }
    recording.finish();
}

#[test]
fn a_port_outside_the_range_falls_back_to_the_default() {
    assert_eq!(url::host_port(b"h:65535", 64, 80), (&b"h"[..], 65535));
    assert_eq!(url::host_port(b"h:65536", 64, 80), (&b"h"[..], 80));
    assert_eq!(url::host_port(b"h:0", 64, 80), (&b"h"[..], 80));
    assert_eq!(url::host_port(b"h:8x0", 64, 80), (&b"h"[..], 80));
}

#[test]
fn dot_segments_stop_at_the_root() {
    let mut out = [0; 64];
    let len = url::resolve(b"http://e.com/a/b/p.html", b"../../../x.png", &mut out).unwrap();
    assert_eq!(&out[..len], b"http://e.com/x.png");
}
