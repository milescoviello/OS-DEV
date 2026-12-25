use core::fmt;

use net::tcp::Read;
use tls::certificate::DateTime;
use tls::https::Request;
use tls::{Error, Peer, Session, Transport, Trust, connect};
use web::url;

use super::names;
use super::stream::Stream;
use crate::timer::clock_chip;
use crate::{cookies, log, random};

const PORT: i32 = 443;
const LONGEST_HOST: usize = 255;
const READ_MS: u64 = 3000;
const LONGEST_RECORD: usize = 2000;
const FIRST_YEAR_OF_A_SET_CLOCK: i32 = 2020;

struct Tcp {
    stream: Stream,
    is_up: bool,
}

pub struct Link(Session<Tcp>);

impl Drop for Tcp {
    fn drop(&mut self) {
        self.stream.close();
    }
}

impl Transport for Tcp {
    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        match self.stream.read(out, READ_MS) {
            Read::Data(len) => Some(len),
            Read::Nothing => Some(0),
            Read::End => {
                self.is_up = false;
                None
            }
        }
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.stream.write(data).ok_or(Error::Failed)
    }

    fn log(&mut self, line: fmt::Arguments) {
        log!("[tls] {line}\n");
    }
}

fn now() -> Option<DateTime> {
    let [year, month, day, hour, minute, second] = clock_chip::date_and_time();
    (year >= FIRST_YEAR_OF_A_SET_CLOCK).then_some(DateTime {
        year: year as u16,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
    })
}

fn open(host: &[u8], port: i32, peer: &mut Peer) -> Option<Link> {
    let stream = Stream::connect(names::find(host)?, port as u16).ok()?;
    let mut entropy = [0; 96];
    random::fill(&mut entropy);
    connect(Tcp { stream, is_up: true }, host, &entropy, &Trust::usual(now()), peer).ok().map(Link)
}

impl Link {
    pub fn open(authority: &[u8]) -> Option<Self> {
        let (host, port) = url::host_port(authority, LONGEST_HOST, PORT);
        open(host, port, &mut Peer::default())
    }

    pub fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        let data = self.0.read(out.len())?;
        out[..data.len()].copy_from_slice(data);
        Some(data.len())
    }

    pub fn write(&mut self, data: &[u8]) -> Option<()> {
        data.chunks(LONGEST_RECORD).try_for_each(|part| self.0.write(part)).ok()
    }

    pub fn close(mut self) {
        if self.0.transport().is_up {
            self.0.close();
        }
    }
}

pub fn get(authority: &[u8], path: &[u8], out: &mut [u8], peer: &mut Peer) -> Option<usize> {
    let (host, port) = url::host_port(authority, LONGEST_HOST, PORT);
    let path = url::request_path(path);
    let mut link = open(host, port, peer)?;
    let mut cookie = [0; 1024];
    let cookie = cookies::for_request(host, path, true, &mut cookie);
    let received = Request { host: authority, path, cookie, body: None }.send(&mut link.0, false, out);
    link.close();
    let len = received.ok()?;
    cookies::keep(host, path, &out[..len]);
    Some(len)
}
