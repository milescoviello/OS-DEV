use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Element<'a> {
    Named(&'a [u8]),
    At(i32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Content {
    Text,
    Html,
    Value,
    Removed,
    Checked,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    FilledRectangle,
    Rectangle,
    ClearedRectangle,
    Line,
    Text,
    Circle,
}

pub struct Drawing<'a> {
    pub shape: Shape,
    pub numbers: [i32; 4],
    pub color: &'a [u8],
    pub text: Option<&'a [u8]>,
    pub line_width: i32,
}

#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub url: &'a [u8],
    pub method: Option<&'a [u8]>,
    pub content_type: Option<&'a [u8]>,
    pub body: Option<&'a [u8]>,
}

pub struct Reply {
    pub status: i32,
    pub body: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Message {
    pub is_binary: bool,
    pub data: Vec<u8>,
}

pub trait Host {
    fn clock(&mut self) -> [i64; 6] {
        [1970, 1, 1, 0, 0, 0]
    }

    fn random_seed(&mut self) -> u64 {
        1
    }

    fn write(&mut self, _text: &[u8]) -> bool {
        false
    }

    fn title(&mut self) -> Vec<u8> {
        Vec::new()
    }

    fn set_title(&mut self, _title: &[u8]) {}

    fn stored(&mut self, _key: &[u8]) -> Option<Vec<u8>> {
        None
    }

    fn store(&mut self, _key: &[u8], _value: &[u8]) {}

    fn remove_stored(&mut self, _key: &[u8]) {}

    fn clear_stored(&mut self) {}

    fn content(&mut self, _element: Element, _kind: Content) -> Vec<u8> {
        Vec::new()
    }

    fn set_content(&mut self, _element: Element, _kind: Content, _value: &[u8]) {}

    fn attribute(&mut self, _element: Element, _name: &[u8]) -> Option<Vec<u8>> {
        None
    }

    fn set_attribute(&mut self, _element: Element, _name: &[u8], _value: &[u8]) {}

    fn remove_attribute(&mut self, _element: Element, _name: &[u8]) {}

    fn tag(&mut self, _element: Element) -> Vec<u8> {
        Vec::new()
    }

    fn query(&mut self, _selector: &[u8], _most: usize) -> Vec<i32> {
        Vec::new()
    }

    fn matches(&mut self, _element: Element, _selector: &[u8]) -> bool {
        false
    }

    fn closest(&mut self, _element: Element, _selector: &[u8]) -> Option<i32> {
        None
    }

    fn children(&mut self, _element: Element) -> Vec<i32> {
        Vec::new()
    }

    fn parent(&mut self, _element: Element) -> Option<i32> {
        None
    }

    fn sibling(&mut self, _element: Element, _forward: bool) -> Option<i32> {
        None
    }

    fn draw(&mut self, _canvas: &[u8], _drawing: &Drawing) {}

    fn has_network(&self) -> bool {
        false
    }

    fn fetch(&mut self, _request: Request) -> Option<Reply> {
        None
    }

    fn events(&mut self, _url: &[u8]) -> Option<Vec<u8>> {
        None
    }

    fn connect(&mut self, _url: &[u8]) -> Option<i32> {
        None
    }

    fn exchange(&mut self, _socket: i32, _sent: &[Message]) -> Option<Vec<Message>> {
        None
    }
}

pub struct NoHost;

impl Host for NoHost {}
