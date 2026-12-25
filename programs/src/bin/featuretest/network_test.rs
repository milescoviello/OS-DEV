use alloc::format;
use alloc::string::String;

use ulib::process::{Fork, fork, wait_for};
use ulib::system::*;
use ulib::{files, network, program, sleep_ms, uptime_ms};

use super::descriptor_test::next;
use super::process_test::{start, start_check, went_well};
use super::rights_test::{Instruction, JUMP_UNLESS_EQUAL, LOAD, LOAD_CONTEXT, RETURN, encoded};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("packet filter: it stops replies", filter_drops),
    ("network files: a connection", connection_through_files),
    ("UDP: to this machine", datagram_comes_back),
    ("UDP sockets: to this machine", datagram_reaches_socket),
    ("TCP sockets: options, addresses and errors", socket_knows_state),
    ("TCP sockets: a free port refuses at once", free_port_refuses),
    ("TCP sockets: two connections and a slow server", connections_are_separate),
    ("sockets: they close with their process", sockets_close_with_process),
];

const INTERNET: u32 = 2;
const STREAM: u32 = 1;
const DATAGRAM: u32 = 2;
const THIS_MACHINE: [u8; 4] = [127, 0, 0, 1];

fn install(filter: &[Instruction]) -> bool {
    files::write("/bpf", &encoded(filter))
}

fn filter_drops() -> Outcome {
    const PING: i32 = 1;
    const DROP: i32 = 0;
    const PASS: i32 = 1;
    let drop_pings = [
        Instruction(LOAD_CONTEXT, 0, 0, 1),
        Instruction(JUMP_UNLESS_EQUAL, 0, 2, PING),
        Instruction(LOAD, 0, 0, DROP),
        Instruction(RETURN, 0, 0, 0),
        Instruction(LOAD, 0, 0, PASS),
        Instruction(RETURN, 0, 0, 0),
    ];
    let pass_all = [Instruction(LOAD, 0, 0, PASS), Instruction(RETURN, 0, 0, 0)];
    let before = ping_gateway().unwrap_or(0);
    check(before > 0, "the gateway does not answer without a filter")?;
    check(install(&drop_pings), "the filter was refused")?;
    let filtered = ping_gateway().unwrap_or(0);
    check(install(&pass_all), "the second filter was refused")?;
    check(filtered == 0, "the filter let replies through")?;
    check(ping_gateway().is_some_and(|replies| replies > 0), "the second filter drops replies, too")
}

fn connection_through_files() -> Outcome {
    const PORT: u16 = 8099;
    match expect(fork(), "child")? {
        Fork::Child => {
            let mut room = [0; 255];
            let is_asked = network::accept(PORT, &mut room).is_some_and(|request| request == b"question");
            network::respond(b"answer");
            program::exit((!is_asked).into())
        }
        Fork::Parent { child } => {
            sleep_ms(200);
            let number = expect(files::read_start("/net/tcp/clone", 7), "connection")?;
            let number = core::str::from_utf8(&number).map_err(|_| "a strange number")?.trim();
            let [control, data] = ["ctl", "data"].map(|file| format!("/net/tcp/{number}/{file}"));
            check(files::write(&control, format!("connect 127.0.0.1:{PORT}").as_bytes()), "it did not connect")?;
            check(files::write(&data, b"question"), "it did not send")?;
            let answer = expect(files::read_start(&data, 63), "answer")?;
            files::write(&control, b"close");
            check(answer == b"answer", "another answer came")?;
            check(wait_for(child) == Some(0), "the server got another question")
        }
    }
}

fn address(port: u16) -> [u8; 6] {
    let ([a, b, c, d], [low, high]) = (THIS_MACHINE, port.to_le_bytes());
    [a, b, c, d, low, high]
}

fn new_socket(kind: u32) -> Result<i32, String> {
    Ok(expect(socket(INTERNET, kind), "socket")? as i32)
}

fn datagram_comes_back() -> Outcome {
    const TO: u32 = 7777;
    const FROM: u32 = 8888;
    let (mut room, mut sender) = ([0; 32], [0; 6]);
    check(send_datagram(&THIS_MACHINE, TO << 16 | FROM, b"loop!").is_some(), "it was refused")?;
    check(receive_datagram(TO, &mut room, &mut sender) == Some(5) && room.starts_with(b"loop!"), "other data came")?;
    check(sender[..4] == THIS_MACHINE, "another sender")
}

fn datagram_reaches_socket() -> Outcome {
    const PORT: u16 = 9999;
    let (receiver, sender) = (new_socket(DATAGRAM)?, new_socket(DATAGRAM)?);
    check(use_port(receiver, PORT.into()).is_some(), "the port is taken")?;
    check(send_to(sender, &address(PORT), b"INET") == Some(4), "it was refused")?;
    let (mut room, mut from) = ([0; 16], [0; 6]);
    check(receive_from(receiver, &mut room, &mut from) == Some(4) && room.starts_with(b"INET"), "other data came")?;
    check(from[..4] == THIS_MACHINE && from[4..] != [0; 2], "another sender")
}

fn start_server(port: u16, delays_ms: &[u32]) -> Result<u32, String> {
    let server = start_check(|| {
        delays_ms.iter().all(|&delay_ms| {
            let is_asked = network::accept(port, &mut [0; 255]).is_some_and(|request| request == b"question");
            sleep_ms(delay_ms);
            network::respond(b"answer");
            is_asked
        })
    });
    sleep_ms(200);
    server
}

fn number_option(socket: i32, level: u32, name: u32) -> Option<i32> {
    let mut value = -1;
    option(socket, level, name, &mut value, None).map(|_| value)
}

fn socket_knows_state() -> Outcome {
    const PORT: u16 = 8101;
    const NOBODY: [u8; 6] = [10, 0, 2, 2, 1, 0];
    const NO_LEVEL: u32 = 999;
    let server = start_server(PORT, &[0])?;
    let client = new_socket(STREAM)?;
    for (level, name) in [(IPPROTO_TCP, TCP_NODELAY), (SOL_SOCKET, SO_REUSEADDR)] {
        check(set_option(client, level, name, &1, 4).is_some(), "an option was refused")?;
        check(number_option(client, level, name) == Some(1), "an option did not change")?;
    }
    check(set_option(client, NO_LEVEL, TCP_NODELAY, &1, 4).is_none(), "an unknown option was accepted")?;
    let (mut own, mut other) = ([0; 6], [0; 6]);
    check(peer_address(client, &mut other).is_none(), "it has another side before it is connected")?;
    check(connect_to(client, &address(PORT)).is_some(), "it did not connect")?;
    own_address(client, &mut own);
    peer_address(client, &mut other);
    check(own[4..] != [0; 2] && other == address(PORT), "it has other addresses")?;
    check(number_option(client, SOL_SOCKET, SO_ERROR) == Some(0), "it has an error")?;
    write(client, b"question");
    check(next(client).as_deref() == Some(b"answer") && went_well(server), "another answer came")?;
    let refused = new_socket(STREAM)?;
    check(connect_to(refused, &NOBODY).is_none(), "somebody answers at a free port")?;
    let errors = [(); 2].map(|()| number_option(refused, SOL_SOCKET, SO_ERROR));
    let is_known = errors[0].is_some_and(|error| [ECONNREFUSED, ETIMEDOUT].contains(&error.cast_unsigned()));
    check(is_known && errors[1] == Some(0), "another error, or it stays after it was read")
}

fn free_port_refuses() -> Outcome {
    const PORT: u16 = 8102;
    let (client, start) = (new_socket(STREAM)?, uptime_ms());
    check(connect_to(client, &address(PORT)).is_none(), "somebody answers at a free port")?;
    check(uptime_ms() - start < 1000, "it took long")?;
    let error = number_option(client, SOL_SOCKET, SO_ERROR).map(i32::cast_unsigned);
    check(error == Some(ECONNREFUSED), "another error")?;
    let (client, start) = (new_socket(STREAM)?, uptime_ms());
    let is_refused = connect_to(client, &[10, 0, 2, 2, 0, 0]).is_none();
    check(is_refused && uptime_ms() - start < 1000, "port 0 of another machine is not refused at once")
}

fn connections_are_separate() -> Outcome {
    const PORT: u16 = 8103;
    let server = start_server(PORT, &[0, 700])?;
    let clients = [new_socket(STREAM)?, new_socket(STREAM)?];
    for client in clients {
        check(connect_to(client, &address(PORT)).is_some(), "it did not connect")?;
        write(client, b"question");
    }
    let [fast, slow] = clients;
    check(next(fast).as_deref() == Some(b"answer"), "the first got another answer")?;
    set_option(slow, SOL_SOCKET, SO_RCVTIMEO, &300, 4);
    check(number_option(slow, SOL_SOCKET, SO_RCVTIMEO) == Some(300), "the time did not change")?;
    let start = uptime_ms();
    let is_early = next(slow).is_some_and(|answer| !answer.is_empty());
    check(!is_early && (250..650).contains(&(uptime_ms() - start)), "it did not wait for the time")?;
    set_option(slow, SOL_SOCKET, SO_RCVTIMEO, &5000, 4);
    let copy = expect(duplicate(slow), "copy")? as i32;
    close(slow);
    check(next(copy).as_deref() == Some(b"answer"), "the second got another answer")?;
    check(went_well(server), "the server got another question")
}

fn sockets_close_with_process() -> Outcome {
    const MORE_THAN_THERE_ARE: usize = 40;
    for _ in 0..MORE_THAN_THERE_ARE {
        check(ulib::process::wait_for(start(|| new_socket(STREAM).is_err().into())?) == Some(0), "none is left")?;
    }
    Ok(())
}
