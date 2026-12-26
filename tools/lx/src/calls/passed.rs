use std::io::Read;
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::thread::scope;

use crate::files::{receive, send};
use crate::linux::EAGAIN;
use crate::report::Report;

/// A descriptor belongs to the bytes it was sent with. Firefox closes the wrong one when it comes with other bytes.
pub fn check(report: &mut Report) {
    const MESSAGES: usize = 3000;
    const DO_NOT_WAIT: i32 = 0x40;
    let (one, mut other) = UnixStream::pair().expect("a pair of sockets");
    let mut room = [0; 4096];
    report.check_eq(receive(&other, &mut room, DO_NOT_WAIT).err(), Some(EAGAIN), "MSG_DONTWAIT does not wait");
    let mut take = |other: &UnixStream| receive(other, &mut room, 0).map(|(len, files)| (len, files.len()));
    send(&one, b"ab", None).expect("sendmsg");
    send(&one, b"cd", Some(one.as_fd())).expect("sendmsg");
    send(&one, b"ef", None).expect("sendmsg");
    report.check_eq(take(&other), Ok((4, 1)), "a read ends after the message that brings a file");
    report.check_eq(take(&other), Ok((2, 0)), "...and the next one goes on behind it");
    send(&one, b"g", Some(one.as_fd())).expect("sendmsg");
    let len = other.read(&mut [0; 8]).ok();
    send(&one, b"h", None).expect("sendmsg");
    report.check_eq((len, take(&other)), (Some(1), Ok((1, 0))), "a plain read drops the file");
    let (mut is_right, mut all) = (true, 0);
    scope(|scope| {
        scope.spawn(|| {
            for at in 0..MESSAGES {
                let has_file = at % 3 == 0;
                let mut text = vec![b'.'; 1 + at % 200];
                text[0] = if has_file { b'F' } else { b'.' };
                send(&one, &text, has_file.then(|| one.as_fd())).expect("sendmsg");
            }
            one.shutdown(Shutdown::Write).expect("shutdown");
        });
        while let Ok((len @ 1.., files)) = receive(&other, &mut room, 0) {
            is_right &= room[..len].iter().filter(|&&byte| byte == b'F').count() == files.len();
            all += files.len();
        }
    });
    report.check_eq(
        (is_right, all),
        (true, MESSAGES / 3),
        "each file comes with its own message while another thread sends",
    );
}
