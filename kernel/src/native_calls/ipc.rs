use core::ffi::c_int;

use super::{Arguments, calls};
use crate::descriptors::{Outcome, Refusal, Step, code, socket_programs, wait_until_done};
use crate::ipc::{queue, semaphore, shared_memory, socket, system_v};
use crate::mappings::programs as mappings;
use crate::user;
use crate::wait::Wait;
use abi::{mq_attr, sembuf};

const KIND: usize = 8;
const LONGEST_MESSAGE: usize = 192;

fn change_semaphores(a: &Arguments) -> Option<c_int> {
    const MOST: usize = 16;
    let count = Some(a.word(2) as u32 as usize).filter(|count| (1..=MOST).contains(count))?;
    let mut changes = [sembuf { sem_num: 0, sem_op: 0, sem_flg: 0 }; MOST];
    for (index, change) in changes[..count].iter_mut().enumerate() {
        *change = a.read_nth(1, index)?;
    }
    Some(system_v::change_set(a.int(0), &changes[..count]))
}

fn send_message(a: &Arguments) -> Option<c_int> {
    let len = a.small_len(2).filter(|&len| len <= LONGEST_MESSAGE)?;
    let message = a.input(1, KIND + len)?;
    let (kind, bytes) = message.split_first_chunk::<KIND>()?;
    Some(system_v::send(a.int(0), i64::from_le_bytes(*kind), bytes, a.int(3)))
}

fn receive_message(a: &Arguments) -> Option<usize> {
    let room = a.small_len(2).filter(|&len| len <= LONGEST_MESSAGE)?;
    a.can_fill(1, KIND + room)?;
    let message = system_v::receive(a.int(0), a.signed(3), 0)?;
    let len = message.bytes.len().min(room);
    let is_written = user::write(a.word(1), &message.kind.to_le_bytes())
        && user::write(a.word(1) + KIND as u64, &message.bytes[..len]);
    is_written.then_some(len)
}

fn receive_locally(number: c_int, out: &mut [u8], waits: bool) -> Outcome {
    if waits {
        return wait_until_done(|| socket::receive(number, out, Wait::Join));
    }
    match socket::receive(number, out, Wait::GiveUp) {
        Step::Done(outcome) => outcome,
        _ => Err(Refusal::TryAgain),
    }
}

fn receive_from_queue(a: &Arguments) -> Option<usize> {
    if a.has(3) {
        a.can_write::<c_int>(3)?;
    }
    let mut out = a.output(1, a.len(2))?;
    let (len, priority) = queue::receive(a.int(0), &mut out)?;
    out.give(len)?;
    a.write_if_wanted(3, priority.cast_signed())?;
    Some(len)
}

fn queue_settings(number: c_int) -> Option<mq_attr> {
    queue::settings(number).map(|[mq_flags, mq_maxmsg, mq_msgsize, mq_curmsgs]| mq_attr {
        mq_flags,
        mq_maxmsg,
        mq_msgsize,
        mq_curmsgs,
    })
}

fn change_queue(a: &Arguments) -> Option<()> {
    let new = a.read::<mq_attr>(1)?;
    let before = queue_settings(a.int(0))?;
    queue::set_waiting(a.int(0), new.mq_flags == 0)?;
    a.write_if_wanted(2, before)
}

fn wait_for_any(a: &Arguments) -> Option<usize> {
    const MOST: usize = 16;
    let count = a.small_len(1).filter(|count| (1..=MOST).contains(count))?;
    let mut numbers = [0; MOST];
    for (index, number) in numbers[..count].iter_mut().enumerate() {
        *number = a.read_nth(0, index)?;
    }
    socket::wait_for_any(&numbers[..count])
}

calls! {
    SYS_mq_open STDIO |a| => queue::open(&a.text(0)?, a.int(1), a.int(2))?;
    SYS_mq_unlink STDIO |a| => queue::unlink(&a.text(0)?)?;
    SYS_mq_send STDIO |a| => queue::send(a.int(0), &a.input(1, a.len(2))?, a.word(3) as u32);
    SYS_mq_receive STDIO |a| => receive_from_queue(a)?;
    SYS_mq_getattr STDIO |a| => { a.can_write::<mq_attr>(1)?; a.write(1, queue_settings(a.int(0))?)? };
    SYS_mq_setattr STDIO |a| => change_queue(a)?;
    SYS_semget STDIO |a| => system_v::semget(a.int(0), a.int(1), a.int(2));
    SYS_semop STDIO |a| => change_semaphores(a)?;
    SYS_semctl STDIO |a| => system_v::semctl(a.int(0), a.int(1), a.int(2), a.int(3));
    SYS_msgget STDIO |a| => system_v::msgget(a.int(0), a.int(1));
    SYS_msgsnd STDIO |a| => send_message(a)?;
    SYS_msgrcv STDIO |a| => receive_message(a)?;
    SYS_msgctl STDIO |a| => system_v::msgctl(a.int(0), a.int(1));
    SYS_shmget VM |a| => system_v::shmget(a.int(0), a.word(1), a.int(2));
    SYS_shmat VM |a| => system_v::shmat(a.int(0));
    SYS_shmdt VM |a| => mappings::detach(a.word(0));
    SYS_shmctl VM |a| => system_v::shmctl(a.int(0), a.int(1));
    SYS_shm_unlink VM |a| => shared_memory::unlink(&a.text(0)?)?;
    SYS_sem_open STDIO |a| => semaphore::open(&a.text(0)?, a.int(1), a.word(2) as u32)?;
    SYS_sem_close STDIO |a| => semaphore::close(a.int(0));
    SYS_sem_unlink STDIO |a| => semaphore::unlink(&a.text(0)?)?;
    SYS_sem_wait STDIO |a| => semaphore::wait_for(a.int(0));
    SYS_sem_trywait STDIO |a| => semaphore::try_wait(a.int(0));
    SYS_sem_post STDIO |a| => semaphore::post(a.int(0));
    SYS_sem_getvalue STDIO |a| => a.write(1, semaphore::value(a.int(0))? as c_int)?;
    SYS_unix_listen STDIO |a| => socket::listen(a.path(0)?.bytes())?;
    SYS_unix_connect STDIO |a| => socket::connect(a.path(0)?.bytes(), None)?;
    SYS_unix_accept STDIO |a| => socket::unix_accept(a.int(0));
    SYS_unix_send STDIO |a| => { let data = a.input(1, a.len(2))?; wait_until_done(|| socket::send(a.int(0), &data, Wait::Join)) };
    SYS_unix_recv STDIO |a| => code(user::fill_in_parts(a.word(1), a.len(2), |out, done| receive_locally(a.int(0), out, done == 0)));
    SYS_unix_close STDIO |a| => socket::close(a.int(0))?;
    SYS_unix_shutdown STDIO |a| => socket::unix_shutdown(a.int(0), a.int(1));
    SYS_unix_unlisten STDIO |a| => socket::unix_unlisten(a.int(0));
    SYS_unix_wait_any STDIO |a| => wait_for_any(a)?;
    SYS_socketpair STDIO |a| => { a.can_write::<[c_int; 2]>(0)?; a.write(0, socket::pair()?)? };
    SYS_sendfd STDIO |a| => socket_programs::send_file(a.int(0), a.int(1));
    SYS_recvfd STDIO |a| => socket_programs::receive_file(a.int(0));
}
