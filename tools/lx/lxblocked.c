#include <poll.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

enum { WAYS = 8 };

static pthread_mutex_t locked = PTHREAD_MUTEX_INITIALIZER;
static int pipe_ends[2], socket_ends[2], event, watched;

static void *wait_forever(void *way) {
    char byte;
    uint64_t count;
    struct epoll_event ready;
    struct pollfd wanted = { .fd = pipe_ends[0], .events = POLLIN };
    switch ((intptr_t)way) {
    case 0: pthread_mutex_lock(&locked); break;
    case 1: return (void *)read(pipe_ends[0], &byte, 1);
    case 2: return (void *)recv(socket_ends[0], &byte, 1, 0);
    case 3: return (void *)read(event, &count, sizeof count);
    case 4: return (void *)(intptr_t)poll(&wanted, 1, -1);
    case 5: return (void *)(intptr_t)epoll_wait(watched, &ready, 1, -1);
    case 6: return (void *)(intptr_t)waitpid(-1, 0, 0);
    default: pause();
    }
    return 0;
}

int main(void) {
    event = eventfd(0, 0);
    watched = epoll_create1(0);
    struct epoll_event wanted = { .events = EPOLLIN };
    if (pipe(pipe_ends) != 0 || socketpair(AF_UNIX, SOCK_STREAM, 0, socket_ends) != 0) return 1;
    if (epoll_ctl(watched, EPOLL_CTL_ADD, event, &wanted) != 0) return 2;
    if (fork() == 0) {
        char byte;
        close(pipe_ends[1]);
        _exit((int)read(pipe_ends[0], &byte, 1));
    }
    pthread_mutex_lock(&locked);
    for (intptr_t way = 0; way < WAYS; way++) {
        pthread_t thread;
        if (pthread_create(&thread, 0, wait_forever, (void *)way) != 0) return 3;
    }
    usleep(50000);
    exit(0);
}
