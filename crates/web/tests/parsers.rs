use testkit::{Fold, Recording, Rng};
use web::cookies::{Jar, Request};
use web::websocket::{self, Frame};
use web::{attributes, css, entity, http, reader};

type Part = (&'static str, fn(&mut Input));

struct Input {
    rng: Rng,
    fold: Fold,
}

impl Input {
    fn pick(&mut self, words: &[&[u8]], most: u32) -> Vec<u8> {
        (0..self.rng.below(most)).flat_map(|_| words[self.rng.below(words.len() as u32)]).copied().collect()
    }

    fn number(&mut self, number: Option<usize>) {
        self.fold.number(number.map_or(-1, |number| number as i64));
    }
}

fn attributes(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"href",
        b"HREF",
        b"id",
        b"data-href",
        b" ",
        b"\t",
        b"\n",
        b"\x0C",
        b"=",
        b"\"",
        b"'",
        b">",
        b"/",
        b"x",
        b"12",
        b"9999",
        b"class",
        b"-",
    ];
    for _ in 0..40_000 {
        let text = input.pick(WORDS, 14);
        for name in [&b"href"[..], b"id", b"class", b"x"] {
            let value = attributes::find(&text, name);
            input.number(value.map(|value| value.as_ptr() as usize - text.as_ptr() as usize));
            if let Some(value) = value {
                input.fold.bytes(value);
            }
            input.fold.number(attributes::has(&text, name));
            input.fold.number(attributes::number(&text, name));
        }
    }
}

fn entities(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"&", b"#", b"x", b"X", b";", b"amp", b"lt", b"rArr", b"larr", b"Prime", b"prime", b"bdquo", b"0", b"65",
        b"2026", b"ffffff", b"E9", b"00000", b"z",
    ];
    for code_point in 0..0x3000 {
        input.fold.byte(entity::ascii(code_point));
    }
    for i in 0..60_000 {
        let mut text = input.pick(WORDS, 8);
        if let Some(first) = text.first_mut() {
            *first = b'&';
        }
        let (byte, size) = if i % 2 != 0 { entity::decode(&text).unwrap_or_default() } else { (0, 0) };
        input.fold.number(size as i64);
        input.fold.number(byte);
        let bytes: Vec<u8> = (0..5)
            .map(|_| {
                let byte = input.rng.byte();
                if input.rng.below(4) != 0 { byte | 0x80 } else { byte }
            })
            .collect();
        let (code_point, size) = entity::utf8(&bytes[..input.rng.below(6)]);
        input.fold.number(size as i64);
        input.fold.number(code_point);
    }
}

fn styles(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"border",
        b"border-top",
        b"border-left",
        b"BORDER-RIGHT",
        b"border-bottom",
        b"color",
        b":",
        b";",
        b" ",
        b"\t",
        b"}",
        b"!important",
        b"1px",
        b"0",
        b"12",
        b"3px",
        b"none",
        b"hidden",
        b"solid",
        b"red",
        b"#f00",
        b"#zz",
        b"black",
        b"\"",
        b"rgb(1,2,3)",
        b"99999999999px",
    ];
    for _ in 0..60_000 {
        let text = input.pick(WORDS, 14);
        let value = css::property(&text, b"color");
        input.number(value.map(|value| value.as_ptr() as usize - text.as_ptr() as usize));
        if let Some(value) = value {
            input.fold.bytes(value);
        }
        let border = css::border(&text);
        input.fold.number(
            border.map_or(0, |border| u32::from(border.width) << 28 | u32::from(border.sides) << 24 | border.color),
        );
    }
}

fn selectors(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"div",
        b"P",
        b"h1",
        b".",
        b"#",
        b"[",
        b"]",
        b"=",
        b"~=",
        b"^",
        b"$=",
        b"*",
        b"\"",
        b"'",
        b":",
        b"::",
        b"root",
        b"not",
        b"(",
        b")",
        b" ",
        b">",
        b"+",
        b"~",
        b"\t",
        b"a-b",
        b"_c",
        b"href",
        b"averyveryverylongname",
        b",",
        b".big",
        b"#main",
        b"x",
    ];
    for _ in 0..200_000 {
        let text = input.pick(WORDS, 10);
        let selector = css::Selector::parse(&text);
        input.fold.number(selector.is_some());
        let Some(s) = selector else { continue };
        for part in [&*s.tag, &s.classes, &s.id, &s.attribute, &s.value, &s.inside_tag, &s.inside_classes] {
            input.fold.bytes(part);
        }
        input.fold.number(s.operator.unwrap_or(0));
        input.fold.number(css::has_classes(b"big a-b  x_c\tx", &s.classes));
        input.fold.number(css::class_count(&s.classes) as i64);
    }
}

fn responses(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"Transfer-Encoding:",
        b"transfer-encoding: ",
        b"chunked",
        b"CHUNKED",
        b"gzip, ",
        b"\r\n",
        b"\n",
        b"Location: ",
        b"location:",
        b" ",
        b"\t",
        b"http://a/b",
        b"x",
        b"4\r\n",
        b"a;q=1\r\n",
        b"0\r\n",
        b"wiki",
        b"FFFFFFFFF",
        b"\r\n\r\n",
    ];
    for _ in 0..60_000 {
        let mut text = input.pick(WORDS, 14);
        input.fold.number(http::is_chunked(&text));
        let location = http::location(&text, 39);
        input.fold.number(location.is_some());
        if let Some(location) = location {
            input.fold.bytes(location);
        }
        let size = http::dechunk(&mut text, 4096);
        input.fold.bytes(&text[..size]);
    }
}

fn cookies(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"a",
        b"b",
        b"Sid",
        b"=",
        b"=",
        b"1",
        b"long value",
        b";",
        b"; ",
        b"; Path=/x",
        b"; Path=/",
        b"; Domain=.ex.org",
        b"; domain=org",
        b"; Domain=a.ex.org",
        b"; Secure",
        b"; HttpOnly",
        b"; Max-Age=5",
        b"; max-age=-1",
        b"; Max-Age=100000",
        b"; Expires=x",
        b"\t",
        b" ",
        b"\r\nSet-Cookie: ",
        b"\r\nset-cookie:",
        b"\r\n\r\n",
    ];
    const HOSTS: [&[u8]; 6] = [b"a.ex.org", b"ex.org", b"EX.org", b"b.a.ex.org", b"org", b"nex.org"];
    const PATHS: [&[u8]; 6] = [b"/", b"/x", b"/x/y", b"/xy", b"", b"/x/"];
    let mut jar = Jar::new();
    for i in 0..60_000 {
        let text = input.pick(WORDS, 9);
        let (host, path) = (HOSTS[input.rng.below(6)], PATHS[input.rng.below(6)]);
        let now_ms = 1 + i * 10;
        let kept = if i % 3 != 0 {
            i64::from(jar.set(host, path, &text, now_ms))
        } else {
            jar.keep_all(host, path, &text, now_ms) as i64
        };
        input.fold.number(kept);
        let (host, path) = (HOSTS[input.rng.below(6)], PATHS[input.rng.below(6)]);
        let (secure, from_script) = (input.rng.below(2) == 1, input.rng.below(2) == 0);
        let mut out = [0; 200];
        let room = input.rng.below(200);
        let len = jar.header(&Request { host, path, secure, from_script, now_ms }, &mut out[..room]);
        input.fold.bytes(&out[..len]);
        if i % 5000 == 4999 {
            jar.clear();
        }
    }
}

fn pages(input: &mut Input) {
    const WORDS: &[&[u8]] = &[
        b"<main>",
        b"</main>",
        b"<article>",
        b"</article>",
        b"<article-x>",
        b"<div id=content>",
        b"<div id='bodyContent' class=x>",
        b"<DIV role=\"main\">",
        b"</div>",
        b"<div>",
        b"<p>",
        b"<!--",
        b"-->",
        b"<script>",
        b"</script>",
        b"<style>",
        b"</style >",
        b"<",
        b">",
        b"\"",
        b"Some words that a reader would like to see on this page. ",
        b"Some more words that a reader would like to see on this page. ",
        b"<section id=main>",
        b"</section>",
        b"<main-x a=1>",
        b" \n",
    ];
    for _ in 0..60_000 {
        let text = input.pick(WORDS, 24);
        let region = reader::main_region(&text);
        input.number(region.clone().map(|region| region.start));
        input.number(region.map(|region| region.end));
    }
}

fn sockets(input: &mut Input) {
    const WORDS: &[&[u8]] = &[b"HTTP/1.", b"1", b"0", b" ", b" 101 ", b"404", b" 20x", b"OK", b"\r\n"];
    let (mut out, mut back) = (vec![0; 70_100], vec![0; 70_000]);
    for i in 0..3000 {
        let len = input.rng.below(if i % 50 != 0 { 300 } else { 70_000 });
        let payload: Vec<u8> = (0..len).map(|_| input.rng.byte()).collect();
        let mask = [(); 4].map(|()| input.rng.byte());
        let room = if input.rng.below(8) != 0 { out.len() } else { input.rng.below(320) };
        let opcode = input.rng.below(16) as u8;
        let size = websocket::write_frame(opcode, &payload, (i % 2 != 0).then_some(mask), &mut out[..room]);
        input.number(size);
        let Some(size) = size else { continue };
        input.fold.bytes(&out[..size]);
        let given = if input.rng.below(4) != 0 { size } else { input.rng.below(size as u32) };
        let most = if input.rng.below(4) != 0 { back.len() } else { input.rng.below(300) };
        let (kind, header, used) = match websocket::read_frame(&out[..given], &mut back[..most]) {
            Frame::Partial => (0, None, None),
            Frame::TooLong(header) => (-1, Some(header), None),
            Frame::Whole(header, used) => (1, Some(header), Some(used)),
        };
        input.fold.number(kind);
        if let Some(header) = &header {
            input.fold.number(header.last);
            input.fold.number(header.opcode);
            input.fold.number(header.len as i64);
        }
        if let (Some(header), Some(used)) = (header, used) {
            input.fold.number(used as i64);
            input.fold.bytes(&back[..header.len as usize]);
        }
        let mut line = [0; 200];
        let len = input.rng.below(40);
        let len = websocket::base64(&payload[..len.min(payload.len())], &mut line).unwrap();
        input.fold.bytes(&line[..len]);
        let text = input.pick(WORDS, 7);
        input.fold.number(websocket::handshake_status(&text).map_or(-1, i64::from));
        let room = 99 + input.rng.below(100);
        let size = websocket::write_handshake(b"example.org:8080", b"/chat", b"a2V5", &mut out[..room]);
        input.number(size);
        if let Some(size) = size {
            input.fold.bytes(&out[..size]);
        }
    }
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("web");
    let mut input = Input { rng: Rng::new(0x3EB), fold: Fold::default() };
    let parts: [Part; 8] = [
        ("attributes", attributes),
        ("entities", entities),
        ("styles", styles),
        ("selectors", selectors),
        ("responses", responses),
        ("cookies", cookies),
        ("pages", pages),
        ("sockets", sockets),
    ];
    for (name, run) in parts {
        run(&mut input);
        recording.check_fold(name, &mut input.fold);
    }
    recording.finish();
}
