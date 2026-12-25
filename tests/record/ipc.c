// with: pipe fifo unixsock pty mbox mqueue sem sysvipc eventfd notify inotify flock
// flags: -D__asm__=if(0)__asm__
#include "record.h"
#include <setjmp.h>
#include "pipe.h"
#include "fifo.h"
#include "unixsock.h"
#include "pty.h"
#include "mbox.h"
#include "mqueue.h"
#include "eventfd.h"
#include "notify.h"
#include "inotify.h"
#include "flock.h"
struct sembuf { short sem_num, sem_op, sem_flg; };
int sem_named_open(const char *, int, unsigned); int sem_named_close(int); int sem_named_unlink(const char *);
int sem_named_wait(int); int sem_named_trywait(int); int sem_named_post(int); int sem_named_getvalue(int, int *);
int sysv_semget(int, int, int); int sysv_semop(int, struct sembuf *, unsigned); int sysv_semctl(int, int, int, int);
int sysv_sem_format(char *, int); int sysv_msgget(int, int); int sysv_msgsnd(int, long, const void *, int, int);
int sysv_msgrcv(int, long, void *, int, long *, int); int sysv_msgctl(int, int); int sysv_msg_format(char *, int);
int sysv_shmget(int, uint64_t, int); int sysv_shmctl(int, int); int sysv_shm_format(char *, int);

static int fake[4], task;
static jmp_buf blocked;
unsigned long g_claude_exec_ms;
void *task_self(void) { return &fake[task]; }
int task_current_id(void) { return task; }
void task_block(void) { longjmp(blocked, 1); }
void task_wake(void *woken) { (void)woken; }
void task_sleep_ms(uint64_t ms) { (void)ms; }
uint64_t timer_ms(void) { return 0; }
int app_current_pid(void) { return 10 + task; }
int app_sys_getpid(void) { return 10 + task; }
int app_killpg(int group, int signal) { fold_number(group); fold_number(signal); return 0; }
void app_note_unix_peer_ready(int end) { fold_number(end); }
void app_scm_drop_conn(int connection) { fold_number(connection); }
void tui_watch(const char *text, unsigned len) { (void)text; (void)len; }
uint64_t app_shm_open(const char *name, uint64_t size) { (void)name; (void)size; return 0; }
uint64_t shm_max_bytes(void) { return 64 * 4096; }
int shm_unlink(const char *name) { (void)name; return -1; }
void kprintf(const char *format, ...) { (void)format; }

static uint8_t data[8000], out[8000];
static int number(int limit) { return (int)rng_below(limit) - 1; }
static const char *name(void) { static const char *const names[] = { "", "/run/a", "/run/b", "/long/er/name" }; return names[rng_below(4)]; }
static int size(void) { return rng_below(4) ? rng_below(300) : rng_below(8000); }
static void result(long value) { fold_number(value); }
static void read_result(long len) { fold_number(len); if (len > 0) fold(out, (size_t)len); }

static void step(void) {
    task = 1 + rng_below(3);
    uint32_t kind = rng_below(40);
    int a = number(6), b = number(4), len = size(), which = rng_below(4), nb = rng_below(2);
    for (int i = 0; i < 16; i++) { uint32_t at = rng_below(sizeof data); data[at] = (uint8_t)rng_next(); }
    const char *path = name();
    switch (kind) {
    case 0: result(pipe_new()); break;
    case 1: pipe_open_end(a, nb); break;
    case 2: pipe_close_end(a, nb); break;
    case 3: case 4: result(pipe_write_ex(a, data, len, nb)); break;
    case 5: case 6: read_result(pipe_read(a, out, len)); break;
    case 7: result(nb ? pipe_splice(a, b, len) : pipe_tee(a, b, len)); break;
    case 8: { int s[4]; pipe_state(a, s, s + 1, s + 2, s + 3); fold(s, sizeof s); result(pipe_readable(a)); result(pipe_writable(a)); break; }
    case 9: result(nb ? fifo_make(path) : fifo_pipe(path)); break;
    case 10: result(unix_listen(path)); break;
    case 11: result(unix_connect(path)); break;
    case 12: result(nb ? unix_accept(b) : unix_accept_nb(b)); break;
    case 13: { int s[2] = { 0, 0 }; result(unix_socketpair(s, s + 1)); fold(s, sizeof s); break; }
    case 14: case 15: result(unix_send_ex(a, data, len, nb)); break;
    case 16: case 17: read_result(unix_recv(a, out, len)); break;
    case 18: result(which == 0 ? unix_ref(a) : unix_close(a)); break;
    case 19: result(unix_shutdown(a, which)); break;
    case 20: result(unix_readable(a)); result(unix_writable(a)); result(unix_nread(a)); result(unix_txroom(a)); result(unix_txqueued(a)); result(unix_peer_pid(a)); result(unix_pending(b)); break;
    case 21: if (which == 0) result(unix_unlisten(b)); break;
    case 22: { int ends[3] = { a, b, which }; result(unix_wait_any(ends, 3)); break; }
    case 23: result(pty_open()); break;
    case 24: case 25: for (int i = 0; i < 40; i++) { uint32_t at = rng_below(300); data[at] = "\3\4\b\25\177\nab"[rng_below(8)]; } result(pty_write(a, data, len)); break;
    case 26: read_result(pty_read(a, out, len)); break;
    case 27: { int command = number(7), value = rng_below(12); result(pty_ctl(a, command, value)); } break;
    case 28: if (which == 0) pty_disown(a); else if (which == 1) result(pty_ref(a)); else if (nb) result(pty_close(a)); else pty_release_pid(10 + task); break;
    case 29: result(pty_ready(a)); result(pty_writable(a)); result(pty_nread(a)); result(pty_pts_valid(b)); result((long)pty_lost_bytes()); break;
    case 30: if (nb) result(mbox_write(path, data, len)); else read_result(mbox_read(path, out, len)); result(mbox_ready(path)); break;
    case 31: if (nb) result(eventfd_write(path, "12345678", which)); else read_result(eventfd_read(path, out, len)); result(eventfd_ready(path)); break;
    case 32: if (nb) result(notify_signal(path, "87654321", which)); else read_result(notify_wait(path, out, len)); result(notify_ready(path)); break;
    case 33: if (which == 0) result(mqueue_unlink(path)); else if (which == 1) { long old = 0; result(mqueue_setattr(a, nb, &old)); result(old); } else { int most = number(20), longest = number(200); result(mqueue_open(path, most, longest)); } break;
    case 34: { unsigned priority = 0; long s[4] = { 0 }; if (nb) result(mqueue_send(a, data, len, which)); else read_result(mqueue_receive(a, out, len, &priority)); result(priority); result(mqueue_getattr(a, s, s + 1, s + 2, s + 3)); fold(s, sizeof s); break; }
    case 35: { int value = 0;
        if (which == 0) result(nb ? sem_named_open(path, 8 | (len & 128), a + 1) : sem_named_unlink(path));
        else if (which == 1) result(nb ? sem_named_post(a) : sem_named_close(a));
        else if (which == 2) result(sem_named_trywait(a));
        else result(sem_named_getvalue(a, &value));
        result(value); break; }
    case 36: { struct sembuf changes[2] = { { which, number(4), 0x800 }, { b, number(3), 0x800 } };
        if (which == 0) result(sysv_semget(a + 1, b + 3, nb ? 0x200 : 0));
        else if (which < 3) result(sysv_semop(a, changes, 1 + nb));
        else result(sysv_semctl(a, b, nb ? 12 : rng_below(5) * 4, len));
        break; }
    case 37: { long type = 0;
        if (which == 0) result(nb ? sysv_msgget(a + 1, 0x200) : (len < 20 ? sysv_msgctl(a, 0) : 0));
        else if (which == 1) result(sysv_msgsnd(a, 1 + b, data, len, 0x800));
        else read_result(sysv_msgrcv(a, b - 1, out, len, &type, 0x800));
        result(type);
        result(nb ? sysv_shmget(a + 1, len, which ? 0x200 : 0) : sysv_shmctl(a, which));
        break; }
    case 38: if (which == 0) result(nb ? inotify_new() : inotify_add(a, path, len)); else if (which == 1) result(inotify_rm(a, b)); else if (which == 2) inotify_feed("wdmrlx"[a + 1], "/run/a/file"); else if (nb) read_result(inotify_read(a, out, len)); else if (len % 3) inotify_ref(a); else inotify_free(a); result(inotify_ready(a)); result(inotify_nread(a)); break;
    default: { int s[2] = { 0 }; long at[2] = { 0 };
        if (which == 0) result(flock_op(path, 10 + task, (1 << (len % 4)) | (len & 4)));
        else if (which < 3) result(rlock_set(path, 10 + task, len % 3, a * 10, b * 10, nb));
        else if (len % 4 == 0) flock_release_pid(10 + task);
        else result(rlock_get(path, 10 + task, len % 2, a * 10, b * 10, s, s + 1, at, at + 1));
        fold(s, sizeof s); fold(at, sizeof at); break; }
    }
}

int main(void) {
    rng_seed(37);
    for (int round = 0; round < 40; round++) {
        for (int i = 0; i < 1000; i++) {
            if (setjmp(blocked)) result(-999); else step();
            mbox_forget_task(&fake[task]); mqueue_forget_task(&fake[task]); unix_forget_task(&fake[task]);
        }
        int (*const prints[])(char *, int) = { unix_format, mbox_format, eventfd_format, notify_format, flock_format, sysv_sem_format, sysv_msg_format, sysv_shm_format, mqueue_format };
        for (size_t i = 0; i < sizeof prints / sizeof *prints; i++) fold(out, prints[i]((char *)out, sizeof out));
        char title[32];
        snprintf(title, sizeof title, "round %d", round);
        record_fold(title);
    }
    return 0;
}
