#define _GNU_SOURCE
#include <arpa/inet.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define BLOCK (64 << 10)
static char block[BLOCK];

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void report(const char *name, double value, const char *unit) {
    printf("BENCH %s %.3f %s\n", name, value, unit);
    fflush(stdout);
}

static double mib_per_s(long bytes, double start) { return bytes / 1048576.0 / (now() - start); }

static void die(const char *what) { perror(what); exit(1); }

static void system_calls(void) {
    enum { TIMES = 1000000 };
    double start = now();
    for (int i = 0; i < TIMES; i++) syscall(SYS_getppid);
    report("system_call", (now() - start) / TIMES * 1e9, "ns");
}

static void switches(void) {
    enum { TIMES = 20000 };
    int there[2], back[2];
    char byte = 0;
    if (pipe(there) || pipe(back)) die("pipe");
    if (fork() == 0) {
        for (int i = 0; i < TIMES; i++)
            if (read(there[0], &byte, 1) != 1 || write(back[1], &byte, 1) != 1) _exit(1);
        _exit(0);
    }
    double start = now();
    for (int i = 0; i < TIMES; i++)
        if (write(there[1], &byte, 1) != 1 || read(back[0], &byte, 1) != 1) die("ping");
    report("pipe_round_trip", (now() - start) / TIMES * 1e6, "us");
    wait(NULL);
}

static void pipe_throughput(void) {
    long size = 256l << 20;
    int ends[2];
    if (pipe(ends)) die("pipe");
    if (fork() == 0) {
        close(ends[0]);
        for (long done = 0; done < size; done += BLOCK)
            for (long at = 0; at < BLOCK;) at += write(ends[1], block + at, BLOCK - at);
        _exit(0);
    }
    close(ends[1]);
    double start = now();
    long got, all = 0;
    while ((got = read(ends[0], block, BLOCK)) > 0) all += got;
    report("pipe", mib_per_s(all, start), "MiB/s");
    wait(NULL);
}

static void memory(void) {
    enum { ROUNDS = 8 };
    long size = 64l << 20;
    double start = now();
    for (int i = 0; i < ROUNDS; i++) {
        char *area = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (area == MAP_FAILED) die("mmap");
        for (long at = 0; at < size; at += 4096) area[at] = 1;
        munmap(area, size);
    }
    report("new_page", (now() - start) / (ROUNDS * (size / 4096)) * 1e9, "ns");
}

static void processes(void) {
    enum { TIMES = 500 };
    double start = now();
    for (int i = 0; i < TIMES; i++) {
        if (fork() == 0) _exit(0);
        wait(NULL);
    }
    report("fork_and_wait", (now() - start) / TIMES * 1e6, "us");
}

static void files(void) {
    long size = 64l << 20;
    int file = open("/tmp/bench", O_RDWR | O_CREAT | O_TRUNC, 0644);
    if (file < 0) die("open");
    double start = now();
    for (long done = 0; done < size; done += BLOCK)
        if (write(file, block, BLOCK) != BLOCK) die("write");
    fsync(file);
    report("ext2_write", mib_per_s(size, start), "MiB/s");
    close(file);
    file = open("/usr/bin/node", O_RDONLY);
    start = now();
    long got, all = 0;
    while (all < size && (got = read(file, block, BLOCK)) > 0) all += got;
    report("ext2_read", mib_per_s(all, start), "MiB/s");
    close(file);
    unlink("/tmp/bench");
}

static void *serve(void *socket) {
    int client = accept(*(int *)socket, NULL, NULL);
    static char room[BLOCK];
    while (read(client, room, BLOCK) > 0) {}
    if (write(client, room, 1) != 1) die("answer");
    close(client);
    return NULL;
}

static void network(void) {
    long size = 64l << 20;
    struct sockaddr_in address = { .sin_family = AF_INET, .sin_port = htons(7777), .sin_addr = { htonl(0x7F000001) } };
    int server = socket(AF_INET, SOCK_STREAM, 0), client = socket(AF_INET, SOCK_STREAM, 0);
    if (bind(server, (void *)&address, sizeof address) || listen(server, 1)) die("listen");
    pthread_t thread;
    pthread_create(&thread, NULL, serve, &server);
    if (connect(client, (void *)&address, sizeof address)) die("connect");
    double start = now();
    for (long done = 0; done < size;) {
        long sent = write(client, block, BLOCK);
        if (sent <= 0) die("send");
        done += sent;
    }
    shutdown(client, SHUT_WR);
    if (read(client, block, 1) != 1) die("answer");
    report("tcp_loopback", mib_per_s(size, start), "MiB/s");
}

int main(void) {
    system_calls();
    switches();
    pipe_throughput();
    memory();
    processes();
    files();
    network();
    printf("BENCH end\n");
    return 0;
}
