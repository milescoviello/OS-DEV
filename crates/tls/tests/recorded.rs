use std::path::Path;

use testkit::{Fold, Recording, Rng};
use tls::certificate::{Certificate, DateTime, HostMatch, KeyKind};
use tls::https::Request;
use tls::{Error, Peer, Transport, connect};

const NOW: DateTime = DateTime { year: 2026, month: 12, day: 25, hour: 12, minute: 0, second: 0 };
const SESSIONS: [(&str, &str); 5] = [
    ("ec-aes", "ec.test:9441"),
    ("rsa-chacha", "rsa.test:9442"),
    ("wrong-host", "other.test:9443"),
    ("out-of-date", "old.test:9444"),
    ("example-com", "example.com"),
];

fn load(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/tls").join(name)).unwrap()
}

/// The generator of the C client, which the recorded servers answered.
fn entropy(mut state: u32) -> [u8; 96] {
    std::array::from_fn(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    })
}

struct Replay<'a> {
    from_server: &'a [u8],
    sent: &'a mut Vec<u8>,
}

impl Transport for Replay<'_> {
    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        let (now, later) = self.from_server.split_at(self.from_server.len().min(700).min(out.len()));
        out[..now.len()].copy_from_slice(now);
        self.from_server = later;
        (!now.is_empty()).then_some(now.len())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.sent.extend(data);
        Ok(())
    }

    fn log(&mut self, _: std::fmt::Arguments) {}
}

fn get(authority: &str, from_server: &[u8], sent: &mut Vec<u8>, peer: &mut Peer) -> Result<Vec<u8>, Error> {
    let host = authority.split(':').next().unwrap().as_bytes();
    let mut session = connect(Replay { from_server, sent }, host, &entropy(12345), Some(NOW), peer)?;
    let mut out = vec![0; 8000];
    let request = Request { host: authority.as_bytes(), path: b"/", cookie: b"", body: None };
    let len = request.send(&mut session, false, &mut out)?;
    session.close();
    out.truncate(len);
    Ok(out)
}

fn host_number(host: HostMatch) -> i32 {
    match host {
        HostMatch::Yes => 1,
        HostMatch::No => 0,
        HostMatch::Unknown => -1,
    }
}

fn sessions(rng: &mut Rng, recording: &mut Recording) {
    let mut fold = Fold::default();
    for (name, authority) in SESSIONS {
        let original = load(&format!("{name}.server"));
        for change in 0..40 {
            let mut stream = original.clone();
            if change > 0 {
                let at = rng.below(stream.len() as u32);
                stream[at] ^= 1 + rng.below(255) as u8;
            }
            let (mut sent, mut peer) = (Vec::new(), Peer::default());
            let result = get(authority, &stream, &mut sent, &mut peer);
            fold.number(result.as_ref().map_or(-1, |out| out.len() as i64));
            if let Ok(out) = result.as_ref()
                && !out.is_empty()
            {
                fold.bytes(out);
            }
            fold.bytes(&sent);
            if change == 0 {
                fold.number(peer.signature.map_or(-2, |valid| if valid.is_ok() { 0 } else { -1 }));
                fold.number(peer.host.map_or(-2, host_number));
                fold.number(i32::from(peer.anchored));
                fold.bytes(peer.common_name.bytes());
                fold.bytes(peer.not_after.bytes());
            }
        }
        recording.check_fold(name, &mut fold);
    }
}

fn certificates(rng: &mut Rng, recording: &mut Recording) {
    let hosts = ["ec.test", "a.wild.test", "a.b.wild.test", "wild.test", "RSA.test", "", "Test Intermediate"];
    let mut fold = Fold::default();
    for file in ["ec.der", "rsa.der", "mid.der"] {
        let original = load(file);
        for change in 0..4000 {
            let mut der = original.clone();
            for _ in 0..if change > 0 { 1 + rng.below(3) } else { 0 } {
                let at = rng.below(der.len() as u32);
                der[at] = rng.byte();
            }
            let certificate = Certificate::parse(&der);
            fold.number(if certificate.is_some() { 0 } else { -1 });
            let Some(certificate) = certificate else { continue };
            fold.bytes(certificate.common_name);
            fold.number(match certificate.key.kind {
                KeyKind::Other => 0,
                KeyKind::Rsa => 1,
                KeyKind::Ec => 2,
            });
            fold.bytes(certificate.key.bytes);
            for host in hosts {
                fold.number(i32::from(certificate.matches_host(host.as_bytes()) == HostMatch::Yes));
            }
            fold.number(i32::from(certificate.names().1));
            fold.number(i32::from(certificate.has_started(&NOW)));
            fold.number(i32::from(certificate.has_ended(&NOW)));
        }
    }
    recording.check_fold("certificates", &mut fold);
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("tls");
    let mut rng = Rng::new(0x7715);
    sessions(&mut rng, &mut recording);
    certificates(&mut rng, &mut recording);
    recording.finish();
}

#[test]
fn a_certificate_for_another_host_or_out_of_date_is_refused() {
    for (name, authority) in &SESSIONS[2..4] {
        let result = get(authority, &load(&format!("{name}.server")), &mut Vec::new(), &mut Peer::default());
        assert_eq!(result.err(), Some(Error::Refused), "{name}");
    }
}
