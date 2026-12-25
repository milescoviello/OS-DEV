// fixed: net.c s/__asm__ volatile("hlt");/;/
#include "record.h"
#define timeval own_timeval
#define timespec own_timespec
#define fd_set own_fd_set
#include "net.h"
static uint8_t next_frame[1600];
static int next_len;
static uint64_t ticks;
uint64_t timer_ticks(void) { return ticks++; }
int nic_receive(void *out, uint16_t room) {
    int len = next_len;
    memcpy(out, next_frame, len);
    next_len = 0;
    return len;
}
int nic_send(const void *frame, uint16_t len) { fold(frame, len); return 0; }
static const uint8_t own_mac[6] = { 2, 0, 0, 0, 0, 1 };
const uint8_t *nic_mac(void) { return own_mac; }
void task_sleep_ms(uint64_t ms) { (void)ms; }
void kprintf(const char *format, ...) { (void)format; }
#define UNUSED(name) _Pragma(#name)
UNUSED(weak nic_init) UNUSED(weak nic_name) UNUSED(weak nic_rx_total) UNUSED(weak tls_get) UNUSED(weak tls_cert_status)
UNUSED(weak tls_chain_anchored) UNUSED(weak tls_host_match) UNUSED(weak rtc_set) UNUSED(weak tls_leaf_cn) UNUSED(weak tls_leaf_expiry)
UNUSED(weak tls_ws_open) UNUSED(weak tls_ws_write) UNUSED(weak tls_ws_read) UNUSED(weak tls_ws_close) UNUSED(weak kmalloc) UNUSED(weak kfree)
UNUSED(weak cookie_header_for) UNUSED(weak cookie_script_view) UNUSED(weak cookie_harvest_from) UNUSED(weak cookie_reset)
UNUSED(weak url_host_port) UNUSED(weak url_request_path) UNUSED(weak ws_parse_frame) UNUSED(weak ws_build_server_frame)
UNUSED(weak ws_build_client_frame) UNUSED(weak ws_build_handshake) UNUSED(weak ws_handshake_status) UNUSED(weak ws_base64) UNUSED(weak sha1_hash)
#include "net.c"
#include "bpf.h"
int bpf_loaded(void) { return 0; }
long bpf_run(const struct bpf_ctx *context) { (void)context; return 1; }
#include "fw.c"

static uint8_t bytes[1500];
static void any(void *out, int len) { for (int i = 0; i < len; i++) ((uint8_t *)out)[i] = rng_next(); }

static void build(void) {
    uint8_t mac[6], to[4], arp[42];
    any(mac, 6);
    any(to, 4);
    uint16_t from_port = rng_next(), to_port = rng_next();
    uint32_t sequence = rng_next(), acknowledged = rng_next();
    int len = rng_below(1400);
    any(bytes, 64);
    uint8_t flags = rng_next();
    g_ipid = rng_next();
    tcp_send_seg(mac, to, from_port, to_port, sequence, acknowledged, flags & 31, bytes, rng_below(4) ? len : 0);
    udp_send_to(mac, to, from_port, to_port, bytes, rng_below(4) ? len : 0);
    ping_send(to, mac, from_port);
    memset(arp, 0, 42);
    arp[12] = 8; arp[13] = 6; arp[21] = 1;
    memcpy(arp + 22, mac, 6);
    memcpy(arp + 28, to, 4);
    memcpy(arp + 38, OUR_IP, 4);
    fold_number(arp_maybe_reply(arp, 42));
    ticks = 0;
    arp_resolve(to, mac);
    dhcp_send(sequence, 1, 0, 0);
    dhcp_send(sequence, 3, to, bytes);
}

static void feed(const uint8_t *message, int len, uint16_t to_port) {
    memset(next_frame, 0, 42);
    next_frame[12] = 8;
    next_frame[14] = 0x45;
    next_frame[23] = 17;
    memcpy(next_frame + 30, OUR_IP, 4);
    put16(next_frame + 36, to_port);
    put16(next_frame + 38, 8 + len);
    memcpy(next_frame + 42, message, len);
    next_len = 42 + len;
}

static void read_name(void) {
    static const char *const hosts[] = { "example.com", "a.b.c.example", "x", "ends.with.a.dot." };
    static uint8_t message[600];
    int len = 12, records = rng_below(6);
    memset(message, 0, sizeof message);
    message[0] = message[1] = 0x2A;
    message[2] = 0x81;
    message[7] = records;
    memcpy(message + len, "\7example\3com\0\0\1\0\1", 17);
    len += 17;
    for (int i = 0; i < records; i++) {
        static const uint8_t kinds[] = { 1, 5, 28, 1 };
        if (rng_below(2)) { message[len++] = 0xC0; message[len++] = 12; }
        else { memcpy(message + len, "\3www\0", 5); len += 5; }
        int kind = kinds[rng_below(4)], size = kind == 1 && rng_below(4) ? 4 : rng_below(40);
        message[len + 1] = kind;
        message[len + 9] = size;
        len += 10;
        any(message + len, size);
        len += size;
    }
    if (rng_below(3) == 0) len = 12 + rng_below(len - 11);
    uint8_t address[4] = { 0 };
    const char *host = hosts[rng_below(4)];
    for (int i = 0; i < DNS_CACHE_N; i++) dns_cache[i].used = 0;
    memset(arp_cache, 0, sizeof arp_cache);
    arp_cache[0].used = 1;
    arp_cache[0].exp = ~0ull;
    memcpy(arp_cache[0].ip, DNS_IP, 4);
    any(arp_cache[0].mac, 6);
    ticks = 0;
    feed(message, len, 0);
    static uint16_t port = 5353;
    put16(next_frame + 36, 5353 + (uint16_t)(++port % 256));
    fold_number(dns_resolve(host, address));
    fold(address, 4);
}

static void read_lease(void) {
    static const uint8_t options[] = { 1, 3, 6, 54, 0, 12, 51 };
    uint8_t message[400], address[4] = { 0 }, server[4] = { 0 }, router[4] = { 0 }, dns[4] = { 0 };
    static const uint8_t kinds[] = { 2, 5, 6 };
    uint32_t transaction = rng_next();
    memset(message, 0, sizeof message);
    message[0] = rng_below(10) ? 2 : 1;
    put32(message + 4, rng_below(10) ? transaction : 7);
    any(message + 16, 4);
    memcpy(message + 236, DHCP_MAGIC, 4);
    int len = 240;
    message[len++] = 53; message[len++] = 1; message[len++] = kinds[rng_below(3)];
    for (int i = rng_below(8); i > 0; i--) {
        int kind = options[rng_below(7)], size = kind == 12 ? rng_below(12) : rng_below(5) ? 4 : rng_below(9);
        message[len++] = kind;
        if (!kind) continue;
        message[len++] = size;
        any(message + len, size);
        len += size;
    }
    if (rng_below(3)) message[len++] = 255;
    else len -= rng_below(4);
    memset(NETMASK, 0, 4);
    ticks = 0;
    feed(message, len, 68);
    int kind = dhcp_recv(transaction, 40, address, server, router, dns);
    fold_number(kind);
    if (!kind) return;
    fold(address, 4); fold(server, 4); fold(NETMASK, 4); fold(router, 4); fold(dns, 4);
}

static void filter(void) {
    static const char *const actions[] = { "drop", "allow", "drop", "refuse" }, *const directions[] = { "in", "out", "both" };
    static const char *const protocols[] = { "tcp", "udp", "icmp", "any" }, *const ports[] = { "", " 80", " 53", " 70000", " 443 " };
    static const uint8_t numbers[] = { 1, 6, 17, 50 }, to[] = { 80, 53, 7 };
    char line[80], text[4096];
    if (rng_below(12) == 0) fw_control("flush", 5);
    const char *action = actions[rng_below(4)], *direction = directions[rng_below(3)];
    const char *protocol = protocols[rng_below(4)];
    sprintf(line, "%s %s %s%s", action, direction, protocol, ports[rng_below(5)]);
    fw_control(line, strlen(line));
    for (int i = 0; i < 8; i++) {
        uint8_t frame[60] = { 0 };
        frame[12] = 8;
        frame[14] = 0x45 + rng_below(2);
        frame[23] = numbers[rng_below(4)];
        frame[14 + (frame[14] & 15) * 4 + 3] = to[rng_below(3)];
        int side = rng_below(2);
        fold_number(fw_check(side, frame, 14 + rng_below(47)));
    }
    fold(text, fw_format(text, sizeof text));
}

int main(void) {
    static void (*const parts[])(void) = { build, read_name, read_lease, filter };
    static const char *const names[] = { "build", "name", "lease", "filter" };
    rng_seed(45);
    for (int part = 0; part < 4; part++) {
        for (int round = 0; round < 400; round++) {
            parts[part]();
            if (round % 40 != 39) continue;
            char name[40];
            sprintf(name, "%s %d", names[part], round);
            record_fold(name);
        }
    }
    return 0;
}
