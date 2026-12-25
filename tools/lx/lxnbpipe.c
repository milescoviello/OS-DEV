/* An event loop wakes itself through a pipe and empties it until EAGAIN. When O_NONBLOCK gets lost, that last read
 * waits for ever. */
#define _GNU_SOURCE
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <signal.h>
#include <sys/wait.h>
#include <sys/socket.h>

static int fails;

static int timed(int (*fn)(int *), int *fds, int ms)
{
    pid_t k = fork();
    if (k == 0) _exit(fn(fds));
    if (k < 0) return -2;
    for (int i = 0; i < ms / 20; i++) {
        int st = 0;
        pid_t r = waitpid(k, &st, WNOHANG);
        if (r == k) return WIFEXITED(st) ? WEXITSTATUS(st) : -3;
        usleep(20000);
    }
    kill(k, SIGKILL);
    waitpid(k, 0, 0);
    return -1;}

static int kid_empty_read(int *fds)
{
    char c;
    ssize_t n = read(fds[0], &c, 1);
    if (n < 0 && errno == EAGAIN) return 0;
    if (n < 0) return 4 + (errno & 15);
    return 3;}

static int kid_full_write(int *fds)
{
    char buf[4096];
    memset(buf, 'x', sizeof buf);
    for (int i = 0; i < 4096; i++) {
        ssize_t n = write(fds[1], buf, sizeof buf);
        if (n < 0 && errno == EAGAIN) return 0;
        if (n < 0) return 4 + (errno & 15);
    }
    return 3;}

int main(void)
{
    int fds[2];
    if (pipe2(fds, O_NONBLOCK) != 0) { printf("LXNB: pipe2(O_NONBLOCK) FAILED errno=%d\n", errno); return 1; }
    printf("LXNB: pipe2(O_NONBLOCK) -> %d %d\n", fds[0], fds[1]);

    int rc = timed(kid_empty_read, fds, 3000);
    if (rc == 0) printf("LXNB: reading an EMPTY non-blocking pipe returns EAGAIN\n");
    else { printf("LXNB: an empty non-blocking read did not return EAGAIN (rc=%d%s)\n", rc, rc == -1 ? ": IT BLOCKED" : ""); fails++; }

    if (write(fds[1], "A", 1) != 1) { printf("LXNB: write of one byte FAILED errno=%d\n", errno); fails++; }
    else {
        char c = 0;
        ssize_t n = read(fds[0], &c, 1);
        if (n == 1 && c == 'A') printf("LXNB: a non-blocking read still delivers data that IS there\n");
        else { printf("LXNB: non-blocking read lost the byte (n=%ld c=%d)\n", (long)n, c); fails++; }
    }

    if (write(fds[1], "123", 3) != 3) { printf("LXNB: posting three wakeups FAILED errno=%d\n", errno); fails++; }
    else {
        int got = 0; char c;
        for (;;) {
            ssize_t n = read(fds[0], &c, 1);
            if (n == 1) { got++; continue; }
            if (n < 0 && errno == EAGAIN) break;
            printf("LXNB: the drain loop ended on n=%ld errno=%d\n", (long)n, errno); fails++; break;
        }
        if (got == 3) printf("LXNB: THE SELF-PIPE DRAIN LOOP TERMINATES (3 bytes, then EAGAIN)\n");
        else { printf("LXNB: the drain loop read %d bytes, wanted 3\n", got); fails++; }
    }

    rc = timed(kid_full_write, fds, 5000);
    if (rc == 0) printf("LXNB: writing a FULL non-blocking pipe returns EAGAIN\n");
    else { printf("LXNB: a full non-blocking write did not return EAGAIN (rc=%d%s)\n", rc, rc == -1 ? ": IT BLOCKED" : ""); fails++; }

    { char buf[4096]; while (read(fds[0], buf, sizeof buf) > 0) ; }
    close(fds[1]);
    { char c; ssize_t n = read(fds[0], &c, 1);
      if (n == 0) printf("LXNB: a closed writer still reads as EOF, not EAGAIN\n");
      else { printf("LXNB: EOF on a non-blocking pipe read as n=%ld errno=%d\n", (long)n, errno); fails++; } }
    close(fds[0]);

    int p2[2];
    if (pipe(p2) != 0) { printf("LXNB: pipe() FAILED errno=%d\n", errno); fails++; }
    else {
        int fl = fcntl(p2[0], F_GETFL, 0);
        if (fl < 0 || fcntl(p2[0], F_SETFL, fl | O_NONBLOCK) != 0) {
            printf("LXNB: fcntl(F_SETFL, O_NONBLOCK) FAILED errno=%d\n", errno); fails++;
        } else if (!(fcntl(p2[0], F_GETFL, 0) & O_NONBLOCK)) {
            printf("LXNB: F_GETFL does not read O_NONBLOCK back\n"); fails++;
        } else {
            int rc2 = timed(kid_empty_read, p2, 3000);
            if (rc2 == 0) printf("LXNB: fcntl(F_SETFL, O_NONBLOCK) makes an empty read EAGAIN too\n");
            else { printf("LXNB: the fcntl route did not take (rc=%d%s)\n", rc2, rc2 == -1 ? ": IT BLOCKED" : ""); fails++; }
        }
        close(p2[0]); close(p2[1]);
    }

    int sp[2];
    if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0, sp) != 0) {
        printf("LXNB: socketpair(SOCK_NONBLOCK|SOCK_CLOEXEC) FAILED errno=%d\n", errno); fails++;
    } else {
        int ok = 1;
        for (int i = 0; i < 2; i++) {
            int fl = fcntl(sp[i], F_GETFL, 0), fd_fl = fcntl(sp[i], F_GETFD, 0);
            if (fl < 0 || !(fl & O_NONBLOCK)) { printf("LXNB: socketpair end %d is not O_NONBLOCK (flags 0x%x)\n", i, fl); ok = 0; }
            if (fd_fl < 0 || !(fd_fl & FD_CLOEXEC)) { printf("LXNB: socketpair end %d is not FD_CLOEXEC (flags 0x%x)\n", i, fd_fl); ok = 0; }
        }
        int rc3 = timed(kid_empty_read, sp, 3000);
        if (rc3 != 0) { printf("LXNB: an empty non-blocking socketpair read did not return EAGAIN (rc=%d%s)\n", rc3, rc3 == -1 ? ": IT BLOCKED" : ""); ok = 0; }
        if (ok) printf("LXNB: socketpair(SOCK_NONBLOCK|SOCK_CLOEXEC) HONOURS BOTH FLAGS, and an empty read is EAGAIN\n");
        else fails++;
        close(sp[0]); close(sp[1]);
    }

    int closed[2], status = 0;
    if (pipe(closed) != 0) { printf("LXNB: pipe FAILED errno=%d\n", errno); return 1; }
    close(closed[0]);
    pid_t kid = fork();
    if (kid == 0) _exit(write(closed[1], "x", 1) == 1 ? 1 : 2);
    waitpid(kid, &status, 0);
    if (WIFSIGNALED(status) && WTERMSIG(status) == SIGPIPE)
        printf("LXNB: a write to a pipe without readers ends the program with SIGPIPE\n");
    else { printf("LXNB: a write to a pipe without readers ended with status %#x\n", status); fails++; }
    signal(SIGPIPE, SIG_IGN);
    if (write(closed[1], "x", 1) == -1 && errno == EPIPE) printf("LXNB: ...and is EPIPE when the signal is ignored\n");
    else { printf("LXNB: ...and is not EPIPE when the signal is ignored (errno=%d)\n", errno); fails++; }

    printf("LXNB: %d failure(s)\n", fails);
    return fails ? 1 : 0;
}
