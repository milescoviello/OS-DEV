use alloc::vec::Vec;

use js::Message;

#[derive(Clone, Copy)]
pub struct Post<'a> {
    pub content_type: &'a [u8],
    pub body: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct HttpRequest<'a> {
    pub host: &'a [u8],
    pub path: &'a [u8],
    pub is_secure: bool,
    pub post: Option<Post<'a>>,
    pub is_stream: bool,
}

pub trait Platform {
    fn read_file(&mut self, name: &[u8], most: usize) -> Option<Vec<u8>>;
    fn write_file(&mut self, name: &[u8], data: &[u8]) -> bool;
    fn hundredths(&mut self) -> u64;
    fn clock(&mut self) -> [i64; 6];
    fn random_seed(&mut self) -> u64;
    fn log(&mut self, text: &[u8]);
    fn request(&mut self, request: &HttpRequest) -> Option<Vec<u8>>;
    fn connect(&mut self, url: &[u8]) -> Option<i32>;
    fn exchange(&mut self, socket: i32, sent: &[Message]) -> Option<Vec<Message>>;
}
