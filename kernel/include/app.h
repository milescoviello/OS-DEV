#pragma once
#include <stdint.h>

typedef struct app app_t;

int         app_spawn_named(const char *name);
int         app_spawn_named_arg(const char *name, const char *arg);
int         app_spawn_linux_from_file(const char *path);
extern int  g_lx_keytrace, g_lx_out_log;
int         app_last_spawn_pid(void);
int         app_state_of(int pid);
void        app_dump_threads(int pid);
void        app_count_lx_syscall(unsigned long nr);
struct registers;
void        app_stall_watchdog(void);
app_t      *app_out_to_of(app_t *a);
int         app_pid_of(app_t *a);
int         app_console_size(int *cols, int *rows);
int         app_spawn_linux_from_file_arg(const char *path, const char *arg);
int         app_spawn_linux_from_file_argv(const char *path, const char *const *args, int n);
void        app_set_env(const char *variable);
int         app_run_linux_sync(const char *path, const char *const *args, int n, int timeout_ms);
struct registers;
long        app_execve_linux(struct registers *r, const char *path, const char *const *argv, const char *const *envp);
app_t      *app_take_pending(void);
int         app_take_browse(char *out, int max);
const char *app_title(app_t *a);
struct siginfo;
long app_waitid(int idtype, int id, struct siginfo *si, int options);
int         app_vma_info(app_t *a, int i, uint64_t *start, uint64_t *len, int *prot);
int    app_alive(app_t *a);
int    app_shows_caret(app_t *a);
int    app_reap(app_t *a);
int    app_slot_max(void);
app_t *app_exited_slot(int i);
void   app_request_kill(app_t *a);
int    app_dirty_clear(app_t *a);
void   app_render(app_t *a, int px, int py, int focused);
void   app_key(app_t *a, char c);

void   app_sel_begin(app_t *a, int row, int col);
void   app_sel_extend(app_t *a, int row, int col);
void   app_sel_commit(app_t *a);
void   app_sel_clear(app_t *a);
void   app_sel_word(app_t *a, int row, int col);
void   app_scroll_frac(app_t *a, int num, int den);
void   app_paste(app_t *a);
int    app_cols(void);
int    app_rows(void);
int    app_grid_cols(app_t *a);
int    app_grid_rows(app_t *a);
void   app_set_grid(app_t *a, int cols, int rows);

struct termios;
int    app_scm_take_memfd_idx(int ep, void **base, unsigned long *size, int *idx);
unsigned long memory_files_grown(void);
void     memory_files_start(void);
void     memory_files_selftest(void);
int    app_memfd_obj_info(int idx, void **base, unsigned long *size, unsigned long *cap);
void   app_memfd_obj_ref(int idx);
void   app_memfd_obj_unref(int idx);
int  app_sock_getopt(int fd, int level, int opt, void *out, int max);
int  app_sock_setopt(int fd, int level, int opt, const void *in, int len);
int  app_live_pids(int *out, int max);
int  app_thread_count(int pid);
int  app_biggest_pid(void);
void app_wait_summary(int pid);
void app_fault_kinds(uint64_t *maj, uint64_t *min, uint64_t *cow, uint64_t *spur, uint64_t *repairs);
void mappings_test_library_address(void);
int  app_memfd_mapper_at(int mfd, unsigned long off, uint64_t *out_va, uint64_t *out_phys);
int    app_scm_give_kernel_memfd(int ep, const char *name, const void *data, unsigned long len);
int    app_unix_bind(int fd, const char *path);
int    app_unix_connect(int fd, const char *path);
int    app_unix_socketpair(int *out);
int    app_sock_localaddr(int fd, unsigned char ip[4], unsigned short *port);
int    app_sock_peeraddr(int fd, unsigned char ip[4], unsigned short *port);
long   app_sendto(int fd, const unsigned char ip[4], int port, const void *buf, int len);
long   app_recvfrom(int fd, void *buf, int max, unsigned char srcip[4], unsigned short *srcport);
int    app_connect(int fd, const unsigned char ip[4], int port);
int    app_getsockopt(int fd, int level, int optname, int *val);
int    app_getsockname(int fd, unsigned char out[6]);
int    app_getpeername(int fd, unsigned char out[6]);
uint64_t app_mmap_file_at(const char *path, uint64_t addr, uint64_t len, uint64_t off, int shared);
struct registers;
int      app_shm_unlink(const char *name);
struct registers;
long     app_fork(struct registers *r);
long     app_clone_linux(struct registers *r, unsigned long flags, uint64_t stack,
                         uint64_t ptid, uint64_t ctid, uint64_t tls);
void     app_futex_dump(void);
long     app_fork_at(struct registers *r, uint64_t child_rsp);
long     app_vfork_at(struct registers *r, uint64_t child_rsp);
void app_sigaction_full(int signo, uint64_t handler, uint64_t restorer, uint32_t flags, uint64_t samask);
uint64_t app_sig_handler_of(int signo);
uint32_t app_sig_flags_of(int signo);
uint64_t app_sig_restorer_of(void);
uint64_t app_sig_mask_of(int signo);
void app_sigreturn(struct registers *r);
int  app_raise_signal_to(int pid, int signo);
int  app_raise_signal_to_thread(int pid, int tid, int signo);
uint64_t app_sigprocmask(int how, uint64_t set);
long     app_sigsuspend(struct registers *r, uint64_t mask);
long     app_pause(struct registers *r);
#define APP_FD_EAGAIN (-11)
#define APP_FD_EPIPE  (-32)
#define APP_FD_EISDIR (-21)
int  app_termios_get(uint32_t *ifl, uint32_t *ofl, uint32_t *cfl, uint32_t *lfl, uint8_t *cc);
int  app_termios_set(uint32_t ifl, uint32_t ofl, uint32_t cfl, uint32_t lfl, const uint8_t *cc);
void app_net_stall_watch(void);
extern int g_net_trace;
int  app_fd_obj(int fd);
void app_set_next_env(const char *e);
void app_set_next_cwd(const char *p);
#define APP_NREAD_ENOTTY (-1)
#define APP_NREAD_EINVAL (-2)
long app_console_nread(void);
void descriptors_report(int pid, const char *why);
void descriptors_report_one(int fd);
#define DESCRIPTOR_PATH_SIZE 256
#define app_fd_path(fd) descriptor_path((fd), (char[DESCRIPTOR_PATH_SIZE]){ 0 })
struct epoll_event;
long app_pts_number(int fd);
int  app_mkfifo(const char *path);
int  app_fifo_open(const char *path, int write);
int    app_gfx_get(app_t *a, uint32_t **buf, int *w, int *h);
int    app_caret_hidden(app_t *a);
int    app_get_rawkb(app_t *a);
void   app_key_raw(app_t *a, unsigned short ev);
void   app_set_mouse(app_t *a, int x, int y, int btn);
void   app_add_mouse_rel(app_t *a, int dx, int dy);
long   app_waitpid(int pid, int *status);

#define PL_STDIO (1u<<0)
#define PL_RPATH (1u<<1)
#define PL_WPATH (1u<<2)
#define PL_INET  (1u<<3)
#define PL_GFX   (1u<<4)
#define PL_PROC  (1u<<5)
#define PL_VM    (1u<<6)
#define PL_POWER (1u<<7)
#define PL_THREAD (1u<<8)


#define UV_R (1u<<0)
#define UV_W (1u<<1)
