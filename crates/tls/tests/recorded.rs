use std::path::Path;

use testkit::{Fold, Recording, Rng};
use tls::certificate::{Certificate, DateTime, KeyKind};
use tls::https::Request;
use tls::{Error, Peer, Problem, Transport, Trust, connect};

const NOW: DateTime = DateTime { year: 2026, month: 12, day: 25, hour: 12, minute: 0, second: 0 };
const SESSIONS: [(&str, &str); 5] = [
    ("ec-aes", "site.test"),
    ("rsa-chacha", "site.test"),
    ("wrong-host", "site.test"),
    ("out-of-date", "site.test"),
    ("example-com", "example.com"),
];

fn load(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/recorded/tls").join(name)).unwrap()
}

/// `tests/make-tls-cases.py` has the same numbers.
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

fn get(
    authority: &str,
    from_server: &[u8],
    trust: &Trust,
    sent: &mut Vec<u8>,
    peer: &mut Peer,
) -> Result<Vec<u8>, Error> {
    let host = authority.split(':').next().unwrap().as_bytes();
    let mut session = connect(Replay { from_server, sent }, host, &entropy(12345), trust, peer)?;
    let mut out = vec![0; 8000];
    let request = Request { host: authority.as_bytes(), path: b"/", cookie: b"", body: None };
    let len = request.send(&mut session, false, &mut out)?;
    session.close();
    out.truncate(len);
    Ok(out)
}

fn sessions(rng: &mut Rng, recording: &mut Recording) {
    let mut fold = Fold::default();
    let trust = Trust { accepts_unknown_root: true, ..Trust::usual(Some(NOW)) };
    for (name, authority) in SESSIONS {
        let original = load(&format!("{name}.server"));
        for change in 0..40 {
            let mut stream = original.clone();
            if change > 0 {
                let at = rng.below(stream.len() as u32);
                stream[at] ^= 1 + rng.below(255) as u8;
            }
            let (mut sent, mut peer) = (Vec::new(), Peer::default());
            let result = get(authority, &stream, &trust, &mut sent, &mut peer);
            fold.number(result.as_ref().map_or(-1, |out| out.len() as i64));
            if let Ok(out) = result.as_ref()
                && !out.is_empty()
            {
                fold.bytes(out);
            }
            fold.bytes(&sent);
            if change == 0 {
                let expected = match name {
                    "wrong-host" => Some(Problem::OtherHost),
                    "out-of-date" => Some(Problem::OutOfDate),
                    "example-com" => None,
                    _ => Some(Problem::UnknownRoot),
                };
                assert_eq!(peer.problem, expected, "{name}");
                let is_whole =
                    result.is_ok_and(|page| name == "example-com" || page.ends_with(b"line 149 of the page</p>\n"));
                assert_eq!(is_whole, expected.is_none_or(|problem| problem == Problem::UnknownRoot), "{name}");
                fold.bytes(peer.common_name.bytes());
                fold.bytes(peer.not_after.bytes());
            }
        }
        recording.check_fold(name, &mut fold);
    }
}

fn certificates(rng: &mut Rng, recording: &mut Recording) {
    let hosts = ["site.test", "www.site.test", "a.www.site.test", "SITE.test", "other.test", "", "Test Middle"];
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
                fold.number(i32::from(certificate.is_for_host(host.as_bytes())));
            }
            fold.number(i32::from(certificate.has_started(&NOW)));
            fold.number(i32::from(certificate.has_ended(&NOW)));
        }
    }
    recording.check_fold("certificates", &mut fold);
}

#[test]
fn sessions_go_as_recorded() {
    let mut recording = Recording::open("tls");
    let mut rng = Rng::new(0x7715);
    sessions(&mut rng, &mut recording);
    certificates(&mut rng, &mut recording);
    recording.finish();
}

fn answers() -> Vec<(String, Vec<u8>)> {
    let all = load("answers.bin");
    let (mut rest, mut answers) = (&all[..], Vec::new());
    while let [len, more @ ..] = rest {
        let (name, more) = more.split_at(usize::from(*len));
        let [high, low, more @ ..] = more else { panic!("cut off") };
        let (answer, more) = more.split_at(u16::from_be_bytes([*high, *low]).into());
        answers.push((String::from_utf8(name.to_vec()).unwrap(), answer.to_vec()));
        rest = more;
    }
    answers
}

#[test]
fn only_a_server_that_proves_a_known_certificate_is_accepted() {
    let root = load("root.der");
    let refused = |problem| Some((Error::Refused, Some(problem)));
    let expected = |name: &str, accepts_unknown_root: bool| match name {
        "good-ec" | "good-rsa" | "good-p384" => None,
        "itself" | "broken-link" if accepts_unknown_root => None,
        "itself" | "broken-link" => refused(Problem::UnknownRoot),
        "wrong-proof" | "wrong-proof-itself" => refused(Problem::NoProof),
        "no-proof" | "swapped-first" => Some((Error::Failed, None)),
        "no-certificate" => Some((Error::Failed, Some(Problem::NoCertificate))),
        "swapped" => refused(Problem::OtherHost),
        _ => panic!("{name}"),
    };
    for (name, answer) in answers() {
        for accepts_unknown_root in [false, true] {
            let trust = Trust { now: Some(NOW), roots: &root, accepts_unknown_root };
            let (mut sent, mut peer) = (Vec::new(), Peer::default());
            let transport = Replay { from_server: &answer, sent: &mut sent };
            let result = connect(transport, b"site.test", &entropy(12345), &trust, &mut peer);
            let found = result.err().map(|error| (error, peer.problem));
            assert_eq!(found, expected(&name, accepts_unknown_root), "{name}");
        }
    }
}
