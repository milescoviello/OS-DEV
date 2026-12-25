use alloc::vec::Vec;

use tls::certificate::DateTime;
use tls::https::{Body, Request};
use tls::{Error, Peer, Problem, Session, Transport, Trust, connect};
use ulib::network::{Socket, resolve};
use ulib::process::fill_with_random;
use ulib::time::{self, Date, Time};
use web::url;

const PORT: i32 = 443;
const LONGEST_HOST: usize = 255;

struct Connection(Socket);

impl Transport for Connection {
    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        self.0.read(out)
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        if self.0.write(data) { Ok(()) } else { Err(Error::Failed) }
    }

    fn log(&mut self, _: core::fmt::Arguments) {}
}

#[derive(Clone, Copy)]
pub struct How {
    pub is_stream: bool,
    pub most: usize,
    pub accepts_unknown_root: bool,
}

pub struct Answer {
    pub response: Result<Vec<u8>, &'static str>,
    pub peer: Peer,
}

fn now() -> Option<DateTime> {
    const FIRST_YEAR_OF_A_SET_CLOCK: i32 = 2020;
    let (Date { year, month, day }, Time { hour, minute, second }) = time::now();
    (year >= FIRST_YEAR_OF_A_SET_CLOCK).then_some(DateTime {
        year: year as u16,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
    })
}

fn open(host: &[u8], port: u16, trust: &Trust, peer: &mut Peer) -> Result<Session<Connection>, &'static str> {
    let address = resolve(host).ok_or("DNS lookup failed")?;
    let socket = Socket::connect(address, port).ok_or("TCP connect refused or timed out")?;
    let mut entropy = [0; 96];
    if !fill_with_random(&mut entropy) {
        return Err("no random numbers for the TLS keys");
    }
    connect(Connection(socket), host, &entropy, trust, peer).map_err(|error| match error {
        Error::HelloNotSent => "could not send the TLS ClientHello",
        Error::NoServerHello => "no TLS ServerHello (server rejected our handshake)",
        Error::BadServerHello => "malformed TLS ServerHello",
        Error::Refused => peer.problem.map_or("unknown", Problem::text),
        Error::OutOfMemory => "out of memory",
        Error::Failed => "unknown",
    })
}

pub fn fetch(authority: &[u8], path: &[u8], body: Option<Body>, how: How) -> Answer {
    let How { is_stream, most, accepts_unknown_root } = how;
    let trust = Trust { accepts_unknown_root, ..Trust::usual(now()) };
    let mut peer = Peer::default();
    let (host, port) = url::host_port(authority, LONGEST_HOST, PORT);
    let response = open(host, port as u16, &trust, &mut peer).and_then(|mut session| {
        let mut response = Vec::new();
        response.try_reserve_exact(most).map_err(|_| "out of memory")?;
        response.resize(most, 0);
        let request = Request { host: authority, path: url::request_path(path), cookie: b"", body };
        let len = request.send(&mut session, is_stream, &mut response).map_err(|_| "the connection was closed")?;
        session.close();
        response.truncate(len);
        Ok(response)
    });
    Answer { response, peer }
}
