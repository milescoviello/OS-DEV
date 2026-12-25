use alloc::string::String;
use alloc::vec::Vec;

use ulib::system::*;

use super::descriptor_test::{new_pipe, next};
use super::process_test::{start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("sockets: one direction closes", one_direction_closes),
    ("sockets: a name can be used again", name_is_free_again),
    ("sockets: two processes talk", processes_talk),
    ("sockets: the one with data is found", one_with_data_is_found),
    ("sockets: an open file goes through one", file_goes_through),
];

const WRITING: i32 = 1;

fn pair() -> Result<[i32; 2], String> {
    let mut ends = [0; 2];
    expect(socket_pair(&mut ends), "pair of sockets")?;
    Ok(ends)
}

fn received(socket: i32) -> Option<Vec<u8>> {
    let mut room = [0; 64];
    let len = receive_bytes(socket, &mut room)?;
    Some(room[..len as usize].into())
}

fn one_direction_closes() -> Outcome {
    let [one, other] = pair()?;
    check(send_bytes(one, b"hi") == Some(2), "it took no data")?;
    check(shut_down(one, WRITING).is_some(), "it cannot be closed")?;
    check(received(other).as_deref() == Some(b"hi"), "data from before was lost")?;
    check(received(other).as_deref() == Some(b""), "the reader does not see the end")?;
    check(send_bytes(one, b"x").is_none(), "a closed direction took data")?;
    check(send_bytes(other, b"yo") == Some(2) && received(one).as_deref() == Some(b"yo"), "both directions closed")
}

fn name_is_free_again() -> Outcome {
    const NAME: Name = Name(b"/run/again");
    let listener = expect(listen(NAME), "listener")? as i32;
    check(stop_listening(listener).is_some(), "it does not stop")?;
    check(connect(NAME).is_none(), "somebody still answers")?;
    check(listen(NAME).is_some(), "the name is still taken")?;
    let mut long_name = [b'n'; 199];
    long_name[0] = b'/';
    check(listen(Name(&long_name)).is_none(), "a name that is too long was cut")
}

fn processes_talk() -> Outcome {
    const NAME: Name = Name(b"/run/talk");
    let listener = expect(listen(NAME), "listener")? as i32;
    let child = start_check(|| {
        let Some(socket) = connect(NAME) else { return false };
        send_bytes(socket as i32, b"ping").is_some() && received(socket as i32).as_deref() == Some(b"pong")
    })?;
    let socket = expect(accept(listener), "caller")? as i32;
    check(received(socket).as_deref() == Some(b"ping"), "another message came")?;
    check(send_bytes(socket, b"pong").is_some() && went_well(child), "the answer did not arrive")
}

fn one_with_data_is_found() -> Outcome {
    const NAME: Name = Name(b"/run/many");
    let listener = expect(listen(NAME), "listener")? as i32;
    let child = start_check(|| {
        let (Some(_silent), Some(socket)) = (connect(NAME), connect(NAME)) else { return false };
        send_bytes(socket as i32, b"x").is_some() && received(socket as i32).as_deref() == Some(b"y")
    })?;
    let sockets = [expect(accept(listener), "first caller")? as i32, expect(accept(listener), "second caller")? as i32];
    check(wait_for_any(&sockets, 2) == Some(1), "it found the silent one")?;
    check(received(sockets[1]).as_deref() == Some(b"x"), "another message came")?;
    check(send_bytes(sockets[1], b"y").is_some() && went_well(child), "the answer did not arrive")
}

fn file_goes_through() -> Outcome {
    let [output, input] = new_pipe()?;
    let [one, other] = pair()?;
    write(input, b"SCM!");
    check(pass_file(one, output).is_some(), "it cannot be sent")?;
    let copy = expect(passed_file(other), "file")? as i32;
    check(copy != output && next(copy).as_deref() == Some(b"SCM!"), "another file came")
}
