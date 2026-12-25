use core::ffi::c_int;

use super::{Arguments, calls};
use crate::bindings::{mq_attr, sembuf};
use crate::descriptors::{socket_programs, wait_until_done};
use crate::ipc::{queue, semaphore, shared_memory, socket, system_v};
use crate::mappings::programs as mappings;
use crate::wait::Wait;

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
    let (kind, bytes) = a.input(1, KIND + len)?.split_first_chunk::<KIND>()?;
    let mut copy = [0; LONGEST_MESSAGE];
    copy[..len].copy_from_slice(bytes);
    Some(system_v::send(a.int(0), i64::from_le_bytes(*kind), &copy[..len], a.int(3)))
}

fn receive_message(a: &Arguments) -> Option<usize> {
    let room = a.small_len(2).filter(|&len| len <= LONGEST_MESSAGE)?;
    a.output(1, KIND + room)?;
    let message = system_v::receive(a.int(0), a.signed(3), 0)?;
    let len = message.bytes.len().min(room);
    let (kind, bytes) = a.output(1, KIND + room)?.split_at_mut(KIND);
    kind.copy_from_slice(&message.kind.to_le_bytes());
    bytes[..len].copy_from_slice(&message.bytes[..len]);
    Some(len)
}

fn receive_from_queue(a: &Arguments) -> Option<usize> {
    if a.has(3) {
        a.can_write::<c_int>(3)?;
    }
    let (len, priority) = queue::receive(a.int(0), a.output(1, a.len(2))?)?;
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

fn status(result: c_int) -> Option<()> {
    (result == 0).then_some(())
}

calls! {
    SYS_mq_open STDIO |a| => queue::open(&a.text(0)?, a.int(1), a.int(2))?;
    SYS_mq_unlink STDIO |a| => queue::unlink(&a.text(0)?)?;
    SYS_mq_send STDIO |a| => queue::send(a.int(0), a.input(1, a.len(2))?, a.word(3) as u32);
    SYS_mq_receive STDIO |a| => receive_from_queue(a)?;
    SYS_mq_getattr STDIO |a| => { a.can_write::<mq_attr>(1)?; a.write(1, queue_settings(a.int(0))?)? };
    SYS_mq_setattr STDIO |a| => change_queue(a)?;
    SYS_semget STDIO |a| => system_v::sysv_semget(a.int(0), a.int(1), a.int(2));
    SYS_semop STDIO |a| => change_semaphores(a)?;
    SYS_semctl STDIO |a| => system_v::sysv_semctl(a.int(0), a.int(1), a.int(2), a.int(3));
    SYS_msgget STDIO |a| => system_v::sysv_msgget(a.int(0), a.int(1));
    SYS_msgsnd STDIO |a| => send_message(a)?;
    SYS_msgrcv STDIO |a| => receive_message(a)?;
    SYS_msgctl STDIO |a| => system_v::sysv_msgctl(a.int(0), a.int(1));
    SYS_shmget VM |a| => system_v::sysv_shmget(a.int(0), a.word(1), a.int(2));
    SYS_shmat VM |a| => system_v::sysv_shmat(a.int(0));
    SYS_shmdt VM |a| => mappings::app_munmap(a.word(0), 0);
    SYS_shmctl VM |a| => system_v::sysv_shmctl(a.int(0), a.int(1));
    SYS_shm_unlink VM |a| => shared_memory::unlink(&a.text(0)?)?;
    SYS_sem_open STDIO |a| => semaphore::open(&a.text(0)?, a.int(1), a.word(2) as u32)?;
    SYS_sem_close STDIO |a| => semaphore::sem_named_close(a.int(0));
    SYS_sem_unlink STDIO |a| => semaphore::unlink(&a.text(0)?)?;
    SYS_sem_wait STDIO |a| => semaphore::sem_named_wait(a.int(0));
    SYS_sem_trywait STDIO |a| => semaphore::sem_named_trywait(a.int(0));
    SYS_sem_post STDIO |a| => semaphore::sem_named_post(a.int(0));
    SYS_sem_getvalue STDIO |a| => a.write(1, semaphore::value(a.int(0))? as c_int)?;
    SYS_unix_listen STDIO |a| => socket::listen(a.path(0)?.bytes())?;
    SYS_unix_connect STDIO |a| => socket::connect(a.path(0)?.bytes())?;
    SYS_unix_accept STDIO |a| => socket::unix_accept(a.int(0));
    SYS_unix_send STDIO |a| => { let data = a.input(1, a.len(2))?; wait_until_done(|| socket::send(a.int(0), data, Wait::Join)) };
    SYS_unix_recv STDIO |a| => { let out = a.output(1, a.len(2))?; wait_until_done(|| socket::receive(a.int(0), out, Wait::Join)) };
    SYS_unix_close STDIO |a| => socket::unix_close(a.int(0));
    SYS_unix_shutdown STDIO |a| => socket::unix_shutdown(a.int(0), a.int(1));
    SYS_unix_unlisten STDIO |a| => socket::unix_unlisten(a.int(0));
    SYS_unix_wait_any STDIO |a| => wait_for_any(a)?;
    SYS_socketpair STDIO |a| => { a.can_write::<[c_int; 2]>(0)?; a.write(0, socket::pair()?)? };
    SYS_sendfd STDIO |a| => status(socket_programs::scm_send(a.int(0), a.int(1)))?;
    SYS_recvfd STDIO |a| => socket_programs::scm_recv(a.int(0));
}
