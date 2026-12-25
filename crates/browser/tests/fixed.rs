#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::rc::Rc;

use browser::{Browser, HttpRequest, Loaded, Platform, Surface, Wanted};
use js::Message;

const WIDTH: usize = 640;
const HEIGHT: usize = 480;

type Saved = Vec<(String, Vec<u8>)>;

#[derive(Clone, Default)]
struct Files(Rc<RefCell<Saved>>);

impl Platform for Files {
    fn read_file(&mut self, name: &[u8], _: usize) -> Option<Vec<u8>> {
        self.0.borrow().iter().find(|(known, _)| known.as_bytes() == name).map(|(_, file)| file.clone())
    }

    fn write_file(&mut self, name: &[u8], data: &[u8]) -> bool {
        self.0.borrow_mut().push((String::from_utf8(name.to_vec()).unwrap(), data.to_vec()));
        true
    }

    fn hundredths(&mut self) -> u64 {
        0
    }

    fn clock(&mut self) -> [i64; 6] {
        [2026, 1, 1, 0, 0, 0]
    }

    fn random_seed(&mut self) -> u64 {
        1
    }

    fn log(&mut self, _: &[u8]) {}

    fn request(&mut self, _: &HttpRequest) -> Option<Vec<u8>> {
        None
    }

    fn connect(&mut self, _: &[u8]) -> Option<i32> {
        None
    }

    fn exchange(&mut self, _: i32, _: &[Message]) -> Option<Vec<Message>> {
        None
    }
}

fn open(name: &str, content: &str) -> (Browser<Files>, Files) {
    let files = Files::default();
    files.0.borrow_mut().push((name.to_owned(), content.as_bytes().to_vec()));
    (Browser::new(files.clone(), format!("file:{name}").as_bytes()), files)
}

fn draw(browser: &mut Browser<Files>) -> Vec<u32> {
    let mut pixels = vec![0; WIDTH * HEIGHT];
    browser.render(&mut Surface::new(&mut pixels, WIDTH));
    pixels
}

fn text(browser: &mut Browser<Files>, files: &Files) -> String {
    draw(browser);
    browser.key(b's');
    let saved = files.0.borrow().iter().rfind(|(name, _)| name == "PAGE.TXT").unwrap().1.clone();
    String::from_utf8(saved).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn keys(browser: &mut Browser<Files>, keys: &str) {
    keys.bytes().for_each(|key| browser.key(key));
}

#[test]
fn plain_text_starts_without_a_highlight() {
    let (mut browser, _) = open("A.TXT", "word");
    let background = draw(&mut browser)[40 * WIDTH + 11];
    assert_eq!(background, 0xFF_FFFF);
}

#[test]
fn text_written_while_loading_stays_after_a_click() {
    let page = "<p id='a'>before</p><a href='javascript:document.getElementById(\"a\").textContent = \"after\"'>go</a>\
                <script>document.write('<p>written</p>')</script>";
    let (mut browser, files) = open("A.HTM", page);
    assert_eq!(text(&mut browser, &files), "before go written");
    keys(&mut browser, "\t\n");
    assert_eq!(text(&mut browser, &files), "after go written");
}

#[test]
fn a_width_in_percent_is_not_a_width_in_pixels() {
    let word = "<p>one two three four five six seven eight</p>";
    let (mut plain, _) = open("A.HTM", &format!("<div>{word}</div>"));
    let (mut full, _) = open("A.HTM", &format!("<div style='max-width:100%'>{word}</div>"));
    assert!(draw(&mut plain) == draw(&mut full));
}

#[test]
fn a_text_area_holds_more_than_255_characters() {
    let words = "abcdefghi ".repeat(60);
    let (mut browser, files) = open("A.HTM", &format!("<textarea id=a>{words}</textarea>"));
    assert_eq!(text(&mut browser, &files), words.trim_end());
}

#[test]
fn a_margin_does_not_change_the_box_around_it() {
    let (mut inside, _) =
        open("A.HTM", "<div style='width:300px'><p style='margin-top:20px'>some words here</p></div>");
    let (mut alone, _) = open("A.HTM", "<div style='width:300px'><p>some words here</p></div>");
    assert!(draw(&mut inside) == draw(&mut alone));
}

#[test]
fn a_relative_link_on_a_page_from_the_disk_leads_to_the_disk() {
    let (mut browser, files) = open("/docs/A.HTM", "<a href='../B.HTM?q#part'>next</a>");
    files.0.borrow_mut().push(("/B.HTM".to_owned(), b"<p>the other page</p>".to_vec()));
    draw(&mut browser);
    keys(&mut browser, "\t\n");
    assert_eq!(text(&mut browser, &files), "the other page");
}

fn refused() -> Loaded {
    let failure = b"no known authority signed the certificate".to_vec();
    Loaded { response: None, pictures: Vec::new(), certificate: None, failure, has_unknown_root: true }
}

fn page(content: &str) -> Loaded {
    let response = Some(format!("HTTP/1.0 200 OK\r\n\r\n{content}").into_bytes());
    Loaded { response, pictures: Vec::new(), certificate: None, failure: Vec::new(), has_unknown_root: false }
}

fn wanted(url: &str, accepts_unknown_root: bool) -> Option<Wanted> {
    Some(Wanted { url: url.as_bytes().to_vec(), accepts_unknown_root })
}

#[test]
fn a_page_with_an_unknown_authority_opens_only_when_asked_and_only_once() {
    let url = "https://site.test/";
    let files = Files::default();
    let mut browser = Browser::new(files.clone(), url.as_bytes());
    assert_eq!(browser.take_wanted(), wanted(url, false));
    browser.deliver(refused());
    assert!(text(&mut browser, &files).contains("Open this page anyway"));
    keys(&mut browser, "\t\n");
    assert_eq!(browser.take_wanted(), wanted(url, true));
    browser.deliver(page("<a href='/next'>next</a>"));
    assert_eq!(text(&mut browser, &files), "next");
    keys(&mut browser, "\t\n");
    assert_eq!(browser.take_wanted(), wanted("https://site.test/next", false));
}

#[test]
fn a_page_cannot_accept_an_unknown_authority_itself() {
    let mut browser = Browser::new(Files::default(), b"https://site.test/");
    browser.take_wanted();
    browser.deliver(page("<a href='continue:'>go</a>"));
    draw(&mut browser);
    keys(&mut browser, "\t\n");
    assert!(browser.take_wanted().is_none_or(|wanted| !wanted.accepts_unknown_root));
}
