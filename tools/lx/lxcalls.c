#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define DIRECTORY "/tmp/lxcalls"
#define FILE_NAME DIRECTORY "/file"
#define MISSING_PROCESS 999999

static int failures;
static volatile sig_atomic_t handled, alarms;

static void check(int is_right, const char *what)
{
    if (!is_right)
        failures++;
    printf("LXCALLS: %s %s\n", is_right ? "ok  " : "FAIL", what);
    fflush(stdout);
}

static void handle(int signal)
{
    handled = signal;
    alarms += signal == SIGALRM;
}

static int took_ms(struct timespec since)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (now.tv_sec - since.tv_sec) * 1000 + (now.tv_nsec - since.tv_nsec) / 1000000;
}

static void links(void)
{
    char target[32] = { 0 };
    int directory = open(DIRECTORY, O_RDONLY | O_DIRECTORY);
    symlink("target", DIRECTORY "/link");
    check(readlinkat(directory, "link", target, sizeof target) == 6 && !strcmp(target, "target"),
          "readlinkat looks in the directory that it gets");
    close(directory);
}

static void vectors(void)
{
    char room[9] = { 0 };
    int file = open(FILE_NAME, O_RDWR | O_CREAT | O_TRUNC, 0600);
    struct iovec parts[2] = { { "XY", 2 }, { "Z", 1 } };
    check(write(file, "01234567", 8) == 8 && pwritev(file, parts, 2, 2) == 3, "pwritev writes");
    check(pread(file, room, 8, 0) == 8 && !strcmp(room, "01XYZ567"), "pwritev writes at its offset");
    check(lseek(file, 0, SEEK_CUR) == 8, "pwritev leaves the position");
    close(file);
}

static void flags(void)
{
    int ends[2], reader = open(FILE_NAME, O_RDONLY), writer = open(FILE_NAME, O_WRONLY | O_APPEND);
    check(pipe(ends) == 0, "a pipe opens");
    check((fcntl(reader, F_GETFL) & O_ACCMODE) == O_RDONLY, "F_GETFL of a file to read");
    check((fcntl(writer, F_GETFL) & (O_ACCMODE | O_APPEND)) == (O_WRONLY | O_APPEND), "F_GETFL of a file to append to");
    check((fcntl(ends[0], F_GETFL) & O_ACCMODE) == O_RDONLY && (fcntl(ends[1], F_GETFL) & O_ACCMODE) == O_WRONLY,
          "F_GETFL of both ends of a pipe");
    close(ends[0]);
    check(fcntl(ends[0], F_GETFL) == -1 && errno == EBADF, "F_GETFL of a closed descriptor");
    close(ends[1]);
    close(reader);
    close(writer);
}

static void socket_flags(void)
{
    char room[4];
    int ends[2];
    socketpair(AF_UNIX, SOCK_STREAM, 0, ends);
    check(recv(ends[0], room, sizeof room, MSG_DONTWAIT) == -1 && errno == EAGAIN, "MSG_DONTWAIT does not wait");
    close(ends[0]);
    close(ends[1]);
}

static void missing_processes(void)
{
    check(kill(getpid(), 0) == 0 && syscall(SYS_tgkill, getpid(), gettid(), 0) == 0, "signal 0 finds this process");
    check(kill(MISSING_PROCESS, 0) == -1 && errno == ESRCH, "kill finds no missing process");
    check(syscall(SYS_tkill, MISSING_PROCESS, 0) == -1 && errno == ESRCH, "tkill finds no missing thread");
    check(syscall(SYS_tkill, MISSING_PROCESS, SIGUSR1) == -1 && errno == ESRCH && !handled,
          "a signal to a missing thread reaches nobody");
}

static void send_later(int signal)
{
    if (fork() == 0) {
        usleep(100000);
        _exit(kill(getppid(), signal));
    }
}

static void waits(void)
{
    int ends[2], list = epoll_create1(0);
    struct epoll_event event = { .events = EPOLLIN };
    struct timespec start, long_time = { 5, 0 }, no_time = { 0, 0 };
    sigset_t none, usual, before;
    pipe(ends);
    epoll_ctl(list, EPOLL_CTL_ADD, ends[0], &event);
    struct pollfd entry = { .fd = ends[0], .events = POLLIN };

    clock_gettime(CLOCK_MONOTONIC, &start);
    send_later(SIGUSR2);
    check(poll(&entry, 1, 5000) == -1 && errno == EINTR && handled == SIGUSR2 && took_ms(start) < 2000,
          "a signal ends poll");
    while (wait(NULL) > 0) {}
    handled = 0;
    send_later(SIGUSR2);
    check(epoll_wait(list, &event, 1, 5000) == -1 && errno == EINTR && handled == SIGUSR2, "a signal ends epoll_wait");
    while (wait(NULL) > 0) {}

    handled = 0;
    sigemptyset(&none);
    sigemptyset(&usual);
    sigaddset(&usual, SIGUSR1);
    sigprocmask(SIG_BLOCK, &usual, NULL);
    raise(SIGUSR1);
    check(poll(&entry, 1, 50) == 0 && !handled, "a blocked signal does not end poll");
    check(ppoll(&entry, 1, &long_time, &none) == -1 && errno == EINTR && handled == SIGUSR1,
          "ppoll lets a signal in with its mask");
    sigprocmask(SIG_BLOCK, NULL, &before);
    check(sigismember(&before, SIGUSR1) == 1, "the mask is back after ppoll");
    handled = 0;
    raise(SIGUSR1);
    check(epoll_pwait(list, &event, 1, 5000, &none) == -1 && errno == EINTR && handled == SIGUSR1,
          "epoll_pwait lets a signal in with its mask");
    sigprocmask(SIG_BLOCK, NULL, &before);
    check(sigismember(&before, SIGUSR1) == 1, "the mask is back after epoll_pwait");
    check(ppoll(&entry, 1, &no_time, &none) == 0, "ppoll still ends by its time");
    sigprocmask(SIG_BLOCK, NULL, &before);
    check(sigismember(&before, SIGUSR1) == 1, "the mask is back after a ppoll without a signal");
    sigprocmask(SIG_UNBLOCK, &usual, NULL);
}

static void protected_pages(void)
{
    enum { PAGE = 4096 };
    int file = open(FILE_NAME, O_RDWR | O_CREAT | O_TRUNC, 0600), ends[2], status = -1;
    char *page = mmap(NULL, 2 * PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    write(file, "new", 3);
    strcpy(page, "old");
    pipe(ends);
    pid_t child = fork();
    if (child == 0) {
        char go;
        read(ends[0], &go, 1);
        _exit(strcmp(page, "old") != 0);
    }
    check(pread(file, page, 3, 0) == 3 && !strcmp(page, "new"), "a call writes to a page that a child shares");
    write(ends[1], "g", 1);
    check(waitpid(child, &status, 0) == child && status == 0, "the child keeps its own copy");

    mprotect(page, PAGE, PROT_READ);
    check(pread(file, page, 3, 0) == -1 && errno == EFAULT, "a call does not write to a read-only page");
    check(pread(file, page + PAGE - 1, 3, 0) == -1 && errno == EFAULT, "nor to a range that starts in one");
    check(!strcmp(page, "new") && page[PAGE] == 0, "both pages are as before");
    close(ends[0]);
    close(ends[1]);
    close(file);
    munmap(page, 2 * PAGE);
}

static void alarm_clocks(void)
{
    struct timespec start, wanted = { 5, 0 }, rest = { 0, 0 };
    struct itimerval every = { { 0, 100000 }, { 0, 200000 } }, now, off = { { 0, 0 }, { 0, 0 } };

    clock_gettime(CLOCK_MONOTONIC, &start);
    alarms = 0;
    check(alarm(9) == 0 && alarm(1) == 9, "alarm says what was left");
    check(nanosleep(&wanted, &rest) == -1 && errno == EINTR && alarms == 1, "the alarm ends a sleep");
    check(took_ms(start) >= 900 && took_ms(start) < 3000 && rest.tv_sec >= 2 && rest.tv_sec <= 4,
          "after one second, and the sleep says what was left");
    alarms = 0;
    clock_gettime(CLOCK_MONOTONIC, &start);
    check(setitimer(ITIMER_REAL, &every, NULL) == 0 && getitimer(ITIMER_REAL, &now) == 0, "an interval timer starts");
    check(now.it_interval.tv_usec == 100000 && now.it_value.tv_sec == 0 && now.it_value.tv_usec > 0
              && now.it_value.tv_usec <= 210000, "getitimer reads it");
    while (alarms < 4 && took_ms(start) < 5000)
        pause();
    check(alarms == 4 && took_ms(start) >= 450, "it comes back every 100 ms");
    setitimer(ITIMER_REAL, &off, NULL);
    getitimer(ITIMER_REAL, &now);
    check(now.it_value.tv_sec == 0 && now.it_value.tv_usec == 0, "it stops");
}

static void fixed_places(void)
{
    enum { PAGE = 4096 };
    int file = syscall(SYS_memfd_create, "fixed", 0);
    ftruncate(file, 2 * PAGE);
    pwrite(file, "second", 7, PAGE);
    char *area = mmap(NULL, 4 * PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    strcpy(area, "before");
    strcpy(area + 3 * PAGE, "after");
    char *wanted = area + PAGE;
    check(mmap(wanted, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_FIXED, file, PAGE) == wanted
              && !strcmp(wanted, "second"), "a memory file goes to a fixed address");
    strcpy(wanted, "changed");
    char room[8] = { 0 };
    check(pread(file, room, 8, PAGE) == 8 && !strcmp(room, "changed"), "and shares its memory there");
    check(!strcmp(area, "before") && !strcmp(area + 3 * PAGE, "after"), "the pages around it stay");
    check(mmap(wanted, PAGE, PROT_READ, MAP_SHARED | MAP_FIXED_NOREPLACE, file, 0) == MAP_FAILED && errno == EEXIST
              && !strcmp(wanted, "changed"), "MAP_FIXED_NOREPLACE keeps what is there");
    munmap(wanted, PAGE);
    check(mmap(wanted, PAGE, PROT_READ, MAP_SHARED | MAP_FIXED_NOREPLACE, file, 0) == wanted,
          "and takes the place when it is free");
    munmap(area, 4 * PAGE);
    close(file);
}

static void long_paths(void)
{
    enum { DEPTH = 14, NAME = 210 };
    static char path[4096], other[4096], room[4096], place[4200];
    struct stat status;
    size_t len = sprintf(path, DIRECTORY "/deep");
    int made = mkdir(path, 0700) == 0;
    for (int level = 0; level < DEPTH; level++) {
        path[len++] = '/';
        memset(path + len, 'a' + level, NAME);
        path[len += NAME] = 0;
        made &= mkdir(path, 0700) == 0;
    }
    check(made && len > 2900, "directories go down to a path of 3,000 bytes");
    sprintf(other, "%s/new", path);
    strcat(path, "/old");
    int file = open(path, O_RDWR | O_CREAT, 0600);
    check(write(file, "deep", 4) == 4 && stat(path, &status) == 0 && status.st_size == 4, "a file is made and found");
    check(rename(path, other) == 0 && access(path, F_OK) == -1 && access(other, F_OK) == 0, "it is renamed");
    path[len] = 0;
    DIR *directory = opendir(path);
    int count = 0, is_there = 0;
    for (struct dirent *entry; directory && (entry = readdir(directory));) {
        count += entry->d_name[0] != '.';
        is_there |= !strcmp(entry->d_name, "new");
    }
    if (directory)
        closedir(directory);
    check(is_there && count == 1, "it is listed");
    check(chdir(path) == 0 && getcwd(place, sizeof place) && !strcmp(place, path), "the directory can be entered");
    check(open("new", O_RDONLY) >= 0, "and files are found from there");
    check(symlink(other, "link") == 0 && readlink("link", room, sizeof room) == (ssize_t)strlen(other), "a link leads there");
    chdir("/");
    memset(room, 'x', sizeof room - 1);
    room[0] = '/';
    check(open(room, O_RDONLY) == -1 && errno == ENAMETOOLONG, "a name that is too long is refused");
    unlink(other);
    strcpy(other, path);
    strcat(other, "/link");
    unlink(other);
    int gone = 1;
    for (; len > sizeof DIRECTORY + 4; path[len = strrchr(path, '/') - path] = 0)
        gone &= rmdir(path) == 0;
    check(gone && rmdir(path) == 0, "all of it can be removed");
    close(file);
}

static char *contested;
static volatile int is_contested;

static void *contend(void *unused)
{
    int protection = PROT_READ | PROT_WRITE;
    while (is_contested) {
        munmap(contested, 8192);
        mmap(contested, 8192, protection, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
        mprotect(contested, 8192, PROT_READ);
        mprotect(contested, 8192, protection);
    }
    return unused;
}

static void contested_memory(void)
{
    pthread_t other;
    int ends[2], file = open(FILE_NAME, O_CREAT | O_RDWR, 0644), is_right = 1;
    long moved = 0, refused = 0;
    contested = mmap(NULL, 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    is_contested = 1;
    is_right &= ftruncate(file, 8192) == 0 && pipe2(ends, O_NONBLOCK) == 0;
    is_right &= pthread_create(&other, NULL, contend, NULL) == 0;
    for (time_t end = time(NULL) + 3; time(NULL) < end;) {
        struct pollfd *wanted = (struct pollfd *)contested;
        close(open(contested, O_RDONLY));
        ssize_t results[] = {
            pread(file, contested, 8192, 0),
            pwrite(file, contested, 8192, 0),
            write(ends[1], contested, 4096),
            read(ends[0], contested, 4096),
            poll(wanted, 8, 0),
            syscall(SYS_getrandom, contested, 256, 0),
        };
        for (size_t at = 0; at < sizeof results / sizeof *results; at++) {
            moved += results[at] > 0;
            refused += results[at] < 0;
        }
    }
    is_contested = 0;
    pthread_join(other, NULL);
    check(is_right && moved > 100 && refused > 0, "calls go on or answer EFAULT while a thread takes their memory away");
    printf("LXCALLS: %ld calls moved bytes and %ld were refused\n", moved, refused);
}

static void pass(int end, const char *text, size_t len, int with_file)
{
    char control[CMSG_SPACE(sizeof(int))] = { 0 };
    struct iovec part = { (void *)text, len };
    struct msghdr message = { .msg_iov = &part, .msg_iovlen = 1 };
    if (with_file) {
        message.msg_control = control;
        message.msg_controllen = sizeof control;
        *CMSG_FIRSTHDR(&message) = (struct cmsghdr){ CMSG_LEN(sizeof(int)), SOL_SOCKET, SCM_RIGHTS };
        memcpy(CMSG_DATA(CMSG_FIRSTHDR(&message)), &end, sizeof end);
    }
    while (len > 0 && sendmsg(end, &message, 0) < 0 && errno == EAGAIN)
        usleep(100);
}

static ssize_t take(int end, char *text, size_t room, int *files)
{
    int numbers[16];
    char control[CMSG_SPACE(sizeof numbers)];
    struct iovec part = { text, room };
    struct msghdr message = { .msg_iov = &part, .msg_iovlen = 1, .msg_control = control, .msg_controllen = sizeof control };
    ssize_t len = recvmsg(end, &message, 0);
    struct cmsghdr *header = len > 0 ? CMSG_FIRSTHDR(&message) : NULL;
    *files = header ? (header->cmsg_len - CMSG_LEN(0)) / sizeof(int) : 0;
    if (header)
        memcpy(numbers, CMSG_DATA(header), *files * sizeof(int));
    for (int at = 0; at < *files; at++)
        close(numbers[at]);
    return len;
}

#define MESSAGES 3000

static void *pass_many(void *end)
{
    char text[200];
    for (int at = 0; at < MESSAGES; at++) {
        memset(text, '.', sizeof text);
        text[0] = at % 3 ? '.' : 'F';
        pass(*(int *)end, text, 1 + at % sizeof text, at % 3 == 0);
    }
    shutdown(*(int *)end, SHUT_WR);
    return NULL;
}

static void passed_files(void)
{
    int ends[2], files;
    char text[4096];
    pthread_t sender;
    socketpair(AF_UNIX, SOCK_STREAM, 0, ends);
    pass(ends[0], "ab", 2, 0);
    pass(ends[0], "cd", 2, 1);
    pass(ends[0], "ef", 2, 0);
    ssize_t len = take(ends[1], text, sizeof text, &files);
    check(len == 4 && files == 1, "a read ends after the message that brings a file");
    len = take(ends[1], text, sizeof text, &files);
    check(len == 2 && files == 0, "and the next one goes on behind it");
    pass(ends[0], "g", 1, 1);
    len = read(ends[1], text, sizeof text);
    pass(ends[0], "h", 1, 0);
    check(len == 1 && take(ends[1], text, sizeof text, &files) == 1 && files == 0, "a plain read drops the file");
    int is_right = 1, all = 0;
    pthread_create(&sender, NULL, pass_many, &ends[0]);
    while ((len = take(ends[1], text, sizeof text, &files)) > 0) {
        int wanted = 0;
        for (ssize_t at = 0; at < len; at++)
            wanted += text[at] == 'F';
        is_right &= wanted == files;
        all += files;
    }
    pthread_join(sender, NULL);
    check(is_right && all == MESSAGES / 3, "each file comes with its own message while another thread sends");
    close(ends[0]);
    close(ends[1]);
}

static long read_all(const char *name, char *text, size_t room)
{
    int file = open(name, O_RDONLY);
    long len = file < 0 ? -1 : read(file, text, room - 1);
    text[len > 0 ? len : 0] = 0;
    close(file);
    return len;
}

static void special_files(char **arguments)
{
    char text[8192], number[32];
    long len = read_all("/proc/self/cmdline", text, sizeof text);
    check(len > 0 && strcmp(text, arguments[0]) == 0 && text[len - 1] == 0, "cmdline has the arguments and zeros between them");
    len = read_all("/proc/self/environ", text, sizeof text);
    check(len > 0 && environ[0] && strcmp(text, environ[0]) == 0, "environ starts with the first variable");
    DIR *tasks = opendir("/proc/self/task");
    int is_there = 0;
    snprintf(number, sizeof number, "%d", (int)syscall(SYS_gettid));
    for (struct dirent *entry; tasks && (entry = readdir(tasks));)
        is_there |= strcmp(entry->d_name, number) == 0;
    check(is_there, "the own thread is in /proc/self/task");
    len = read_all("/proc/sys/kernel/random/boot_id", text, sizeof text);
    read_all("/proc/sys/kernel/random/boot_id", text + 100, 100);
    check(len == 37 && text[14] == '4' && strcmp(text, text + 100) == 0, "boot_id is a UUID that stays the same");
    check(read_all("/proc/net/tcp", text, sizeof text) > 0 && strstr(text, "local_address"), "/proc/net/tcp has its headline");
    check(read_all("/proc/net/dev", text, sizeof text) > 0 && strstr(text, "|bytes"), "/proc/net/dev has its headline");
    int copy = dup(1), other = open("/proc/self/exe", O_RDONLY), same = open("/proc/self/exe", O_RDONLY);
    check(syscall(SYS_kcmp, getpid(), getpid(), 0, 1, copy) == 0, "kcmp: a copy of a descriptor is the same file");
    check(syscall(SYS_kcmp, getpid(), getpid(), 0, other, same) > 0, "kcmp: two openings of a file are not");
    int terminal = open("/dev/tty", O_RDONLY | O_NONBLOCK);
    check(terminal < 0 || (read(terminal, text, 1) < 0 && errno == EAGAIN), "a terminal without a key does not wait");
}

int main(int count, char **arguments)
{
    struct sigaction action = { .sa_handler = handle };
    sigaction(SIGUSR2, &action, NULL);
    sigaction(SIGALRM, &action, NULL);
    sigaction(SIGUSR1, &action, NULL);
    mkdir(DIRECTORY, 0700);
    links();
    vectors();
    flags();
    socket_flags();
    missing_processes();
    waits();
    protected_pages();
    alarm_clocks();
    fixed_places();
    long_paths();
    contested_memory();
    passed_files();
    if (count > 0)
        special_files(arguments);
    unlink(FILE_NAME);
    unlink(DIRECTORY "/link");
    rmdir(DIRECTORY);
    printf("LXCALLS: %d failure(s)\n", failures);
    return failures != 0;
}
