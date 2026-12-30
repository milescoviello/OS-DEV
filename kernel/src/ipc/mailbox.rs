use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::descriptors::{HUNG_UP, Open, PEER_WRITES_NO_MORE, Refusal};
use crate::lock::Lock;
use crate::processes::Process;
use crate::task::Task;
use crate::wait::{Wait, Waiters};

pub const ROOM: usize = 212_992;
const MOST_MESSAGES: usize = 512;
const MOST_FILES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Datagrams,
    Packets,
}

pub type Name = Arc<Vec<u8>>;

#[derive(Clone, Default)]
pub struct Message {
    pub data: Vec<u8>,
    pub files: Vec<Arc<Open>>,
    pub from: Option<Name>,
    pub sender: Option<[u32; 3]>,
}

impl Message {
    pub fn with(data: &[u8]) -> Option<Self> {
        let mut own = Vec::new();
        own.try_reserve_exact(data.len()).ok()?;
        own.extend_from_slice(data);
        Some(Self { data: own, ..Self::default() })
    }
}

pub enum Received {
    Message(Message),
    End,
    Nothing,
    NotConnected,
}

pub enum Sent {
    To(u32),
    Blocked,
    Refused(Refusal),
}

struct Mailbox {
    number: u32,
    kind: Kind,
    name: Option<Name>,
    peer: Option<u32>,
    has_lost_its_peer: bool,
    program: c_int,
    messages: VecDeque<Message>,
    bytes: usize,
    is_listening: bool,
    callers: VecDeque<u32>,
    reads_no_more: bool,
    writes_no_more: bool,
    readers: Waiters,
    writers: Waiters,
}

/// In the order of their numbers, which are never used again.
struct Mailboxes(Vec<Mailbox>);

static ALL: Lock<Mailboxes> = Lock::new(Mailboxes(Vec::new()));
static NEXT_NUMBER: AtomicU32 = AtomicU32::new(1);

impl Mailbox {
    fn has_room_for(&self, len: usize) -> bool {
        self.messages.len() < MOST_MESSAGES && self.bytes + len <= ROOM
    }

    fn is_over(&self) -> bool {
        self.reads_no_more || self.has_lost_its_peer
    }

    fn needs_a_peer(&self) -> bool {
        self.kind == Kind::Packets && self.peer.is_none()
    }
}

impl Mailboxes {
    fn get(&mut self, number: u32) -> Option<&mut Mailbox> {
        let index = self.0.binary_search_by_key(&number, |mailbox| mailbox.number).ok()?;
        self.0.get_mut(index)
    }

    fn named(&self, name: &[u8]) -> Option<u32> {
        let is_it = |mailbox: &&Mailbox| mailbox.name.as_ref().is_some_and(|own| ***own == *name);
        self.0.iter().filter(is_it).max_by_key(|mailbox| mailbox.is_listening).map(|mailbox| mailbox.number)
    }

    fn add(&mut self, kind: Kind, program: c_int) -> Option<u32> {
        self.0.try_reserve(1).ok()?;
        let number = NEXT_NUMBER.fetch_add(1, Relaxed);
        self.0.push(Mailbox {
            number,
            kind,
            name: None,
            peer: None,
            has_lost_its_peer: false,
            program,
            messages: VecDeque::new(),
            bytes: 0,
            is_listening: false,
            callers: VecDeque::new(),
            reads_no_more: false,
            writes_no_more: false,
            readers: Waiters::new(),
            writers: Waiters::new(),
        });
        Some(number)
    }

    fn files_on_their_way(&self) -> usize {
        self.0.iter().flat_map(|mailbox| &mailbox.messages).map(|message| message.files.len()).sum()
    }

    fn receiver(&self, own: Option<u32>, to: Option<&[u8]>) -> Result<u32, Refusal> {
        match to {
            Some(name) => self.named(name).ok_or(Refusal::NobodyThere),
            None => own.ok_or(Refusal::NotConnected),
        }
    }
}

fn this_program() -> c_int {
    Process::current().map_or(-1, Process::id)
}

fn with<T>(number: u32, work: impl FnOnce(&mut Mailbox) -> T) -> Option<T> {
    ALL.lock().get(number).map(work)
}

pub fn forget(task: *mut Task) {
    for mailbox in &mut ALL.lock().0 {
        mailbox.readers.forget(task);
        mailbox.writers.forget(task);
    }
}

pub fn new(kind: Kind) -> Option<u32> {
    ALL.lock().add(kind, this_program())
}

pub fn pair(kind: Kind) -> Option<[u32; 2]> {
    let (first, second) = (new(kind)?, new(kind));
    let Some(second) = second else {
        close(first);
        return None;
    };
    with(first, |mailbox| mailbox.peer = Some(second));
    with(second, |mailbox| mailbox.peer = Some(first));
    Some([first, second])
}

pub fn bind(number: u32, name: &Name) -> Result<(), Refusal> {
    let has_file = !name.starts_with(&[0]);
    let mut all = ALL.lock();
    match all.named(name).and_then(|other| all.get(other)) {
        // Its file was removed, or the new one could not have been made.
        Some(other) if has_file => other.name = None,
        Some(_) => return Err(Refusal::IsTaken),
        None => {}
    }
    let own = all.get(number).filter(|own| own.name.is_none()).ok_or(Refusal::Failed)?;
    own.name = Some(name.clone());
    Ok(())
}

pub fn is_listening(number: u32) -> bool {
    with(number, |own| own.is_listening).unwrap_or(false)
}

pub fn ended(number: u32) -> u32 {
    let ends = |own: &mut Mailbox| {
        let is_alone = own.kind == Kind::Packets && own.has_lost_its_peer;
        [is_alone || own.reads_no_more, is_alone || own.writes_no_more]
    };
    match with(number, ends) {
        Some([true, true]) => HUNG_UP | PEER_WRITES_NO_MORE,
        Some([true, false]) => PEER_WRITES_NO_MORE,
        _ => 0,
    }
}

pub fn listen(number: u32) -> Option<()> {
    let can_listen = |own: &Mailbox| own.kind == Kind::Packets && own.name.is_some() && own.peer.is_none();
    with(number, |own| can_listen(own).then(|| own.is_listening = true))?
}

pub fn connect(number: u32, name: &[u8]) -> Result<(), Refusal> {
    let program = this_program();
    let mut all = ALL.lock();
    let kind = all.get(number).ok_or(Refusal::Failed)?.kind;
    let other = all.named(name).ok_or(Refusal::NobodyThere)?;
    let there = all.get(other).filter(|there| there.kind == kind).ok_or(Refusal::OtherKind)?;
    let peer = match kind {
        Kind::Datagrams => other,
        Kind::Packets => {
            there.is_listening.then_some(()).ok_or(Refusal::NobodyThere)?;
            there.callers.try_reserve(1).map_err(|_| Refusal::Failed)?;
            let (own_name, there_program) = (there.name.clone(), there.program);
            let new = all.add(kind, there_program).ok_or(Refusal::Failed)?;
            if let Some(new) = all.get(new) {
                (new.name, new.peer) = (own_name, Some(number));
            }
            if let Some(there) = all.get(other) {
                there.callers.push_back(new);
                there.readers.wake();
            }
            new
        }
    };
    let own = all.get(number).ok_or(Refusal::Failed)?;
    (own.peer, own.program) = (Some(peer), program);
    Ok(())
}

pub fn has_name(name: &[u8]) -> bool {
    ALL.lock().named(name).is_some()
}

pub fn accept(number: u32) -> Option<u32> {
    let program = this_program();
    let mut all = ALL.lock();
    let new = all.get(number)?.callers.pop_front()?;
    all.get(new)?.program = program;
    Some(new)
}

pub fn send(number: u32, to: Option<&[u8]>, message: &mut Option<Message>, wait: Wait) -> Sent {
    let len = message.as_ref().map_or(0, |message| message.data.len());
    let mut all = ALL.lock();
    let Some(own) = all.get(number) else { return Sent::Refused(Refusal::Failed) };
    let (kind, peer, name) = (own.kind, own.peer, own.name.clone());
    if own.writes_no_more || own.has_lost_its_peer {
        return Sent::Refused(Refusal::PeerIsGone);
    }
    if len > ROOM {
        return Sent::Refused(Refusal::TooLong);
    }
    let files = message.as_ref().map_or(0, |message| message.files.len());
    if files > 0 && all.files_on_their_way() + files > MOST_FILES {
        return Sent::Refused(Refusal::TryAgain);
    }
    let receiver = match all.receiver(peer, to) {
        Ok(receiver) => receiver,
        Err(refusal) => return Sent::Refused(refusal),
    };
    let gone = if kind == Kind::Packets { Refusal::PeerIsGone } else { Refusal::NobodyThere };
    let Some(there) = all.get(receiver).filter(|there| there.kind == kind) else { return Sent::Refused(gone) };
    there.writers.leave();
    if there.reads_no_more {
        return Sent::Refused(Refusal::PeerIsGone);
    }
    if !there.has_room_for(len) || there.messages.try_reserve(1).is_err() {
        there.writers.join_if(wait);
        return Sent::Blocked;
    }
    if let Some(message) = message.take() {
        there.bytes += len;
        there.messages.push_back(Message { from: name, ..message });
        there.readers.wake();
    }
    Sent::To(receiver)
}

pub fn receive(number: u32, stays: bool, wait: Wait) -> Received {
    let received = with(number, |own| {
        own.readers.leave();
        if stays && let Some(message) = own.messages.front() {
            return Received::Message(message.clone());
        }
        if let Some(message) = own.messages.pop_front() {
            own.bytes -= message.data.len();
            own.writers.wake();
            return Received::Message(message);
        }
        if own.is_over() {
            return Received::End;
        }
        if own.needs_a_peer() {
            return Received::NotConnected;
        }
        own.readers.join_if(wait);
        Received::Nothing
    });
    received.unwrap_or(Received::NotConnected)
}

/// Who wants to write waits for room at the other end.
pub fn hear(number: u32, writes: bool, joins: bool) {
    let mut all = ALL.lock();
    let Some(own) = all.get(number) else { return };
    own.readers.hear(joins);
    if let Some(there) = own.peer.and_then(|peer| all.get(peer)) {
        there.writers.hear(joins && writes);
    }
}

pub fn times_changed(number: u32) -> u32 {
    with(number, |own| own.readers.times_woken()).unwrap_or(0)
}

pub fn can_read(number: u32) -> bool {
    with(number, |own| !own.messages.is_empty() || !own.callers.is_empty() || own.is_over()).unwrap_or(false)
}

pub fn can_write(number: u32) -> bool {
    let mut all = ALL.lock();
    let peer = all.get(number).and_then(|own| own.peer);
    peer.and_then(|peer| all.get(peer)).is_none_or(|there| there.has_room_for(1) || there.reads_no_more)
}

pub fn next_len(number: u32) -> usize {
    with(number, |own| own.messages.front().map_or(0, |message| message.data.len())).unwrap_or(0)
}

pub fn name(number: u32) -> Option<Name> {
    with(number, |own| own.name.clone())?
}

pub fn has_peer(number: u32) -> bool {
    with(number, |own| own.peer.is_some()).unwrap_or(false)
}

pub fn name_of_peer(number: u32) -> Option<Name> {
    let peer = with(number, |own| own.peer)??;
    with(peer, |there| there.name.clone())?
}

pub fn program_of_peer(number: u32) -> Option<c_int> {
    let peer = with(number, |own| own.peer)??;
    with(peer, |there| there.program)
}

pub fn shut_down(number: u32, reads: bool, writes: bool) -> Option<()> {
    let mut all = ALL.lock();
    let own = all.get(number)?;
    let (kind, peer) = (own.kind, own.peer?);
    own.reads_no_more |= reads;
    own.writes_no_more |= writes;
    own.readers.wake();
    own.writers.wake();
    if let Some(there) = all.get(peer).filter(|_| kind == Kind::Packets) {
        there.reads_no_more |= writes;
        there.writes_no_more |= reads;
        there.readers.wake();
        there.writers.wake();
    }
    Some(())
}

/// What is on its way is dropped after the lock is free, because one of the files can be a socket too.
pub fn close(number: u32) {
    let mut all = ALL.lock();
    let Ok(index) = all.0.binary_search_by_key(&number, |mailbox| mailbox.number) else { return };
    let mut own = all.0.remove(index);
    own.readers.wake();
    own.writers.wake();
    if let Some(there) = own.peer.filter(|_| own.kind == Kind::Packets).and_then(|peer| all.get(peer)) {
        (there.peer, there.has_lost_its_peer) = (None, true);
        there.readers.wake();
        there.writers.wake();
    }
    drop(all);
    own.callers.iter().for_each(|&caller| close(caller));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(from: u32, to: Option<&[u8]>, text: &[u8]) -> Result<(), Option<Refusal>> {
        let mut message = Some(Message { data: text.to_vec(), ..Message::default() });
        match send(from, to, &mut message, Wait::GiveUp) {
            Sent::To(_) => Ok(()),
            Sent::Blocked => Err(None),
            Sent::Refused(refusal) => Err(Some(refusal)),
        }
    }

    fn next(number: u32) -> Option<Vec<u8>> {
        match receive(number, false, Wait::GiveUp) {
            Received::Message(message) => Some(message.data),
            Received::End => Some(b"end".to_vec()),
            Received::Nothing | Received::NotConnected => None,
        }
    }

    #[test]
    fn messages_stay_apart_and_a_connection_ends() {
        let [first, second] = pair(Kind::Packets).unwrap();
        for text in [&b"one"[..], b"", b"three"] {
            post(first, None, text).unwrap();
        }
        assert_eq!(next_len(second), 3);
        assert_eq!([0; 4].map(|_| next(second)), [Some(b"one".to_vec()), Some(vec![]), Some(b"three".to_vec()), None]);
        assert_eq!(post(first, None, &[0; ROOM + 1]), Err(Some(Refusal::TooLong)));
        post(second, None, &[0; ROOM]).unwrap();
        assert_eq!(post(second, None, b"x"), Err(None));
        close(second);
        assert_eq!((next(first).map(|data| data.len()), next(first)), (Some(ROOM), Some(b"end".to_vec())));
        assert_eq!(post(first, None, b"x"), Err(Some(Refusal::PeerIsGone)));
        close(first);
    }

    #[test]
    fn a_name_is_enough_for_datagrams_but_packets_need_a_connection() {
        let name = |text: &[u8]| Arc::new(text.to_vec());
        let (server, client) = (new(Kind::Datagrams).unwrap(), new(Kind::Datagrams).unwrap());
        bind(server, &name(b"/mail")).unwrap();
        bind(client, &name(b"\0me")).unwrap();
        let other = new(Kind::Datagrams).unwrap();
        assert_eq!(bind(other, &name(b"\0me")), Err(Refusal::IsTaken));
        close(other);
        post(client, Some(b"/mail"), b"hello").unwrap();
        let Received::Message(message) = receive(server, true, Wait::GiveUp) else { panic!("no message") };
        assert_eq!((message.from, next(server)), (Some(name(b"\0me")), Some(b"hello".to_vec())));
        assert_eq!(post(client, Some(b"/none"), b"x"), Err(Some(Refusal::NobodyThere)));
        assert_eq!(connect(client, b"/mail"), Ok(()));
        close(server);
        assert_eq!(post(client, None, b"x"), Err(Some(Refusal::NobodyThere)));
        close(client);

        let (server, client) = (new(Kind::Packets).unwrap(), new(Kind::Packets).unwrap());
        bind(server, &name(b"/packets")).unwrap();
        assert_eq!(connect(client, b"/packets"), Err(Refusal::NobodyThere));
        let other = new(Kind::Datagrams).unwrap();
        assert_eq!(connect(other, b"/packets"), Err(Refusal::OtherKind));
        close(other);
        assert_eq!((listen(server), connect(client, b"/packets"), can_read(server)), (Some(()), Ok(()), true));
        post(client, None, b"early").unwrap();
        let accepted = accept(server).unwrap();
        assert_eq!((next(accepted), name_of_peer(client)), (Some(b"early".to_vec()), Some(name(b"/packets"))));
        for number in [accepted, server, client] {
            close(number);
        }
    }
}
