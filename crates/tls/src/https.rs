use crate::message::Message;
use crate::{Error, Session, Transport};

/// As much as one record carries.
const MAX_REQUEST: usize = 2047;
const MAX_RESPONSE_RECORD: usize = 20_000;

pub struct Body<'a> {
    pub content_type: &'a [u8],
    pub bytes: &'a [u8],
}

pub struct Request<'a> {
    pub host: &'a [u8],
    pub path: &'a [u8],
    pub cookie: &'a [u8],
    pub body: Option<Body<'a>>,
}

fn decimal(mut value: usize, digits: &mut [u8; 20]) -> &[u8] {
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &digits[at..];
        }
    }
}

impl Request<'_> {
    fn head(&self) -> Message<MAX_REQUEST> {
        let mut head = Message::new();
        head.put(if self.body.is_some() { b"POST " } else { b"GET " });
        head.put(self.path).put(b" HTTP/1.0\r\nHost: ").put(self.host);
        if let Some(body) = &self.body {
            let len = &mut [0; 20];
            head.put(b"\r\nContent-Type: ").put(body.content_type);
            head.put(b"\r\nContent-Length: ").put(decimal(body.bytes.len(), len));
        }
        if !self.cookie.is_empty() {
            head.put(b"\r\nCookie: ").put(self.cookie);
        }
        head.put(b"\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n");
        head
    }

    /// Returns how much of the response fit into `out`. `first_event` stops after one server-sent event, because
    /// that kind of response has no end.
    pub fn send<T: Transport>(
        &self,
        session: &mut Session<T>,
        first_event: bool,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        session.write(self.head().finish()?)?;
        if let Some(body) = self.body.as_ref().filter(|body| !body.bytes.is_empty()) {
            session.write(body.bytes)?;
        }
        let mut len = 0;
        while let Some(data) = session.read(MAX_RESPONSE_RECORD) {
            let take = data.len().min(out.len() - len);
            out[len..len + take].copy_from_slice(&data[..take]);
            len += take;
            if len == out.len() || (first_event && has_first_event(&out[..len])) {
                break;
            }
        }
        Ok(len)
    }
}

pub fn has_first_event(response: &[u8]) -> bool {
    let body = (0..response.len()).find_map(|at| {
        let rest = &response[at..];
        rest.strip_prefix(b"\r\n\r\n").or_else(|| rest.strip_prefix(b"\n\n"))
    });
    body.is_some_and(|body| body.windows(2).any(|end| end == b"\n\n") || body.windows(3).any(|end| end == b"\r\n\r"))
}
