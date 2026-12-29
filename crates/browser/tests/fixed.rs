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

#[test]
fn control_l_starts_a_new_address() {
    const CONTROL_L: u8 = 0x8C;
    let (mut browser, files) = open("A.TXT", "first");
    files.0.borrow_mut().push(("B.TXT".to_owned(), b"second".to_vec()));
    draw(&mut browser);
    browser.key(CONTROL_L);
    keys(&mut browser, "file:B.TXT\n");
    assert_eq!(text(&mut browser, &files), "second");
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

const LINES: &str = "one two three\nfour five\n";

fn point(browser: &mut Browser<Files>, column: i32, line: i32) -> [i32; 2] {
    draw(browser);
    [12 + column * 8, 40 + line * 18]
}

fn long_page() -> (Browser<Files>, Files) {
    open("A.TXT", &LINES.repeat(100))
}

#[test]
fn a_drag_over_words_copies_them() {
    let (mut browser, _) = open("A.TXT", LINES);
    let ([x, y], [to_x, to_y]) = (point(&mut browser, 4, 0), point(&mut browser, 0, 1));
    let before = draw(&mut browser);
    assert_eq!(browser.press(x, y), None);
    browser.drag(to_x, to_y);
    assert!(draw(&mut browser) != before);
    assert_eq!(browser.release().unwrap(), b"two three\nfour");
    assert_eq!((browser.press(to_x, to_y), browser.release()), (None, None));
}

#[test]
fn a_second_press_on_a_word_copies_it() {
    let (mut browser, _) = open("A.TXT", LINES);
    let [x, y] = point(&mut browser, 9, 0);
    assert_eq!((browser.press(x, y), browser.release()), (None, None));
    assert_eq!(browser.press(x, y).unwrap(), b"three");
}

#[test]
fn a_link_is_copied_with_its_whole_address() {
    let mut browser = Browser::new(Files::default(), b"https://site.test/a/b");
    browser.take_wanted();
    browser.deliver(page("<a href='next?x=1'>next</a> <a href='mailto:a@site.test'>mail</a> word"));
    let [x, y] = point(&mut browser, 1, 0);
    assert_eq!(browser.copy_link(x, y).unwrap(), b"https://site.test/a/next?x=1");
    assert_eq!(browser.copy_link(x + 40, y).unwrap(), b"mailto:a@site.test");
    assert_eq!(browser.copy_link(x + 80, y), None);
}

#[test]
fn a_turn_of_the_wheel_is_three_lines() {
    let ((mut wheel, _), (mut lines, _)) = (long_page(), long_page());
    draw(&mut wheel);
    draw(&mut lines);
    wheel.turn_wheel(-2);
    keys(&mut lines, "jjjjjj");
    assert!(draw(&mut wheel) == draw(&mut lines));
    wheel.turn_wheel(5);
    keys(&mut lines, "g");
    assert!(draw(&mut wheel) == draw(&mut lines));
}

#[test]
fn the_scroll_bar_goes_where_it_is_dragged() {
    let ((mut dragged, _), (mut end, _)) = (long_page(), long_page());
    let start = draw(&mut dragged);
    draw(&mut end);
    dragged.press(WIDTH as i32 - 4, 40);
    dragged.drag(WIDTH as i32 - 4, HEIGHT as i32);
    keys(&mut end, "G");
    draw(&mut end);
    assert!(draw(&mut dragged) == draw(&mut end));
    dragged.drag(WIDTH as i32 - 4, 0);
    assert_eq!(dragged.release(), None);
    assert!(draw(&mut dragged) == start);
}

#[test]
fn pasted_text_goes_into_the_address_or_the_field() {
    let mut browser = Browser::new(Files::default(), b"https://site.test/");
    browser.take_wanted();
    browser.deliver(page("<input id=a value=xy>"));
    browser.paste(b"https://other.test/\n");
    keys(&mut browser, "a\n");
    assert_eq!(browser.take_wanted(), wanted("https://other.test/a", false));
    let (mut browser, files) = open("A.HTM", "<input id=a value=xy>");
    keys(&mut browser, "\t\n\x13");
    browser.paste(b"12\n3");
    keys(&mut browser, "\x1b");
    assert_eq!(text(&mut browser, &files), "[x123y]");
}

#[test]
fn a_narrower_window_shows_the_same_words() {
    let (mut browser, files) = open("A.HTM", "<p>one two three four five six seven eight nine ten</p>");
    let before = text(&mut browser, &files);
    let mut pixels = vec![0; 200 * HEIGHT];
    browser.render(&mut Surface::new(&mut pixels, 200));
    assert_eq!(text(&mut browser, &files), before);
}

#[test]
fn the_page_itself_has_the_box_that_its_stylesheet_asks_for() {
    let body = "body{max-width:20em;margin:auto;padding:100px 2em 2em;text-align:center}";
    let (mut browser, _) = open("A.HTM", &format!("<style>{body}</style><body><p>word</p></body>"));
    let pixels = draw(&mut browser);
    let is_dark = |at: &usize| pixels[*at] & 0xFF < 0x80;
    let below_bar = 31 * WIDTH;
    let dark: Vec<usize> = (below_bar..pixels.len()).filter(is_dark).collect();
    let (first, last) = (dark[0], dark[dark.len() - 1]);
    let columns: Vec<usize> = dark.iter().map(|at| at % WIDTH).collect();
    let middle = (columns.iter().min().unwrap() + columns.iter().max().unwrap()) / 2;
    assert!((310..=326).contains(&middle), "the word is around column {middle}");
    assert!(first / WIDTH > 130 && last / WIDTH < 170, "the word is in the rows {} to {}", first / WIDTH, last / WIDTH);
}
