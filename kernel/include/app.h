#pragma once
#include <stdint.h>

typedef struct app app_t;

void        processes_clean_up(void);
int         app_spawn_named_arg(const char *name, const char *arg);
int         app_spawn_linux_from_file(const char *path);
extern int  g_lx_keytrace, g_lx_out_log;
int         app_last_spawn_pid(void);
int         app_state_of(int pid);
void        app_dump_threads(int pid);
int         app_spawn_linux_from_file_arg(const char *path, const char *arg);
int         app_spawn_linux_from_file_argv(const char *path, const char *const *args, int n);
void        app_set_env(const char *variable);
int         app_run_linux_sync(const char *path, const char *const *args, int n, int timeout_ms);
struct siginfo;

struct termios;
int    app_scm_take_memfd_idx(int ep, void **base, unsigned long *size, int *idx);
unsigned long memory_files_grown(void);
void     memory_files_start(void);
void     memory_files_selftest(void);
int    app_memfd_obj_info(int idx, void **base, unsigned long *size, unsigned long *cap);
void   app_memfd_obj_ref(int idx);
void   app_memfd_obj_unref(int idx);
int  app_live_pids(int *out, int max);
int  app_thread_count(int pid);
int  app_biggest_pid(void);
void app_wait_summary(int pid);
void app_fault_kinds(uint64_t *maj, uint64_t *min, uint64_t *cow, uint64_t *spur, uint64_t *repairs);
void mappings_test_library_address(void);
int  app_memfd_mapper_at(int mfd, unsigned long off, uint64_t *out_va, uint64_t *out_phys);
int    app_scm_give_kernel_memfd(int ep, const char *name, const void *data, unsigned long len);
struct registers;
void     app_futex_dump(void);
#define APP_FD_EAGAIN (-11)
#define APP_FD_EPIPE  (-32)
#define APP_FD_EISDIR (-21)
extern int g_net_trace;
int  app_fd_obj(int fd);
void app_set_next_env(const char *e);
void app_set_next_cwd(const char *p);
#define APP_NREAD_ENOTTY (-1)
#define APP_NREAD_EINVAL (-2)
void descriptors_report(int pid, const char *why);
#define DESCRIPTOR_PATH_SIZE 256
#define app_fd_path(fd) descriptor_path((fd), (char[DESCRIPTOR_PATH_SIZE]){ 0 })
struct epoll_event;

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
