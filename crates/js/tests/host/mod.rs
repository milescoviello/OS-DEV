use std::collections::BTreeMap;

use js::{Content, Drawing, Element, Host, Message, Reply, Request};

#[derive(Default)]
pub struct TestHost {
    pub drawings: String,
    stored: BTreeMap<Vec<u8>, Vec<u8>>,
    contents: BTreeMap<String, Vec<u8>>,
    classes: BTreeMap<i32, Vec<u8>>,
}

fn key(element: Element) -> String {
    format!("{element:?}")
}

fn has(text: &[u8], part: &str) -> bool {
    text.windows(part.len()).any(|window| window == part.as_bytes())
}

fn echoed(message: &Message) -> Message {
    let data = if message.is_binary { message.data.clone() } else { [b"echo:", message.data.as_slice()].concat() };
    Message { is_binary: message.is_binary, data }
}

impl Host for TestHost {
    fn clock(&mut self) -> [i64; 6] {
        [2026, 6, 13, 12, 0, 0]
    }

    fn stored(&mut self, key: &[u8]) -> Option<Vec<u8>> {
        self.stored.get(key).cloned()
    }

    fn store(&mut self, key: &[u8], value: &[u8]) {
        self.stored.insert(key.to_vec(), value.to_vec());
    }

    fn remove_stored(&mut self, key: &[u8]) {
        self.stored.remove(key);
    }

    fn clear_stored(&mut self) {
        self.stored.clear();
    }

    fn content(&mut self, element: Element, _: Content) -> Vec<u8> {
        self.contents.get(&key(element)).cloned().unwrap_or_else(|| {
            match element {
                Element::At(10) => "alpha",
                Element::At(20) => "beta",
                _ => "",
            }
            .into()
        })
    }

    fn set_content(&mut self, element: Element, _: Content, value: &[u8]) {
        self.contents.insert(key(element), value.to_vec());
    }

    fn attribute(&mut self, element: Element, name: &[u8]) -> Option<Vec<u8>> {
        match element {
            Element::Named(_) => Some(name.to_vec()),
            Element::At(at) if name == b"class" => self.classes.get(&at).filter(|class| !class.is_empty()).cloned(),
            Element::At(at) => Some([name, format!("@{}", at / 10).as_bytes()].concat()),
        }
    }

    fn set_attribute(&mut self, element: Element, name: &[u8], value: &[u8]) {
        if let (Element::At(at), b"class") = (element, name) {
            self.classes.insert(at, value.to_vec());
        }
    }

    fn remove_attribute(&mut self, element: Element, name: &[u8]) {
        if let (Element::At(at), b"class") = (element, name) {
            self.classes.remove(&at);
        }
    }

    fn tag(&mut self, element: Element) -> Vec<u8> {
        match element {
            Element::At(10) => "P",
            Element::At(20) => "LI",
            _ => "DIV",
        }
        .into()
    }

    fn query(&mut self, selector: &[u8], most: usize) -> Vec<i32> {
        let mut found = match selector {
            b"p" | b".item" => vec![10, 20],
            b"#solo" | b"b.x" | b"[data-x]" => vec![10],
            _ => Vec::new(),
        };
        found.truncate(most);
        found
    }

    fn matches(&mut self, element: Element, selector: &[u8]) -> bool {
        self.closest(element, selector).is_some()
    }

    fn closest(&mut self, element: Element, selector: &[u8]) -> Option<i32> {
        self.query(selector, usize::MAX).into_iter().find(|&at| element == Element::At(at))
    }

    fn children(&mut self, element: Element) -> Vec<i32> {
        if element == Element::At(10) { vec![10, 20] } else { Vec::new() }
    }

    fn sibling(&mut self, element: Element, forward: bool) -> Option<i32> {
        match (element, forward) {
            (Element::At(10), true) => Some(20),
            (Element::At(20), false) => Some(10),
            _ => None,
        }
    }

    fn draw(&mut self, canvas: &[u8], drawing: &Drawing) {
        let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
        let [a, b, c, d] = drawing.numbers;
        self.drawings += &format!(
            "CVOP id={} op={} {a},{b},{c},{d} col={} txt={} lw={}\n",
            text(canvas),
            drawing.shape as i32,
            text(drawing.color),
            text(drawing.text.unwrap_or_default()),
            drawing.line_width
        );
    }

    fn has_network(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: Request) -> Option<Reply> {
        if has(request.url, "fail") {
            return None;
        }
        let status = if has(request.url, "404") { 404 } else { 200 };
        let body = match request.method {
            Some([b'P' | b'p', ..]) => {
                let kind = request.content_type.unwrap_or(b"text/plain");
                [b"POST ", kind, b":", request.body.unwrap_or_default()].concat()
            }
            _ if has(request.url, "bin") => vec![0x00, 0x01, 0x80, 0xff, 0x41],
            _ if has(request.url, "json") => b"{\"a\":1,\"b\":[2,3]}".to_vec(),
            _ => b"hello from fetch".to_vec(),
        };
        Some(Reply { status, body })
    }

    fn events(&mut self, url: &[u8]) -> Option<Vec<u8>> {
        (!has(url, "fail")).then(|| b"{\"msg\":\"sse-snapshot\",\"n\":7}".to_vec())
    }

    fn connect(&mut self, url: &[u8]) -> Option<i32> {
        (!has(url, "fail")).then_some(1)
    }

    fn exchange(&mut self, _: i32, sent: &[Message]) -> Option<Vec<Message>> {
        Some(sent.iter().map(echoed).collect())
    }
}
