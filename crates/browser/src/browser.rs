use alloc::vec::Vec;

use image::gif;
use js::{Engine, Outcome};
use web::http;

use crate::address;
use crate::document::{Document, MAX_HTML};
use crate::layout::{Flow, GLYPH};
use crate::markdown;
use crate::network::{self, Loaded};
use crate::paint::Painter;
use crate::platform::Platform;
use crate::pointer::{Held, Press, ScrollBar};
use crate::surface::Surface;
use crate::value::Viewport;

const SCRIPT_MEMORY: usize = 16 << 20;
const SCRIPT_OUTPUT: usize = 2047;
const MAX_HISTORY: usize = 64;
const MAX_REDIRECTS: usize = 5;
const MAX_FILE: usize = 1 << 20;
const MAX_STATUS: usize = 39;
const MAX_FRAMES: usize = 64;
const MAX_MOVIE: usize = 8 << 20;
const DEFAULT_DELAY: u64 = 10;
pub const BAR: i32 = 30;
const SCROLLBAR: i32 = 4;
const BLUE: u32 = 0x2C_66D6;
const WHITE: u32 = 0xFF_FFFF;

const HELP: [&[u8]; 7] = [
    b"h home    r reload    < back    > forward",
    b"Ctrl-F or \\  find     e or /  edit address",
    b"Tab / n  next link     Enter  follow link",
    b"+ -  zoom     0  reset     g top     G bottom",
    b"space / b  page     j k  scroll a line",
    b"s  save page    u  view source    a  bookmark",
    b"i  cert info    m  reader mode    ?  this help",
];

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Certificate {
    pub name: Vec<u8>,
    pub expiry: Vec<u8>,
    pub is_trusted: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Wanted {
    pub url: Vec<u8>,
    pub accepts_unknown_root: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Browsing,
    Address { cursor: usize, is_fresh: bool },
    Finding,
    Help,
}

pub struct Browser<P: Platform> {
    pub(crate) engine: Engine<Document<P>>,
    pub(crate) mode: Mode,
    pub(crate) query: Vec<u8>,
    pub(crate) scroll: i32,
    pub(crate) zoom: i32,
    pub(crate) view_height: i32,
    pub(crate) current: Vec<u8>,
    pub(crate) certificate: Option<Certificate>,
    status: Vec<u8>,
    pub(crate) content_height: i32,
    pub(crate) bar: Option<ScrollBar>,
    pub(crate) held: Held,
    pub(crate) last_press: Option<Press>,
    back: Vec<Vec<u8>>,
    forward: Vec<Vec<u8>>,
    redirects: usize,
    is_queued: bool,
    wanted: Option<Wanted>,
    refused: Option<Vec<u8>>,
    accepts_unknown_root: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    Known,
}

fn is_local(url: &[u8]) -> bool {
    address::is_home(url) || url.starts_with(b"file:")
}

fn remember(history: &mut Vec<Vec<u8>>, url: &[u8]) {
    if history.len() >= MAX_HISTORY {
        history.remove(0);
    }
    history.push(url.to_vec());
}

impl<P: Platform> Browser<P> {
    pub fn new(platform: P, url: &[u8]) -> Self {
        let mut browser = Self {
            engine: Engine::new(Document::new(platform), SCRIPT_MEMORY),
            mode: Mode::Browsing,
            query: Vec::new(),
            scroll: 0,
            zoom: 1,
            view_height: 0,
            current: Vec::new(),
            certificate: None,
            status: Vec::new(),
            content_height: 0,
            bar: None,
            held: Held::Nothing,
            last_press: None,
            back: Vec::new(),
            forward: Vec::new(),
            redirects: 0,
            is_queued: false,
            wanted: None,
            refused: None,
            accepts_unknown_root: false,
        };
        browser.go(if url.is_empty() { b"home" } else { url });
        browser
    }

    pub fn title(&mut self) -> &[u8] {
        self.document().title()
    }

    pub fn link_count(&mut self) -> usize {
        self.document().page.links.len()
    }

    pub(crate) fn document(&mut self) -> &mut Document<P> {
        self.engine.host()
    }

    pub(crate) fn say(&mut self, status: &[u8]) {
        self.status = status[..status.len().min(MAX_STATUS)].to_vec();
    }

    pub fn take_wanted(&mut self) -> Option<Wanted> {
        self.wanted.take()
    }

    pub(crate) fn go(&mut self, url: &[u8]) {
        self.document().url = url.to_vec();
        self.navigate(Visit::New);
    }

    pub(crate) fn reload(&mut self) {
        self.navigate(Visit::New);
    }

    fn arrive(&mut self, visit: Visit) {
        let url = self.document().url.clone();
        let current = core::mem::replace(&mut self.current, url);
        if visit == Visit::New && !current.is_empty() && current != self.current {
            remember(&mut self.back, &current);
        }
        self.scroll = 0;
        self.is_queued = false;
        self.refused = None;
    }

    fn navigate(&mut self, visit: Visit) {
        self.engine.close_page();
        self.document().leave();
        if visit == Visit::New {
            self.forward.clear();
        }
        let url = self.document().url.clone();
        if is_local(&url) {
            if self.document().is_loading {
                return self.say(b"busy, retry");
            }
            self.document().pictures.loaded.clear();
            if address::is_home(&url) {
                self.document().url = b"home".to_vec();
            }
            self.arrive(visit);
            let Some(name) = url.strip_prefix(b"file:") else { return self.show_home() };
            let end = name.iter().position(|byte| matches!(byte, b'?' | b'#')).unwrap_or(name.len());
            return self.show_file(&name[..end]);
        }
        if self.document().is_loading {
            self.is_queued = true;
            return self.say(b"queued...");
        }
        self.arrive(visit);
        self.start_loading();
    }

    fn start_loading(&mut self) {
        let url = self.document().url.clone();
        self.document().is_loading = true;
        self.document().clear();
        self.scroll = 0;
        let accepts_unknown_root = core::mem::take(&mut self.accepts_unknown_root);
        self.wanted = Some(Wanted { url, accepts_unknown_root });
        self.say(b"loading...");
    }

    fn show_home(&mut self) {
        let html = crate::home::page(&mut self.document().platform);
        self.document().show_html(html);
        self.say(b"home");
    }

    fn show_file(&mut self, name: &[u8]) {
        let Some(mut file) = self.document().platform.read_file(name, MAX_FILE) else {
            self.document().clear();
            return self.say(b"file not found");
        };
        if self.show_image(&file) {
            return self.say(b"image");
        }
        if markdown::has_extension(name, b".md") {
            self.document().show_html(markdown::from_markdown(&file));
            return self.say(b"markdown");
        }
        if markdown::has_extension(name, b".csv") {
            self.document().show_html(markdown::from_csv(&file));
            return self.say(b"csv");
        }
        if file.starts_with(b"\xEF\xBB\xBF") {
            file.drain(..3);
        }
        let first = file.iter().find(|&&byte| !crate::html::is_space(byte));
        if first == Some(&b'<') {
            self.document().show_html(file);
            self.run_scripts();
        } else {
            self.document().show_text(file);
        }
        self.say(b"local file");
    }

    fn show_image(&mut self, data: &[u8]) -> bool {
        let movie = decode_movie(data).or_else(|| Some((image::decode(data)?, Vec::new())));
        let Some((image, delays)) = movie else { return false };
        self.document().show_movie(image, delays);
        self.scroll = 0;
        true
    }

    fn run_scripts(&mut self) {
        let scripts = self.document().page.scripts.clone();
        if !scripts.is_empty() {
            let url = self.document().url.clone();
            self.engine.set_location(&url);
            let outcome = self.engine.load(&scripts, SCRIPT_OUTPUT);
            self.after_script(Some(outcome));
        }
    }

    fn after_script(&mut self, outcome: Option<Outcome>) -> bool {
        if let Some(outcome) = &outcome
            && !outcome.output.is_empty()
        {
            self.document().platform.log(&outcome.output);
        }
        self.document().take_written()
    }

    fn keeping_selection(&mut self, run: impl FnOnce(&mut Self) -> bool) -> bool {
        let url = self.document().url.clone();
        self.engine.set_location(&url);
        let selected = self.document().selected;
        let result = run(self);
        let document = self.document();
        if let Some(selected) = selected.filter(|&selected| selected < document.page.links.len()) {
            document.selected = Some(selected);
        }
        result
    }

    pub(crate) fn run_code(&mut self, code: &[u8]) {
        self.keeping_selection(|browser| {
            let outcome = browser.engine.run_in_page(code, SCRIPT_OUTPUT);
            browser.after_script(Some(outcome))
        });
    }

    pub(crate) fn fire(&mut self, id: &[u8], event: &[u8]) -> bool {
        self.keeping_selection(|browser| {
            let outcome = browser.engine.fire(id, event, SCRIPT_OUTPUT);
            let has_run = outcome.is_some();
            browser.after_script(outcome);
            has_run
        })
    }

    pub(crate) fn fire_field(&mut self, id: &[u8], event: &[u8]) {
        let html = self.document().body();
        let code = crate::dom::locate(html, js::Element::Named(id)).and_then(|start| {
            let attributes = crate::dom::attributes_at(html, start)?;
            let code = crate::dom::attribute_value(html, attributes, &[b"on", event].concat())?;
            Some(html[code].to_vec()).filter(|code| !code.is_empty())
        });
        if let Some(code) = code {
            return self.run_code(&code);
        }
        let selected = self.document().selected;
        let has_run = self.fire(id, event);
        self.document().parse();
        self.document().selected = selected.filter(|_| has_run);
    }

    fn step(&mut self, forward: bool) {
        let history = if forward { &mut self.forward } else { &mut self.back };
        let Some(url) = history.last().cloned() else { return };
        if self.document().is_loading {
            return;
        }
        let (history, other) =
            if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        history.pop();
        if !self.current.is_empty() {
            remember(other, &self.current);
        }
        self.document().url = url;
        self.navigate(Visit::Known);
    }

    pub(crate) fn go_back(&mut self) {
        self.step(false);
    }

    pub(crate) fn go_forward(&mut self) {
        self.step(true);
    }

    pub(crate) fn follow_address(&mut self, reference: &[u8]) {
        if let Some(code) = address::script(reference) {
            return self.run_code(code);
        }
        if reference == b"continue:" && self.refused.is_some() {
            self.accepts_unknown_root = true;
            return self.navigate(Visit::Known);
        }
        if let Some(anchor) = reference.strip_prefix(b"#") {
            let document = self.document();
            let token = document.page.anchors.iter().find(|(id, _)| id == anchor).map(|(_, token)| *token);
            let position = token.and_then(|token| document.positions.tokens.get(token).copied());
            if let Some(position) = position {
                self.scroll = (position - 20).max(0);
            } else if token.is_none() && matches!(anchor, b"" | b"top") {
                self.scroll = 0;
            }
            return;
        }
        if !reference.starts_with(b"mailto:") {
            let url = address::follow(&self.document().url, reference);
            self.go(&url);
        }
    }

    pub fn deliver(&mut self, loaded: Loaded) {
        self.document().is_loading = false;
        self.document().pictures.loaded = loaded.pictures;
        self.certificate = loaded.certificate;
        let Some(response) = loaded.response else {
            self.redirects = 0;
            let url = self.document().url.clone();
            let advice: &[u8] = if loaded.has_unknown_root {
                b"<p>Someone between this computer and the site could have made the certificate.</p>\
                  <p><a href='continue:'>Open this page anyway</a></p>"
            } else {
                b"<p>Check the address and your connection, then try again.</p>"
            };
            let parts: [&[u8]; 6] = [
                b"<h2>Could not load page</h2><p>Could not reach <b>",
                &url,
                b"</b>.</p><p>Failed at: <b>",
                &loaded.failure,
                b"</b></p>",
                advice,
            ];
            self.document().show_html(parts.concat());
            self.refused = loaded.has_unknown_root.then_some(url);
            return self.say(b"failed");
        };
        if (300..400).contains(&network::status(&response))
            && self.redirects < MAX_REDIRECTS
            && let Some(target) = http::location(&response, MAX_HTML)
        {
            self.redirects += 1;
            let url = address::follow(&self.document().url, target);
            self.document().url = url;
            return self.navigate(Visit::Known);
        }
        self.redirects = 0;
        self.show_response(response);
    }

    fn show_response(&mut self, response: Vec<u8>) {
        let received = response.len();
        let (response, start) = network::split_response(response);
        if self.show_image(&response[start..]) {
            return self.say(b"image");
        }
        let document = self.document();
        document.html = response;
        document.html.truncate(MAX_HTML);
        document.body = start.min(document.html.len())..document.html.len();
        document.parse();
        self.run_scripts();
        if self.certificate.as_ref().is_some_and(|certificate| !certificate.is_trusted) {
            return self.say(b"NOT SECURE");
        }
        let security: &[u8] = if self.certificate.is_some() { b" TLS" } else { b"" };
        let status = [alloc::format!("{received}b").as_bytes(), security].concat();
        self.say(&status);
    }

    pub fn poll(&mut self) -> bool {
        let document = self.document();
        let now = document.platform.hundredths();
        let mut has_changed = false;
        if let Some(movie) = document.movie.as_mut().filter(|movie| movie.delays.len() > 1) {
            let delay = u64::try_from(movie.delays[movie.current]).unwrap_or(0);
            if now.wrapping_sub(movie.since) >= if delay < 2 { DEFAULT_DELAY } else { delay } {
                movie.current = (movie.current + 1) % movie.delays.len();
                movie.since = now;
                has_changed = true;
            }
        }
        if self.is_queued && !self.document().is_loading {
            self.navigate(Visit::New);
            has_changed = true;
        }
        has_changed
    }

    fn bar(&mut self, surface: &mut Surface) {
        const BAR_COLOR: u32 = 0xE7_EAF0;
        const BUTTON: u32 = 0xF4_F6FA;
        const EDGE: u32 = 0xB4_BCC8;
        const DISABLED: u32 = 0xAA_B2BE;
        let width = surface.width();
        let y = 7;
        surface.fill(0, 0, width, BAR, BAR_COLOR);
        surface.fill(0, BAR - 1, width, 1, 0x9A_A3B2);
        for (x, label, is_enabled) in [(6, b"<", !self.back.is_empty()), (26, b">", !self.forward.is_empty())] {
            surface.fill(x, y - 1, 18, 18, BUTTON);
            surface.outline(x, y - 1, 18, 18, EDGE);
            surface.text(x + 5, y, label, if is_enabled { BLUE } else { DISABLED }, Some(BUTTON), 1);
        }
        let (left, room) = (50, width - 132);
        let cursor = if let Mode::Address { cursor, .. } = self.mode { Some(cursor) } else { None };
        surface.fill(left, y, room, 16, WHITE);
        surface.outline(left - 1, y - 1, room + 2, 18, if cursor.is_some() { BLUE } else { EDGE });
        let shown = usize::try_from((room - 6) / GLYPH).unwrap_or(0);
        let url = &self.engine.host().url;
        let at = cursor.unwrap_or(url.len()).min(url.len());
        let from = at.saturating_sub(shown);
        let visible = &url[from..url.len().min(from + shown + 1)];
        surface.text(left + 4, y, visible, 0x10_2030, Some(WHITE), 1);
        if cursor.is_some() {
            surface.fill(left + 4 + (at - from) as i32 * GLYPH, y + 1, 1, 14, BLUE);
        }
        surface.text(width - 78, y, &self.status, 0x55_606E, Some(BAR_COLOR), 1);
    }

    pub fn render(&mut self, surface: &mut Surface) {
        let root = self.document().page.sheet.root();
        let background = root.background.unwrap_or(WHITE);
        let (width, height) = (surface.width(), surface.height());
        self.bar = None;
        surface.fill(0, 0, width, height, background);
        self.bar(surface);
        let (mut left, mut right) = (10, width - 14);
        let (mut top, bottom) = (BAR + 6, height - 8);
        self.document().viewport = Viewport { width: right - left, height: bottom - top };
        let limits = [root.width, root.max_width];
        let sides = root.padding.left + root.padding.right;
        let width = limits.into_iter().filter(|&width| width > 0).min().map(|width| width + sides);
        if let Some(width) = width.filter(|&width| width < right - left) {
            let slack = right - left - width;
            left += match (root.auto_margins.left, root.auto_margins.right) {
                (true, true) => slack / 2,
                (true, false) => slack,
                _ => 0,
            };
            right = left + width;
        }
        (left, right) = (left + root.padding.left, right - root.padding.right);
        top += root.margin_top;
        self.view_height = (bottom - top).max(0);
        self.document().positions.areas.clear();
        self.document().positions.words.clear();
        if self.document().is_loading {
            return surface.text(left, top + 12, b"Loading...", 0x4A_6A9A, None, 2);
        }
        if self.mode == Mode::Help {
            surface.text(left, top + 6, b"BROWSER KEYS  (any key returns)", BLUE, None, 2);
            for (line, y) in HELP.iter().zip((top + 34..).step_by(20)) {
                surface.text(left, y, line, 0x20_2830, None, 1);
            }
            return;
        }
        let (scroll, zoom) = (self.scroll, self.zoom);
        let query = self.query.clone();
        let document = self.engine.host();
        let page = &document.page;
        document.positions.tokens.resize(page.tokens.len(), 0);
        document.positions.links.resize(page.links.len(), None);
        let mut painter = Painter {
            surface,
            positions: &mut document.positions,
            top,
            bottom,
            scroll,
            color: root.color,
            background,
            selected: document.selected,
            found: document.found,
            marked: document.marked,
            query: &query,
        };
        self.content_height = if document.shows_source {
            source(&document.html, painter.surface, left, right, top - scroll, top, bottom, background)
        } else if let Some(movie) = &document.movie {
            let (width, height) = fitted(movie.image.width, movie.image.height, right - left);
            let start = top - scroll;
            painter.frame(&movie.image, movie.frame(), left..left + width, start..start + height);
            height
        } else {
            let mut flow = Flow::new(page, &document.pictures, zoom, left, right, top - scroll + root.padding.top);
            flow.run(&mut painter);
            flow.y + flow.line - (top - scroll)
        };
        let most = (self.content_height - self.view_height).max(0);
        self.scroll = self.scroll.clamp(0, most);
        if most > 0 {
            self.scrollbar(surface, top, bottom, most);
        }
    }

    pub(crate) fn thumb(&self, track: i32) -> i32 {
        (i64::from(track) * i64::from(self.view_height) / i64::from(self.content_height)).max(16) as i32
    }

    fn scrollbar(&mut self, surface: &mut Surface, top: i32, bottom: i32, most: i32) {
        let x = surface.width() - 6;
        self.bar = Some(ScrollBar { x, top, bottom });
        let track = bottom - top;
        surface.fill(x, top, SCROLLBAR, track, 0xD8_DCE4);
        let thumb = self.thumb(track);
        let y = (i64::from(track - thumb) * i64::from(self.scroll) / i64::from(most)) as i32;
        surface.fill(x, top + y, SCROLLBAR, thumb, 0x88_93A4);
    }
}

fn fitted(width: usize, height: usize, most: i32) -> (i32, i32) {
    let (width, height) = (width as i32, height as i32);
    if width > most && most > 0 {
        (most, (i64::from(height) * i64::from(most) / i64::from(width)) as i32)
    } else {
        (width, height)
    }
}

#[expect(clippy::too_many_arguments, reason = "the edges of the view")]
fn source(
    html: &[u8],
    surface: &mut Surface,
    left: i32,
    right: i32,
    start: i32,
    top: i32,
    bottom: i32,
    background: u32,
) -> i32 {
    let columns = ((right - left) / GLYPH).max(1);
    let (mut y, mut column) = (start, 0);
    for &byte in html {
        if byte == b'\n' || column >= columns {
            y += 16;
            column = 0;
        }
        if byte == b'\n' {
            continue;
        }
        let shown = match byte {
            b'\t' => b' ',
            b' '..=b'~' => byte,
            _ => b'.',
        };
        if y >= top && y + 14 <= bottom {
            surface.glyph(left + column * GLYPH, y, shown, 0x20_6020, Some(background), 1);
        }
        column += 1;
    }
    y + 16 - start
}

fn decode_movie(data: &[u8]) -> Option<(image::Image, Vec<i32>)> {
    let size = |at: usize| Some(usize::from(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?])));
    if !data.starts_with(b"GIF8") {
        return None;
    }
    let frame = size(6)?.checked_mul(size(8)?)?.checked_mul(4).filter(|&frame| frame > 0 && frame <= MAX_MOVIE)?;
    let mut delays = alloc::vec![0; (MAX_MOVIE / frame).clamp(1, MAX_FRAMES)];
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(frame * delays.len()).ok()?;
    rgba.resize(frame * delays.len(), 0);
    let movie = gif::decode_animation(data, &mut rgba, &mut delays)?;
    delays.truncate(movie.frames);
    rgba.truncate(frame * movie.frames);
    (movie.frames > 0).then_some((image::Image { width: movie.width, height: movie.height, rgba }, delays))
}
