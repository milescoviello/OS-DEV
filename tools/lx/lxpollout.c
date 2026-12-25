#define _GNU_SOURCE
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <netinet/in.h>

static int fails;
static void ck(int ok, const char *what)
{
    if (!ok) { fails++; printf("LXPOLLOUT: FAIL -- %s\n", what); }
    else       printf("LXPOLLOUT: ok   -- %s\n", what);
    fflush(stdout);
}

static int writable(int fd)
{
    struct pollfd p = { .fd = fd, .events = POLLOUT, .revents = 0 };
    int r = poll(&p, 1, 0);
    return r > 0 && (p.revents & POLLOUT);
}

static int error_of(int fd)
{
    int error = -1;
    socklen_t len = sizeof error;
    getsockopt(fd, SOL_SOCKET, SO_ERROR, &error, &len);
    return error;
}

static int epoll_events(int list, int ms)
{
    struct epoll_event event = { 0 };
    return epoll_wait(list, &event, 1, ms) == 1 ? (int)event.events : 0;
}

static void connect_without_waiting(void)
{
    struct sockaddr_in to = { .sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    socklen_t len = sizeof to;
    int server = socket(AF_INET, SOCK_STREAM, 0);
    int client = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    int list = epoll_create1(0);
    struct epoll_event event = { .events = EPOLLIN | EPOLLOUT | EPOLLET };
    char room[8];

    bind(server, (struct sockaddr *)&to, sizeof to);
    listen(server, 1);
    getsockname(server, (struct sockaddr *)&to, &len);
    ck(connect(client, (struct sockaddr *)&to, sizeof to) < 0 && errno == EINPROGRESS, "a connection starts in the background");
    epoll_ctl(list, EPOLL_CTL_ADD, client, &event);
    struct pollfd request = { .fd = server, .events = POLLIN };
    ck(poll(&request, 1, 5000) == 1, "the server sees the request");
    int other = accept(server, NULL, NULL);
    ck(epoll_events(list, 5000) & EPOLLOUT, "epoll reports the connection");
    ck(error_of(client) == 0, "it has no error");
    ck(connect(client, (struct sockaddr *)&to, sizeof to) == 0 || errno == EISCONN, "a second connect finds it made");
    ck(write(client, "a", 1) == 1 && read(other, room, sizeof room) == 1, "it carries data");
    ck(write(other, "b", 1) == 1 && epoll_events(list, 5000) & EPOLLIN, "epoll reports the first data on a socket that stays writable");
    close(other); close(client); close(server);

    int refused = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    int result = connect(refused, (struct sockaddr *)&to, sizeof to);
    int error = errno;
    if (result < 0 && error == EINPROGRESS) {
        struct pollfd end = { .fd = refused, .events = POLLOUT };
        poll(&end, 1, 1000);
        error = error_of(refused);
    }
    ck(result < 0 && error == ECONNREFUSED, "a free port refuses");
    ck(error_of(refused) == 0, "the error is reported once");
    close(refused); close(list);
}

int main(void)
{
    int sv[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("LXPOLLOUT: socketpair failed: %s\n", strerror(errno));
        return 1;
    }
    fcntl(sv[0], F_SETFL, O_NONBLOCK);
    fcntl(sv[1], F_SETFL, O_NONBLOCK);

    ck(writable(sv[0]), "an empty socket polls writable");

    static char blob[4096];
    memset(blob, 'x', sizeof blob);
    long total = 0;
    int refused = 0;
    for (int i = 0; i < 100000; i++) {
        ssize_t n = write(sv[0], blob, sizeof blob);
        if (n > 0) { total += n; continue; }
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) { refused = 1; break; }
        printf("LXPOLLOUT: write failed with %s after %ld bytes\n", strerror(errno), total);
        return 1;
    }
    printf("LXPOLLOUT: the socket took %ld byte(s) before it said EAGAIN\n", total);
    fflush(stdout);
    ck(refused, "a non-blocking write on a full socket returns EAGAIN");

    ck(!writable(sv[0]), "a FULL socket does NOT poll writable");

    /* Linux wants a good part of the room free, not one byte, so the peer takes everything. */
    char sink[8192];
    long drained = 0;
    for (;;) {
        ssize_t n = read(sv[1], sink, sizeof sink);
        if (n <= 0) break;
        drained += n;
    }
    printf("LXPOLLOUT: drained %ld byte(s) from the peer\n", drained);
    fflush(stdout);
    ck(drained > 0, "the peer could read what was queued");
    ck(writable(sv[0]), "after the peer drained it, the socket polls writable again");

    int sv2[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv2) == 0) {
        fcntl(sv2[0], F_SETFL, O_NONBLOCK);
        for (int i = 0; i < 100000; i++) {
            ssize_t n = write(sv2[0], blob, sizeof blob);
            if (n < 0) break;
        }
        close(sv2[1]);
        ck(writable(sv2[0]), "a full socket whose peer is CLOSED polls writable (the send errors, it does not block)");
        close(sv2[0]);
    }

    connect_without_waiting();

    close(sv[0]); close(sv[1]);
    printf("LXPOLLOUT: %d failure(s)\n", fails);
    fflush(stdout);
    return fails ? 1 : 0;
}
