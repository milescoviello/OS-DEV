#include "net.h"
#include "url.h"
#include "nic.h"
#include "timer.h"
#include "console.h"
#include "string.h"
#include "tls.h"
#include "rtc.h"
#include "syscall.h"
#include "kheap.h"
#include "wsframe.h"
#include "wsclient.h"
#include "task.h"
#include "sha1.h"
#include <stdint.h>

static uint8_t  OUR_IP[4]  = {10, 0, 2, 15};
static uint8_t  GW_IP[4]   = {10, 0, 2, 2};
static uint8_t  NETMASK[4] = {255, 255, 255, 0};
static const uint8_t  BROADCAST[6] = {0xFF,0xFF,0xFF,0xFF,0xFF,0xFF};

const uint8_t *net_ip(void)      { return OUR_IP; }
static int g_have_lease;
int net_have_lease(void)         { return g_have_lease; }
const uint8_t *net_gw(void)      { return GW_IP; }
const uint8_t *net_mask(void)    { return NETMASK; }
const uint8_t *net_gateway(void) { return GW_IP; }
const uint8_t *net_mac(void)     { return nic_mac(); }

static void put16(uint8_t *p, uint16_t v) { p[0] = v >> 8; p[1] = v; }
static uint16_t get16(const uint8_t *p)   { return (uint16_t)(p[0] << 8 | p[1]); }

static uint16_t inet_checksum(const uint8_t *data, int len) {
    uint32_t sum = 0;
    for (int i = 0; i + 1 < len; i += 2)
        sum += (uint32_t)(data[i] << 8 | data[i + 1]);
    if (len & 1)
        sum += (uint32_t)(data[len - 1] << 8);
    while (sum >> 16)
        sum = (sum & 0xFFFF) + (sum >> 16);
    return (uint16_t)~sum;
}

#define LO_RING 8
static struct { uint8_t buf[1600]; int len; } lo_ring[LO_RING];
static int lo_head, lo_tail;
static void lo_enqueue(const uint8_t *frame, int len) {
    if (len <= 0 || len > 1600) return;
    int nxt = (lo_head + 1) % LO_RING;
    if (nxt == lo_tail) return;
    for (int i = 0; i < len; i++) lo_ring[lo_head].buf[i] = frame[i];
    lo_ring[lo_head].len = len;
    lo_head = nxt;
}
static int lo_dequeue(uint8_t *out, int max) {
    if (lo_head == lo_tail) return 0;
    int len = lo_ring[lo_tail].len; if (len > max) len = max;
    for (int i = 0; i < len; i++) out[i] = lo_ring[lo_tail].buf[i];
    lo_tail = (lo_tail + 1) % LO_RING;
    return len;
}

static int arp_maybe_reply(const uint8_t *buf, int len) {
    if (len < 42 || get16(buf + 12) != 0x0806) return 0;
    if (get16(buf + 20) != 1) return 0;
    if (memcmp(buf + 38, OUR_IP, 4) != 0) return 0;
    const uint8_t *m = nic_mac();
    uint8_t pkt[42];
    memcpy(pkt + 0, buf + 22, 6);
    memcpy(pkt + 6, m, 6);
    put16(pkt + 12, 0x0806);
    put16(pkt + 14, 1);
    put16(pkt + 16, 0x0800);
    pkt[18] = 6; pkt[19] = 4;
    put16(pkt + 20, 2);
    memcpy(pkt + 22, m, 6);
    memcpy(pkt + 28, OUR_IP, 4);
    memcpy(pkt + 32, buf + 22, 6);
    memcpy(pkt + 38, buf + 28, 4);
    nic_send(pkt, 42);
    return 1;
}

static uint64_t g_arp_answered;
uint64_t g_rx_taken, g_rx_filed;
uint64_t g_udp_ours;
#define UDP_OURS_RING 12
static uint16_t g_udp_ours_port[UDP_OURS_RING]; static unsigned g_udp_ours_n;
static uint64_t g_udp_dropped; static uint16_t g_udp_drop_port;
static int g_pend; static uint16_t g_pend_port; static uint64_t g_filed_snap;
static void rx_classify(const uint8_t *f, int len) {
    if (len < 34 || get16(f + 12) != 0x0800) return;
    int ihl = (f[14] & 0x0F) * 4;
    if (ihl < 20 || len < 14 + ihl + 8) return;
    if (f[14 + 9] != 17) return;
    const uint8_t *dst = f + 14 + 16;
    for (int i = 0; i < 4; i++) if (dst[i] != OUR_IP[i]) return;
    if (g_pend && g_rx_filed == g_filed_snap) {
        g_udp_dropped++; g_udp_drop_port = g_pend_port;
        if (g_udp_dropped <= 8)
            kprintf("[udpq] ** a UDP datagram for OUR port %u came off the card and was "
                    "NEVER FILED -- whichever consumer took it destroyed somebody else's "
                    "reply (%lu so far) **\n", g_pend_port, (unsigned long)g_udp_dropped);
    }
    g_pend = 1; g_pend_port = get16(f + 14 + ihl + 2); g_filed_snap = g_rx_filed;
    g_udp_ours++;
    g_udp_ours_port[g_udp_ours_n % UDP_OURS_RING] = get16(f + 14 + ihl + 2);
    g_udp_ours_n++;
}
#define SA_CARD 0
#define SA_PARK 1
#define SA_TAKE 2
static void synack_trace(int hop, const uint8_t *f, int len);
static void arp_learn(const uint8_t *f, int len);

static int rx_next(uint8_t *buf, int max) {
    for (int guard = 0; guard < 64; guard++) {
        int len = nic_receive(buf, max);
        if (len <= 0) return len;
        synack_trace(SA_CARD, buf, len);
        arp_learn(buf, len);
        if (!arp_maybe_reply(buf, len)) { g_rx_taken++; rx_classify(buf, len); return len; }
        g_arp_answered++;
    }
    return 0;
}
static const char *udp_ours_str(void) {
    static char b[96]; int p = 0;
    unsigned n = g_udp_ours_n < UDP_OURS_RING ? g_udp_ours_n : UDP_OURS_RING;
    for (unsigned i = 0; i < n && p < (int)sizeof b - 8; i++) {
        unsigned v = g_udp_ours_port[(g_udp_ours_n - n + i) % UDP_OURS_RING];
        char t[8]; int q = 0;
        if (!v) t[q++] = '0';
        while (v) { t[q++] = (char)('0' + v % 10); v /= 10; }
        while (q) b[p++] = t[--q];
        b[p++] = ' ';
    }
    if (!p) { b[p++] = '('; b[p++] = 'n'; b[p++] = 'o'; b[p++] = 'n'; b[p++] = 'e'; b[p++] = ')'; }
    b[p] = 0; return b;
}
unsigned long long net_arp_answered(void) { return g_arp_answered; }

static int net_rx_file_foreign(const uint8_t *f, int len, int want_tcp);

void net_rx_service(void) {
    static uint8_t rb[1600];
    kprintf("[net] RX service up: this host answers ARP whether or not anything is polling (M2127)\n");
    for (;;) {
        for (int i = 0; i < 32; i++) {
            int len = rx_next(rb, sizeof rb);
            if (len < 14) break;
            net_rx_file_foreign(rb, len, 1);
        }
        task_sleep_ms(100);
    }
}

static void park_put(const uint8_t *f, int len);
static void udpq_put(const uint8_t *f, int len);
static uint64_t g_udpq_foreign;
static uint64_t g_udpq_evicted; static uint16_t g_udpq_evict_port;
#define UDPQ_RECENT 12
static uint16_t g_udpq_recent[UDPQ_RECENT]; static unsigned g_udpq_recent_n;
static const char *udpq_recent_str(void) {
    static char b[96];
    int p = 0;
    unsigned n = g_udpq_recent_n < UDPQ_RECENT ? g_udpq_recent_n : UDPQ_RECENT;
    for (unsigned i = 0; i < n && p < (int)sizeof b - 8; i++) {
        unsigned idx = (g_udpq_recent_n - n + i) % UDPQ_RECENT;
        unsigned v = g_udpq_recent[idx];
        char t[8]; int q = 0;
        if (!v) t[q++] = '0';
        while (v) { t[q++] = (char)('0' + v % 10); v /= 10; }
        while (q) b[p++] = t[--q];
        b[p++] = ' ';
    }
    if (!p) { b[p++] = '('; b[p++] = 'n'; b[p++] = 'o'; b[p++] = 'n'; b[p++] = 'e'; b[p++] = ')'; }
    b[p] = 0;
    return b;
}
void e1000_drop_counts(uint64_t *mpc, uint64_t *rnbc) __attribute__((weak));
static uint64_t e1k_mpc(void)  { uint64_t a=0,b=0; if (e1000_drop_counts) e1000_drop_counts(&a,&b); return a; }
static uint64_t e1k_rnbc(void) { uint64_t a=0,b=0; if (e1000_drop_counts) e1000_drop_counts(&a,&b); return b; }
static uint64_t g_udp_tx_fail;
#define UDP_TX_RING 16
static uint16_t g_udp_tx_port[UDP_TX_RING]; static unsigned g_udp_tx_n;
static const char *udp_tx_str(void) {
    static char b[120]; int p = 0;
    unsigned n = g_udp_tx_n < UDP_TX_RING ? g_udp_tx_n : UDP_TX_RING;
    for (unsigned i = 0; i < n && p < (int)sizeof b - 8; i++) {
        unsigned v = g_udp_tx_port[(g_udp_tx_n - n + i) % UDP_TX_RING];
        char t[8]; int q = 0;
        if (!v) t[q++] = '0';
        while (v) { t[q++] = (char)('0' + v % 10); v /= 10; }
        while (q) b[p++] = t[--q];
        b[p++] = ' ';
    }
    if (!p) { b[p++] = '-'; }
    b[p] = 0; return b;
}
uint64_t net_udp_foreign(void) { return g_udpq_foreign; }
uint64_t net_udpq_dwell_ms(void);
uint64_t net_udpq_slow(void);
uint64_t net_udpq_stale(void);
#define ORING_N   48
#define ORING_MAX 1600
static struct { uint8_t buf[ORING_MAX]; int len; uint64_t at; } g_oring[ORING_N];
#define ORING_TTL 200

#if __STDC_HOSTED__
#  define RXQ_IRQ_SAVE(fl)     do { (fl) = 0; } while (0)
#  define RXQ_IRQ_RESTORE(fl)  do { (void)(fl); } while (0)
#else
#  define RXQ_IRQ_SAVE(fl)     __asm__ volatile("pushfq; pop %0; cli" : "=r"(fl) :: "memory")
#  define RXQ_IRQ_RESTORE(fl)  __asm__ volatile("push %0; popfq" : : "r"(fl) : "memory", "cc")
#endif

#define RXQ_LOCK(name) \
    static volatile int name##_lk; \
    static inline uint64_t name##_take_lk(void) { \
        uint64_t fl; RXQ_IRQ_SAVE(fl); \
        while (__atomic_exchange_n(&name##_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause"); \
        return fl; \
    } \
    static inline void name##_give_lk(uint64_t fl) { \
        __atomic_store_n(&name##_lk, 0, __ATOMIC_RELEASE); \
        RXQ_IRQ_RESTORE(fl); \
    }
RXQ_LOCK(udpq)
RXQ_LOCK(oring)
RXQ_LOCK(park)

static void oring_put_u(const uint8_t *f, int len) {
    if (len <= 0 || len > ORING_MAX) return;
    uint64_t now = timer_ticks();
    int slot = -1;
    for (int i = 0; i < ORING_N; i++) {
        if (g_oring[i].len && now - g_oring[i].at > ORING_TTL) g_oring[i].len = 0;
        if (!g_oring[i].len && slot < 0) slot = i;
    }
    if (slot < 0) {
        uint64_t oldest = ~0ull; slot = 0;
        for (int i = 0; i < ORING_N; i++) if (g_oring[i].at < oldest) { oldest = g_oring[i].at; slot = i; }
    }
    memcpy(g_oring[slot].buf, f, (size_t)len);
    g_oring[slot].len = len; g_oring[slot].at = now;
}

static void oring_put(const uint8_t *f, int len) {
    uint64_t fl = oring_take_lk();
    oring_put_u(f, len);
    oring_give_lk(fl);
}
static int oring_take_u(uint8_t *out, int max) {
    uint64_t now = timer_ticks();
    for (int i = 0; i < ORING_N; i++) {
        if (!g_oring[i].len) continue;
        if (now - g_oring[i].at > ORING_TTL) { g_oring[i].len = 0; continue; }
        int len = g_oring[i].len; if (len > max) len = max;
        memcpy(out, g_oring[i].buf, (size_t)len);
        g_oring[i].len = 0;
        return len;
    }
    return 0;
}

static int oring_take(uint8_t *out, int max) {
    uint64_t fl = oring_take_lk();
    int r = oring_take_u(out, max);
    oring_give_lk(fl);
    return r;
}

static int net_rx_file_foreign(const uint8_t *f, int len, int want_tcp) {
    if (len < 14) return 1;
    if (get16(f + 12) != 0x0800) {
        if (want_tcp) { oring_put(f, len); return 1; }
        return 0;
    }
    if (len < 34) return 1;
    uint8_t proto = f[14 + 9];
    if (proto == 6)  { park_put(f, len); return 1; }
    if (proto == 17) { udpq_put(f, len); return 1; }
    if (want_tcp)    { oring_put(f, len); return 1; }
    return 0;
}

static int udpq_take(uint16_t sport, void *buf, int max, uint8_t srcip[4], uint16_t *srcport);
static int udpq_take_frame(uint16_t port, uint8_t *buf, int max) {
    if (max < 42 + 1) return 0;
    uint8_t sip[4]; uint16_t sp = 0;
    int n = udpq_take(port, buf + 42, max - 42, sip, &sp);
    if (n <= 0) return 0;
    for (int i = 0; i < 42; i++) buf[i] = 0;
    put16(buf + 12, 0x0800);
    buf[14] = 0x45; put16(buf + 16, (uint16_t)(20 + 8 + n)); buf[14 + 8] = 64; buf[14 + 9] = 17;
    memcpy(buf + 26, sip, 4); memcpy(buf + 30, OUR_IP, 4);
    put16(buf + 34, sp); put16(buf + 36, port); put16(buf + 38, (uint16_t)(8 + n));
    return 42 + n;
}
static int recv_timeout(uint8_t *buf, int max, uint64_t ticks, int my_udp_port) {
    uint64_t deadline = timer_ticks() + ticks;
    uint64_t ifl; __asm__ volatile("pushfq; pop %0" : "=r"(ifl));
    int no_irq = !(ifl & (1u << 9));
    if (no_irq) {
        static int told;
        if (!told) { told = 1;
            kprintf("[net] recv_timeout entered with INTERRUPTS OFF -- the tick clock cannot "
                    "advance, so its timeout can never expire; spinning a bounded budget instead\n"); }
    }
    long budget = no_irq ? 4000000 : -1;
    int once = (ticks == 0);
    while (once || (no_irq ? (--budget > 0) : (timer_ticks() <= deadline))) {
        if (once) once = 0, budget = 1;
        if (my_udp_port > 0) {
            int u = udpq_take_frame((uint16_t)my_udp_port, buf, max);
            if (u > 0) return u;
        }
        int l = oring_take(buf, max);
        if (l > 0) {
            if (arp_maybe_reply(buf, l)) continue;
            return l;
        }
        l = lo_dequeue(buf, max);
        if (l > 0) return l;
        int len = rx_next(buf, max);
        if (len > 0) {
            if (len >= 34 && get16(buf + 12) == 0x0800 && buf[14 + 9] == 6) { park_put(buf, len); continue; }
            if (my_udp_port >= 0 && len >= 34 && get16(buf + 12) == 0x0800 && buf[14 + 9] == 17) {
                int ihl = (buf[14] & 0x0F) * 4;
                if (ihl >= 20 && len >= 14 + ihl + 8 &&
                    get16(buf + 14 + ihl + 2) != (uint16_t)my_udp_port) {
                    udpq_put(buf, len);
                    continue;
                }
            }
            return len;
        }
        if (budget == 1) return 0;
        uint64_t fl; __asm__ volatile("pushfq; pop %0" : "=r"(fl));
        if (fl & (1u << 9)) __asm__ volatile("hlt");
        else                __asm__ volatile("pause");
    }
    return 0;
}

static void print_mac(const uint8_t *m) {
    for (int i = 0; i < 6; i++)
        kprintf("%s%x", i ? ":" : "", m[i]);
}

#define ARP_CACHE_N 4
#define ARP_TTL     6000
static struct { uint8_t ip[4], mac[6]; uint64_t exp; int used; } arp_cache[ARP_CACHE_N];

static const uint8_t *next_hop(const uint8_t *dst) {
    for (int i = 0; i < 4; i++)
        if ((dst[i] & NETMASK[i]) != (OUR_IP[i] & NETMASK[i])) return GW_IP;
    return dst;
}

static void arp_learn(const uint8_t *f, int len) {
    if (len < 42 || get16(f + 12) != 0x0806) return;
    uint16_t op = get16(f + 20);
    if (op != 1 && op != 2) return;
    const uint8_t *sip = f + 28, *smac = f + 22;
    if (!sip[0] && !sip[1] && !sip[2] && !sip[3]) return;
    for (int i = 0; i < ARP_CACHE_N; i++)
        if (arp_cache[i].used && memcmp(arp_cache[i].ip, sip, 4) == 0) {
            memcpy(arp_cache[i].mac, smac, 6);
            arp_cache[i].exp = timer_ticks() + ARP_TTL;
            return;
        }
    if (memcmp(sip, GW_IP, 4) != 0) return;
    static int rr;
    int slot = rr; rr = (rr + 1) % ARP_CACHE_N;
    memcpy(arp_cache[slot].ip, sip, 4); memcpy(arp_cache[slot].mac, smac, 6);
    arp_cache[slot].exp = timer_ticks() + ARP_TTL; arp_cache[slot].used = 1;
}

static int arp_resolve(const uint8_t *ip, uint8_t *out_mac) {
    uint8_t stale[6]; int have_stale = 0, stale_slot = -1;
    for (int i = 0; i < ARP_CACHE_N; i++)
        if (arp_cache[i].used && memcmp(arp_cache[i].ip, ip, 4) == 0) {
            if (timer_ticks() < arp_cache[i].exp) {
                memcpy(out_mac, arp_cache[i].mac, 6);
                return 1;
            }
            memcpy(stale, arp_cache[i].mac, 6); have_stale = 1; stale_slot = i;
        }
    const uint8_t *mac = nic_mac();
    uint8_t pkt[42];

    memcpy(pkt + 0, BROADCAST, 6);
    memcpy(pkt + 6, mac, 6);
    put16(pkt + 12, 0x0806);
    put16(pkt + 14, 1);
    put16(pkt + 16, 0x0800);
    pkt[18] = 6; pkt[19] = 4;
    put16(pkt + 20, 1);
    memcpy(pkt + 22, mac, 6);
    memcpy(pkt + 28, OUR_IP, 4);
    memset(pkt + 32, 0, 6);
    memcpy(pkt + 38, ip, 4);
    nic_send(pkt, sizeof(pkt));

    uint8_t buf[1600];
    uint64_t deadline = timer_ticks() + 200;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof(buf), 20, 0);
        if (len >= 42 && get16(buf + 12) == 0x0806 && get16(buf + 20) == 2
            && memcmp(buf + 28, ip, 4) == 0) {
            memcpy(out_mac, buf + 22, 6);
            static int rr = 0;
            int slot = -1;
            for (int i = 0; i < ARP_CACHE_N; i++)
                if (arp_cache[i].used && memcmp(arp_cache[i].ip, ip, 4) == 0) { slot = i; break; }
            if (slot < 0) { slot = rr; rr = (rr + 1) % ARP_CACHE_N; }
            memcpy(arp_cache[slot].ip, ip, 4); memcpy(arp_cache[slot].mac, out_mac, 6);
            arp_cache[slot].exp = timer_ticks() + ARP_TTL; arp_cache[slot].used = 1;
            return 1;
        }
    }
    if (have_stale) {
        memcpy(out_mac, stale, 6);
        if (stale_slot >= 0)
            arp_cache[stale_slot].exp = timer_ticks() + ARP_TTL / 4;
        static unsigned long nstale;
        if (++nstale <= 4 || (nstale % 100) == 0)
            kprintf("[arp] %u.%u.%u.%u did not answer in 2 s -- using the last known MAC "
                    "%02x:%02x:%02x:%02x:%02x:%02x instead of failing the connection "
                    "(%lu-th time)\n", ip[0], ip[1], ip[2], ip[3],
                    stale[0], stale[1], stale[2], stale[3], stale[4], stale[5], nstale);
        return 1;
    }
    return 0;
}

static void ping_send(const uint8_t *ip, const uint8_t *dst_mac, uint16_t seq) {
    const uint8_t *mac = nic_mac();
    uint8_t pkt[42];

    memcpy(pkt + 0, dst_mac, 6);
    memcpy(pkt + 6, mac, 6);
    put16(pkt + 12, 0x0800);

    uint8_t *ip_h = pkt + 14;
    ip_h[0] = 0x45;
    ip_h[1] = 0;
    put16(ip_h + 2, 28);
    put16(ip_h + 4, seq);
    put16(ip_h + 6, 0);
    ip_h[8] = 64;
    ip_h[9] = 1;
    put16(ip_h + 10, 0);
    memcpy(ip_h + 12, OUR_IP, 4);
    memcpy(ip_h + 16, ip, 4);
    put16(ip_h + 10, inet_checksum(ip_h, 20));

    uint8_t *icmp = pkt + 34;
    icmp[0] = 8;
    icmp[1] = 0;
    put16(icmp + 2, 0);
    put16(icmp + 4, 0x1234);
    put16(icmp + 6, seq);
    put16(icmp + 2, inet_checksum(icmp, 8));

    nic_send(pkt, sizeof(pkt));
}

static int ping(const uint8_t *ip, const uint8_t *dst_mac, uint16_t seq) {
    const uint8_t *mac = nic_mac();
    uint8_t pkt[42];

    memcpy(pkt + 0, dst_mac, 6);
    memcpy(pkt + 6, mac, 6);
    put16(pkt + 12, 0x0800);

    uint8_t *ip_h = pkt + 14;
    ip_h[0] = 0x45;
    ip_h[1] = 0;
    put16(ip_h + 2, 28);
    put16(ip_h + 4, seq);
    put16(ip_h + 6, 0);
    ip_h[8] = 64;
    ip_h[9] = 1;
    put16(ip_h + 10, 0);
    memcpy(ip_h + 12, OUR_IP, 4);
    memcpy(ip_h + 16, ip, 4);
    put16(ip_h + 10, inet_checksum(ip_h, 20));

    uint8_t *icmp = pkt + 34;
    icmp[0] = 8;
    icmp[1] = 0;
    put16(icmp + 2, 0);
    put16(icmp + 4, 0x1234);
    put16(icmp + 6, seq);
    put16(icmp + 2, inet_checksum(icmp, 8));

    nic_send(pkt, sizeof(pkt));

    uint8_t buf[1600];
    uint64_t deadline = timer_ticks() + 200;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof(buf), 20, 0);
        if (len >= 42 && get16(buf + 12) == 0x0800 && buf[14 + 9] == 1
            && buf[34] == 0 && memcmp(buf + 26, ip, 4) == 0) {
            return 1;
        }
    }
    return 0;
}

static uint8_t DNS_IP[4] = {10, 0, 2, 3};
const uint8_t *net_dns(void)     { return DNS_IP; }

int net_ping_gateway(void) {
    uint8_t mac[6];
    if (!arp_resolve(GW_IP, mac))
        return -1;
    int got = 0;
    for (uint16_t s = 1; s <= 3; s++)
        if (ping(GW_IP, mac, s))
            got++;
    return got;
}

int net_ping_host(const char *host) {
    uint8_t ip[4];
    if (dns_resolve(host, ip) != 0) return -1;
    uint8_t mac[6];
    if (!arp_resolve(GW_IP, mac)) return -1;
    int got = 0;
    for (uint16_t s = 1; s <= 3; s++)
        if (ping(ip, mac, s))
            got++;
    return got;
}

#define DNS_CACHE_N 8
#define DNS_TTL     6000
static struct { char host[64]; uint8_t ip[4]; uint64_t exp; int used; } dns_cache[DNS_CACHE_N];
static int dns_streq(const char *a, const char *b) {
    int i = 0; for (; a[i] && b[i]; i++) if (a[i] != b[i]) return 0;
    return a[i] == b[i];
}
static void dns_cache_put(const char *host, const uint8_t ip[4]) {
    int j = 0; while (host[j] && j < 63) j++;
    if (host[j]) return;
    static int rr = 0;
    int slot = -1;
    for (int i = 0; i < DNS_CACHE_N; i++)
        if (dns_cache[i].used && dns_streq(dns_cache[i].host, host)) { slot = i; break; }
    if (slot < 0) { slot = rr; rr = (rr + 1) % DNS_CACHE_N; }
    for (int k = 0; k <= j; k++) dns_cache[slot].host[k] = host[k];
    memcpy(dns_cache[slot].ip, ip, 4);
    dns_cache[slot].exp = timer_ticks() + DNS_TTL;
    dns_cache[slot].used = 1;
}

int dns_resolve(const char *host, uint8_t out_ip[4]) {
    if (parse_ipv4(host, out_ip) == 0) return 0;
    for (int i = 0; i < DNS_CACHE_N; i++)
        if (dns_cache[i].used && timer_ticks() < dns_cache[i].exp
            && dns_streq(dns_cache[i].host, host)) {
            memcpy(out_ip, dns_cache[i].ip, 4);
            return 0;
        }
    uint8_t mac[6];
    if (!arp_resolve(next_hop(DNS_IP), mac))
        return -1;
    const uint8_t *me = nic_mac();

    uint8_t q[256]; int dl = 0;
    put16(q + 0, 0x2A2A);
    put16(q + 2, 0x0100);
    put16(q + 4, 1); put16(q + 6, 0); put16(q + 8, 0); put16(q + 10, 0);
    dl = 12;
    const char *p = host;
    while (*p) {
        int len = 0; while (p[len] && p[len] != '.' && len < 64) len++;
        if (len > 63 || dl + 1 + len > (int)sizeof(q) - 5) return -1;
        q[dl++] = (uint8_t)len;
        for (int i = 0; i < len; i++) q[dl++] = p[i];
        p += len; if (*p == '.') p++;
    }
    q[dl++] = 0;
    put16(q + dl, 1); dl += 2;
    put16(q + dl, 1); dl += 2;

    uint8_t pkt[400];
    memcpy(pkt + 0, mac, 6); memcpy(pkt + 6, me, 6); put16(pkt + 12, 0x0800);
    uint8_t *ip = pkt + 14, *udp = pkt + 34;
    ip[0] = 0x45; ip[1] = 0; put16(ip + 2, 20 + 8 + dl); put16(ip + 4, 0x42);
    put16(ip + 6, 0); ip[8] = 64; ip[9] = 17; put16(ip + 10, 0);
    memcpy(ip + 12, OUR_IP, 4); memcpy(ip + 16, DNS_IP, 4);
    put16(ip + 10, inet_checksum(ip, 20));
    static uint16_t g_dns_sport = 5353;
    uint16_t sport = 5353 + (uint16_t)(++g_dns_sport % 256);
    put16(udp + 0, sport); put16(udp + 2, 53); put16(udp + 4, 8 + dl); put16(udp + 6, 0);
    memcpy(udp + 8, q, dl);
    nic_send(pkt, 34 + 8 + dl);

    uint8_t buf[1600];
    uint64_t deadline = timer_ticks() + 500;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof(buf), 20, (int)sport);
        if (len < 42 || get16(buf + 12) != 0x0800 || buf[14 + 9] != 17) continue;
        int ihl = (buf[14] & 0x0F) * 4;
        int doff = 14 + ihl + 8;
        if (ihl < 20 || len < doff + 12) continue;
        uint8_t *d = buf + doff;
        int dmax = len - doff;
        if (dmax < 12 || get16(d) != 0x2A2A) continue;
        int an = get16(d + 6);
        if (an < 1) continue;
        int o = 12;
        while (o < dmax && d[o]) { if ((d[o] & 0xC0) == 0xC0) { o++; break; } o += d[o] + 1; }
        o++; o += 4;
        for (int a = 0; a < an; a++) {
            if (o + 1 > dmax) break;
            if ((d[o] & 0xC0) == 0xC0) o += 2;
            else { while (o < dmax && d[o]) o += d[o] + 1; o++; }
            if (o + 10 > dmax) break;
            int type = get16(d + o); o += 2; o += 2; o += 4;
            int rdlen = get16(d + o); o += 2;
            if (type == 1 && rdlen == 4 && o + 4 <= dmax) { memcpy(out_ip, d + o, 4); dns_cache_put(host, out_ip); return 0; }
            o += rdlen;
        }
    }
    return -1;
}

static const uint8_t DHCP_MAGIC[4] = { 0x63, 0x82, 0x53, 0x63 };

static void dhcp_send(uint32_t xid, uint8_t mtype, const uint8_t *reqip, const uint8_t *srvid) {
    const uint8_t *me = nic_mac();
    uint8_t pkt[400]; memset(pkt, 0, sizeof pkt);
    memcpy(pkt + 0, BROADCAST, 6); memcpy(pkt + 6, me, 6); put16(pkt + 12, 0x0800);
    uint8_t *ip = pkt + 14, *udp = pkt + 34, *bp = pkt + 42;
    bp[0] = 1; bp[1] = 1; bp[2] = 6; bp[3] = 0;
    bp[4] = xid >> 24; bp[5] = xid >> 16; bp[6] = xid >> 8; bp[7] = (uint8_t)xid;
    put16(bp + 10, 0x8000);
    memcpy(bp + 28, me, 6);
    memcpy(bp + 236, DHCP_MAGIC, 4);
    int o = 240;
    bp[o++] = 53; bp[o++] = 1; bp[o++] = mtype;
    if (mtype == 3) {
        if (reqip) { bp[o++] = 50; bp[o++] = 4; memcpy(bp + o, reqip, 4); o += 4; }
        if (srvid) { bp[o++] = 54; bp[o++] = 4; memcpy(bp + o, srvid, 4); o += 4; }
    }
    bp[o++] = 55; bp[o++] = 3; bp[o++] = 1; bp[o++] = 3; bp[o++] = 6;
    bp[o++] = 0xFF;
    int blen = o;
    put16(udp + 0, 68); put16(udp + 2, 67); put16(udp + 4, (uint16_t)(8 + blen)); put16(udp + 6, 0);
    ip[0] = 0x45; ip[1] = 0; put16(ip + 2, (uint16_t)(20 + 8 + blen)); put16(ip + 4, 0); put16(ip + 6, 0);
    ip[8] = 64; ip[9] = 17; put16(ip + 10, 0);
    memset(ip + 12, 0x00, 4);
    memset(ip + 16, 0xFF, 4);
    put16(ip + 10, inet_checksum(ip, 20));
    nic_send(pkt, 42 + blen);
}

static int dhcp_recv(uint32_t xid, uint64_t ticks, uint8_t *yiaddr,
                     uint8_t *srvid, uint8_t *router, uint8_t *dns) {
    uint8_t buf[1600];
    uint64_t deadline = timer_ticks() + ticks;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof buf, 20, 68);
        if (len < 282) continue;
        if (get16(buf + 12) != 0x0800 || buf[14 + 9] != 17) continue;
        int ihl = (buf[14] & 0x0F) * 4; if (ihl < 20) continue;
        uint8_t *udp = buf + 14 + ihl;
        if (get16(udp + 2) != 68) continue;
        uint8_t *bp = udp + 8;
        int boff = (int)(bp - buf);
        if (boff + 240 > len || bp[0] != 2) continue;
        uint32_t rxid = ((uint32_t)bp[4] << 24) | ((uint32_t)bp[5] << 16) | ((uint32_t)bp[6] << 8) | bp[7];
        if (rxid != xid || memcmp(bp + 236, DHCP_MAGIC, 4) != 0) continue;
        memcpy(yiaddr, bp + 16, 4);
        int mtype = 0, o = 240;
        while (boff + o < len && bp[o] != 0xFF) {
            if (bp[o] == 0) { o++; continue; }
            int t = bp[o++]; if (boff + o >= len) break;
            int l = bp[o++]; if (boff + o + l > len) break;
            if      (t == 53 && l == 1) mtype = bp[o];
            else if (t == 54 && l == 4 && srvid)  memcpy(srvid,  bp + o, 4);
            else if (t == 1  && l >= 4) memcpy(NETMASK, bp + o, 4);
            else if (t == 3  && l >= 4 && router) memcpy(router, bp + o, 4);
            else if (t == 6  && l >= 4 && dns)    memcpy(dns,    bp + o, 4);
            o += l;
        }
        if (mtype) return mtype;
    }
    return 0;
}

int net_dhcp(void) {
    const uint8_t *me = nic_mac();
    uint32_t xid = 0x4f534400u ^ (uint32_t)timer_ticks()
                 ^ ((uint32_t)me[2] << 24) ^ ((uint32_t)me[3] << 16)
                 ^ ((uint32_t)me[4] << 8)  ^ me[5];
    uint8_t yiaddr[4] = {0}, srvid[4] = {0}, router[4] = {0}, dns[4] = {0};

    int got = 0;
    for (int t = 0; t < 4 && !got; t++) {
        dhcp_send(xid, 1, 0, 0);
        if (dhcp_recv(xid, 150, yiaddr, srvid, router, dns) == 2) got = 1;
    }
    if (!got) return -1;

    got = 0;
    for (int t = 0; t < 4 && !got; t++) {
        dhcp_send(xid, 3, yiaddr, srvid);
        int mt = dhcp_recv(xid, 150, yiaddr, srvid, router, dns);
        if (mt == 5) got = 1;
        else if (mt == 6) return -1;
    }
    if (!got) return -1;

    memcpy(OUR_IP, yiaddr, 4);
    if (router[0] | router[1] | router[2] | router[3]) {
        memcpy(GW_IP, router, 4);
    } else {
        GW_IP[0] = yiaddr[0]; GW_IP[1] = yiaddr[1]; GW_IP[2] = yiaddr[2]; GW_IP[3] = 1;
        kprintf("[net] the lease carried NO router option; GUESSING the gateway is "
                "%u.%u.%u.1 (the .1 of our own /24) rather than keeping the SLIRP default\n",
                yiaddr[0], yiaddr[1], yiaddr[2]);
    }
    if (dns[0] | dns[1] | dns[2] | dns[3])             memcpy(DNS_IP, dns, 4);
    g_have_lease = 1;
    kprintf("[net] lease: ip %u.%u.%u.%u/%u.%u.%u.%u  gw %u.%u.%u.%u  dns %u.%u.%u.%u\n",
            OUR_IP[0], OUR_IP[1], OUR_IP[2], OUR_IP[3],
            NETMASK[0], NETMASK[1], NETMASK[2], NETMASK[3],
            GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3],
            DNS_IP[0], DNS_IP[1], DNS_IP[2], DNS_IP[3]);
    return 0;
}

int parse_ipv4(const char *s, uint8_t out[4]) {
    int oct = 0, v = 0, any = 0;
    for (int i = 0; i < 4; i++) out[i] = 0;
    for (;; s++) {
        if (*s >= '0' && *s <= '9') { v = v * 10 + (*s - '0'); any = 1; if (v > 255) return -1; }
        else if (*s == '.' || *s == 0) {
            if (!any || oct > 3) return -1;
            out[oct++] = (uint8_t)v; v = 0; any = 0;
            if (*s == 0) break;
        } else return -1;
    }
    return oct == 4 ? 0 : -1;
}

static void udp_send_to(const uint8_t *dstmac, const uint8_t *dstip,
                        uint16_t sport, uint16_t dport, const uint8_t *payload, int plen) {
    if (plen < 0 || plen > 1400) return;
    const uint8_t *me = nic_mac();
    uint8_t pkt[1500];
    memcpy(pkt + 0, dstmac, 6); memcpy(pkt + 6, me, 6); put16(pkt + 12, 0x0800);
    uint8_t *ip = pkt + 14, *udp = pkt + 34, *pl = pkt + 42;
    static uint16_t g_ip_id;
    ip[0] = 0x45; ip[1] = 0; put16(ip + 2, (uint16_t)(20 + 8 + plen));
    put16(ip + 4, ++g_ip_id); put16(ip + 6, 0);
    ip[8] = 64; ip[9] = 17; put16(ip + 10, 0);
    memcpy(ip + 12, OUR_IP, 4); memcpy(ip + 16, dstip, 4);
    put16(ip + 10, inet_checksum(ip, 20));
    put16(udp + 0, sport); put16(udp + 2, dport); put16(udp + 4, (uint16_t)(8 + plen)); put16(udp + 6, 0);
    for (int i = 0; i < plen; i++) pl[i] = payload[i];
    g_udp_tx_port[g_udp_tx_n % UDP_TX_RING] = sport;
    g_udp_tx_n++;
    int txr = nic_send(pkt, 42 + plen);
    if (txr < 0) {
        g_udp_tx_fail++;
        static int told;
        if (told < 4) { told++;
            kprintf("[udp] TRANSMIT FAILED (%d) for %d bytes %u -> %u.%u.%u.%u:%u\n",
                    txr, plen, sport, dstip[0], dstip[1], dstip[2], dstip[3], dport); }
    }
}

int net_udp_send(const uint8_t dstip[4], uint16_t dport, uint16_t sport,
                 const void *payload, int plen) {
    if (!dstip || plen < 0 || plen > 1400) return -1;
    if (dstip[0] == 127) {
        const uint8_t *me = nic_mac();
        uint8_t pkt[1500];
        memcpy(pkt + 0, me, 6); memcpy(pkt + 6, me, 6); put16(pkt + 12, 0x0800);
        uint8_t *ip = pkt + 14, *udp = pkt + 34, *pl = pkt + 42;
        ip[0] = 0x45; ip[1] = 0; put16(ip + 2, (uint16_t)(20 + 8 + plen)); put16(ip + 4, 0); put16(ip + 6, 0);
        ip[8] = 64; ip[9] = 17; put16(ip + 10, 0);
        memcpy(ip + 12, dstip, 4); memcpy(ip + 16, dstip, 4);
        put16(ip + 10, inet_checksum(ip, 20));
        put16(udp + 0, sport); put16(udp + 2, dport); put16(udp + 4, (uint16_t)(8 + plen)); put16(udp + 6, 0);
        for (int i = 0; i < plen; i++) pl[i] = ((const uint8_t *)payload)[i];
        lo_enqueue(pkt, 42 + plen);
        return 0;
    }
    uint8_t mac[6];
    if (!arp_resolve(next_hop(dstip), mac)) return -1;
    {   static int told;
        if (told < 4) { told++;
            const uint8_t *nh = next_hop(dstip);
            kprintf("[udp] tx %d bytes %u -> %u.%u.%u.%u:%u via %u.%u.%u.%u "
                    "(mac %02x:%02x:%02x:%02x:%02x:%02x)\n",
                    plen, sport, dstip[0], dstip[1], dstip[2], dstip[3], dport,
                    nh[0], nh[1], nh[2], nh[3],
                    mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]); } }
    udp_send_to(mac, dstip, sport, dport, (const uint8_t *)payload, plen);
    return 0;
}

#define UDPQ_N    48
#define UDPQ_MAX  1500
#define UDPQ_TTL  500
static struct {
    uint8_t  buf[UDPQ_MAX];
    int      len;
    uint16_t dport;
    uint8_t  srcip[4];
    uint16_t srcport;
    uint64_t at;
} g_udpq[UDPQ_N];

static uint64_t g_udpq_dwell_max; static uint16_t g_udpq_dwell_port;
static uint64_t g_udpq_slow;
static uint64_t g_udpq_stale;
static uint16_t g_udpq_stale_port;

static void udpq_reap(int i, uint64_t now) {
    if (g_udpq[i].dport >= 1024) {
        g_udpq_stale++; g_udpq_stale_port = g_udpq[i].dport;
        if (g_udpq_stale <= 8)
            kprintf("[udpq] STALE: a %d-byte datagram for port %u aged out after %lu ms with "
                    "nobody left to take it -- the reply arrived, the caller had gone\n",
                    g_udpq[i].len, g_udpq[i].dport,
                    (unsigned long)((now - g_udpq[i].at) * 10));
    }
    g_udpq[i].len = 0;
}

static void park_put(const uint8_t *f, int len);

static void udpq_put_u(const uint8_t *f, int len) {
    int ihl = (f[14] & 0x0F) * 4;
    if (ihl < 20 || len < 14 + ihl + 8) return;
    {
        const uint8_t *dst = f + 14 + 16;
        int mine = (dst[0] == OUR_IP[0] && dst[1] == OUR_IP[1] &&
                    dst[2] == OUR_IP[2] && dst[3] == OUR_IP[3]);
        if (!mine) {
            int bcast_all = (dst[0] == 255 && dst[1] == 255 && dst[2] == 255 && dst[3] == 255);
            int bcast_sub = 1;
            for (int i = 0; i < 4; i++) {
                uint8_t want = (uint8_t)((OUR_IP[i] & NETMASK[i]) | (uint8_t)~NETMASK[i]);
                if (dst[i] != want) { bcast_sub = 0; break; }
            }
            uint16_t dp = get16(f + 14 + ihl + 2);
            if (!((bcast_all || bcast_sub) && (dp == 67 || dp == 68))) {
                g_udpq_foreign++;
                {   static int told;
                    if (told < 10) { told++;
                        kprintf("[udpq] NOT OURS: dst %u.%u.%u.%u port %u (we are %u.%u.%u.%u)\n",
                                dst[0], dst[1], dst[2], dst[3], dp,
                                OUR_IP[0], OUR_IP[1], OUR_IP[2], OUR_IP[3]); } }
                return;
            }
        }
    }
    const uint8_t *udp = f + 14 + ihl;
    int plen = (int)get16(udp + 4) - 8;
    int avail = len - (14 + ihl + 8);
    if (plen < 0) plen = 0;
    if (plen > avail) plen = avail;
    if (plen > UDPQ_MAX) plen = UDPQ_MAX;
    uint64_t now = timer_ticks();
    int slot = -1;
    for (int i = 0; i < UDPQ_N; i++) {
        if (g_udpq[i].len && now - g_udpq[i].at > UDPQ_TTL) udpq_reap(i, now);
        if (!g_udpq[i].len && slot < 0) slot = i;
    }
    if (slot < 0) {
        uint64_t oldest = ~0ull; slot = 0;
        for (int i = 0; i < UDPQ_N; i++) if (g_udpq[i].at < oldest) { oldest = g_udpq[i].at; slot = i; }
        g_udpq_evicted++; g_udpq_evict_port = g_udpq[slot].dport;
        if (g_udpq_evicted <= 8)
            kprintf("[udpq] EVICTED a %d-byte datagram for port %u to make room -- the queue "
                    "holds %d and they were all younger than the TTL\n",
                    g_udpq[slot].len, g_udpq[slot].dport, UDPQ_N);
    }
    for (int i = 0; i < plen; i++) g_udpq[slot].buf[i] = udp[8 + i];
    if (plen == 0) return;
    g_rx_filed++;
    g_udpq[slot].len = plen;
    g_udpq[slot].dport   = get16(udp + 2);
    g_udpq[slot].srcport = get16(udp + 0);
    for (int i = 0; i < 4; i++) g_udpq[slot].srcip[i] = f[14 + 12 + i];
    g_udpq[slot].at      = now;
    g_udpq_recent[g_udpq_recent_n % UDPQ_RECENT] = g_udpq[slot].dport;
    g_udpq_recent_n++;
    if (g_udpq[slot].dport >= 1024) {
        static int told;
        if (told < 10) { told++;
            kprintf("[udpq] FILED: %d bytes from %u.%u.%u.%u:%u -> our port %u (slot %d)\n",
                    plen, g_udpq[slot].srcip[0], g_udpq[slot].srcip[1],
                    g_udpq[slot].srcip[2], g_udpq[slot].srcip[3],
                    g_udpq[slot].srcport, g_udpq[slot].dport, slot); }
    }
}

static void udpq_put(const uint8_t *f, int len) {
    uint64_t fl = udpq_take_lk();
    udpq_put_u(f, len);
    udpq_give_lk(fl);
}

static int udpq_take_u(uint16_t sport, void *buf, int max, uint8_t srcip[4], uint16_t *srcport) {
    uint64_t now = timer_ticks();
    for (int i = 0; i < UDPQ_N; i++) {
        if (!g_udpq[i].len) continue;
        if (now - g_udpq[i].at > UDPQ_TTL) { udpq_reap(i, now); continue; }
        if (g_udpq[i].dport != sport) continue;
        {   uint64_t dwell = now - g_udpq[i].at;
            if (dwell > g_udpq_dwell_max) { g_udpq_dwell_max = dwell; g_udpq_dwell_port = sport; }
            if (dwell > 20) {
                g_udpq_slow++;
                if (g_udpq_slow <= 8)
                    kprintf("[udpq] SLOW: the datagram for port %u sat in our queue %lu ms before "
                            "the guest took it -- that time is OURS, not the network's\n",
                            sport, (unsigned long)(dwell * 10));
            }
        }
        int n = g_udpq[i].len; if (n > max) n = max;
        for (int k = 0; k < n; k++) ((uint8_t *)buf)[k] = g_udpq[i].buf[k];
        if (srcip)   for (int k = 0; k < 4; k++) srcip[k] = g_udpq[i].srcip[k];
        if (srcport) *srcport = g_udpq[i].srcport;
        g_udpq[i].len = 0;
        return n;
    }
    return -1;
}

__attribute__((weak)) uint64_t e1000_rx_dropped(void) { return 0; }
uint64_t net_rx_ring_dropped(void) { return e1000_rx_dropped(); }

uint64_t net_udpq_dwell_ms(void) { return g_udpq_dwell_max * 10; }
uint64_t net_udpq_slow(void)     { return g_udpq_slow; }
uint64_t net_udpq_stale(void)    { return g_udpq_stale; }

static int udpq_take(uint16_t sport, void *buf, int max, uint8_t srcip[4], uint16_t *srcport) {
    uint64_t fl = udpq_take_lk();
    int r = udpq_take_u(sport, buf, max, srcip, srcport);
    udpq_give_lk(fl);
    return r;
}

static uint64_t g_pump_calls, g_pump_frames;
static int udp_pump_once(uint16_t want) {
    uint8_t rb[1600];
    int got = 0;
    g_pump_calls++;
    for (;;) {
        int len = rx_next(rb, sizeof rb);
        if (len < 14) break;
        g_pump_frames++;
        if (get16(rb + 12) != 0x0800) continue;
        if (rb[14 + 9] == 17 && len >= 14 + 20 + 8) {
            int ihl = (rb[14] & 0x0F) * 4;
            if (ihl >= 20 && len >= 14 + ihl + 8) {
                uint16_t d = get16(rb + 14 + ihl + 2);
                udpq_put(rb, len);
                if (d == want) got = 1;
            }
        } else if (rb[14 + 9] == 6) {
            park_put(rb, len);
        } else {
            oring_put(rb, len);
        }
    }
    return got;
}

int net_udp_recv(uint16_t sport, void *buf, int max,
                 uint8_t srcip[4], uint16_t *srcport, int timeout_ms) {
    if (!buf || max <= 0) return -1;
    if (timeout_ms < 0) timeout_ms = 0;
    int n = udpq_take(sport, buf, max, srcip, srcport);
    if (n >= 0) return n;
    udp_pump_once(sport);
    n = udpq_take(sport, buf, max, srcip, srcport);
    if (n >= 0) return n;
    if (timeout_ms == 0) return -1;
    uint64_t deadline = timer_ticks() + (uint64_t)timeout_ms / 10 + 1;
    while (timer_ticks() < deadline) {
        udp_pump_once(sport);
        n = udpq_take(sport, buf, max, srcip, srcport);
        if (n >= 0) return n;
        task_sleep_ms(2);
    }
    return -1;
}

int net_udp_readable(uint16_t sport) {
    uint64_t now = timer_ticks();
    for (int i = 0; i < UDPQ_N; i++)
        if (g_udpq[i].len && now - g_udpq[i].at <= UDPQ_TTL && g_udpq[i].dport == sport) return 1;
    udp_pump_once(sport);
    now = timer_ticks();
    for (int i = 0; i < UDPQ_N; i++)
        if (g_udpq[i].len && now - g_udpq[i].at <= UDPQ_TTL && g_udpq[i].dport == sport) return 1;
    {   static unsigned misses;
        static uint64_t rx0, pf0, fo0;
        if (misses < 400) misses++;
        if (misses == 1) { rx0 = nic_rx_total(); pf0 = g_pump_frames; fo0 = g_udpq_foreign; }
        if (misses == 300) {
            uint64_t rx = nic_rx_total() - rx0, pf = g_pump_frames - pf0;
            kprintf("[udpq] 300 misses on port %u, and in that window: %lu frame(s) came off the "
                    "card, this pump took %lu of them, %lu were addressed to another host; "
                    "%lu went to SOME OTHER consumer; %lu tx failed; %lu ARP request(s) for us "
                    "answered since boot; frames TAKEN %lu, of which %lu were UDP filed for a "
                    "port; UDP queue: %lu datagram(s) EVICTED to make room (last for port %u), "
                    "recently filed for ports %s; UDP addressed to US off the card: "
                    "%lu, for ports %s; %lu DESTROYED by a consumer (last port %u); "
                    "queries SENT from ports %s; the CARD dropped %lu (no descriptor) "
                    "+ %lu (no buffer); %lu datagram(s) went STALE unclaimed (last port %u) "
                    "and %lu were handed over LATE, worst %lu ms (port %u); "
                    "AND %lu FRAME(S) DIED IN OUR OWN SOFTWARE RX RING BECAUSE NO CONSUMER "
                    "DRAINED IT\n",
                    sport, (unsigned long)rx, (unsigned long)pf,
                    (unsigned long)(g_udpq_foreign - fo0),
                    (unsigned long)(rx > pf ? rx - pf : 0),
                    (unsigned long)g_udp_tx_fail, (unsigned long)g_arp_answered,
                    (unsigned long)g_rx_taken, (unsigned long)g_rx_filed,
                    (unsigned long)g_udpq_evicted, g_udpq_evict_port, udpq_recent_str(),
                    (unsigned long)g_udp_ours, udp_ours_str(),
                    (unsigned long)g_udp_dropped, g_udp_drop_port, udp_tx_str(),
                    (unsigned long)e1k_mpc(), (unsigned long)e1k_rnbc(),
                    (unsigned long)g_udpq_stale, g_udpq_stale_port,
                    (unsigned long)g_udpq_slow,
                    (unsigned long)(g_udpq_dwell_max * 10), g_udpq_dwell_port,
                    (unsigned long)net_rx_ring_dropped());
        }
    }
    return 0;
}

long net_udp_nread(uint16_t sport) {
    uint64_t now = timer_ticks();
    for (int pass = 0; pass < 2; pass++) {
        for (int i = 0; i < UDPQ_N; i++) {
            if (!g_udpq[i].len) continue;
            if (now - g_udpq[i].at > UDPQ_TTL + (uint64_t)pass) continue;
            if (g_udpq[i].dport != sport) continue;
            return (long)g_udpq[i].len;
        }
        if (pass == 0) udp_pump_once(sport);
    }
    return 0;
}

int net_raw_send(const void *frame, int len) {
    if (!frame || len < 14 || len > 1514) return -1;
    return nic_send(frame, (uint16_t)len) == 0 ? 0 : -1;
}

int net_raw_recv(void *buf, int max, int timeout_ms) {
    if (!buf || max < 14) return -1;
    if (timeout_ms < 0) timeout_ms = 0;
    uint8_t rb[1600];
    uint64_t deadline = timer_ticks() + (uint64_t)timeout_ms / 10 + 1;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(rb, sizeof(rb), 20, -1);
        if (len < 14) continue;
        if (len > max) len = max;
        for (int i = 0; i < len; i++) ((uint8_t *)buf)[i] = rb[i];
        return len;
    }
    return -1;
}

#define TCPSOCK_N 64
#define TCPSOCK_RX 16384
static struct {
    int used, refs; tcp_conn c;
    int opt_reuseaddr, opt_nodelay, opt_keepalive, opt_rcvtimeo;
    uint8_t  rx[TCPSOCK_RX];
    int      rxhead, rxtail;
    int      nonblock;
    int      eof;
} g_tcpsock[TCPSOCK_N];

static int rxcount(int i) { return g_tcpsock[i].rxhead - g_tcpsock[i].rxtail; }
static int rxspace(int i) { return TCPSOCK_RX - rxcount(i); }
static void rxcompact(int i) {
    int n = rxcount(i);
    for (int k = 0; k < n; k++) g_tcpsock[i].rx[k] = g_tcpsock[i].rx[g_tcpsock[i].rxtail + k];
    g_tcpsock[i].rxtail = 0; g_tcpsock[i].rxhead = n;
}

static int tcpsock_pump(int idx) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return 0;
    if (!g_tcpsock[idx].c.up) return 0;
    if (g_tcpsock[idx].rxtail > 0 && rxspace(idx) < 1600) rxcompact(idx);
    int added = 0;
    for (;;) {
        int space = rxspace(idx);
        if (space <= 0) break;
        long n = tcp_read(&g_tcpsock[idx].c, g_tcpsock[idx].rx + g_tcpsock[idx].rxhead, space, 0);
        if (n <= 0) {
            if (n < 0) g_tcpsock[idx].eof = 1;
            break;
        }
        g_tcpsock[idx].rxhead += (int)n;
        added += (int)n;
    }
    return added;
}

int net_tcp_sock_readable(int idx) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return 0;
    if (rxcount(idx) > 0) return 1;
    tcpsock_pump(idx);
    return rxcount(idx) > 0 || g_tcpsock[idx].eof || !g_tcpsock[idx].c.up;
}
int net_tcp_sock_bufbytes(void) { return TCPSOCK_RX; }
long net_tcp_sock_nread(int idx) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    if (rxcount(idx) == 0) tcpsock_pump(idx);
    return rxcount(idx);
}
int net_tcp_sock_writable(int idx) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return 0;
    return g_tcpsock[idx].c.up ? 1 : 0;
}
int net_tcp_sock_set_nonblock(int idx, int on) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    g_tcpsock[idx].nonblock = on ? 1 : 0;
    return 0;
}

int net_tcp_sock_open(void) {
    for (int i = 0; i < TCPSOCK_N; i++) if (!g_tcpsock[i].used) {
        g_tcpsock[i].used = 1; g_tcpsock[i].refs = 1; g_tcpsock[i].c.up = 0;
        g_tcpsock[i].c.ooo_idx = -1;
        g_tcpsock[i].c.sport = g_tcpsock[i].c.dport = 0;
        for (int k = 0; k < 4; k++) g_tcpsock[i].c.ip[k] = 0;
        g_tcpsock[i].c.errno_hint = 0;
        g_tcpsock[i].opt_reuseaddr = g_tcpsock[i].opt_nodelay = g_tcpsock[i].opt_keepalive = 0;
        g_tcpsock[i].opt_rcvtimeo = 3000;
        g_tcpsock[i].rxhead = g_tcpsock[i].rxtail = 0;
        g_tcpsock[i].nonblock = 0;
        g_tcpsock[i].eof = 0;
        return i;
    }
    return -1;
}
int net_tcp_sock_setopt(int idx, int level, int optname, int val) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    if (level == SOL_SOCKET && optname == SO_REUSEADDR) { g_tcpsock[idx].opt_reuseaddr = val; return 0; }
    if (level == SOL_SOCKET && optname == SO_KEEPALIVE) { g_tcpsock[idx].opt_keepalive = val; return 0; }
    if (level == IPPROTO_TCP && optname == TCP_NODELAY) { g_tcpsock[idx].opt_nodelay   = val; return 0; }
    if (level == SOL_SOCKET && optname == SO_RCVTIMEO)  { g_tcpsock[idx].opt_rcvtimeo  = val; return 0; }
    return -1;
}
int net_tcp_sock_getopt(int idx, int level, int optname, int *val) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    if (level == SOL_SOCKET && optname == SO_REUSEADDR) { *val = g_tcpsock[idx].opt_reuseaddr; return 0; }
    if (level == SOL_SOCKET && optname == SO_KEEPALIVE) { *val = g_tcpsock[idx].opt_keepalive; return 0; }
    if (level == IPPROTO_TCP && optname == TCP_NODELAY) { *val = g_tcpsock[idx].opt_nodelay;   return 0; }
    if (level == SOL_SOCKET && optname == SO_RCVTIMEO)  { *val = g_tcpsock[idx].opt_rcvtimeo;  return 0; }
    if (level == SOL_SOCKET && optname == SO_ERROR) {
        *val = g_tcpsock[idx].c.errno_hint;
        g_tcpsock[idx].c.errno_hint = 0;
        return 0;
    }
    return -1;
}
int net_tcp_sock_getname(int idx, uint8_t out[6]) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    const uint8_t *ip = net_ip();
    for (int i = 0; i < 4; i++) out[i] = ip[i];
    out[4] = (uint8_t)(g_tcpsock[idx].c.sport & 0xFF);
    out[5] = (uint8_t)(g_tcpsock[idx].c.sport >> 8);
    return 0;
}
int net_tcp_sock_getpeer(int idx, uint8_t out[6]) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used || !g_tcpsock[idx].c.up) return -1;
    for (int i = 0; i < 4; i++) out[i] = g_tcpsock[idx].c.ip[i];
    out[4] = (uint8_t)(g_tcpsock[idx].c.dport & 0xFF);
    out[5] = (uint8_t)(g_tcpsock[idx].c.dport >> 8);
    return 0;
}
int net_tcp_sock_connect(int idx, const uint8_t ip[4], uint16_t port) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) {
        kprintf("[tcp] connect REFUSED before any SYN: socket slot %d is not open "
                "(TCPSOCK_N=%d)\n", idx, TCPSOCK_N);
        return -1;
    }
    return tcp_connect(&g_tcpsock[idx].c, ip, port);
}
long net_tcp_sock_send(int idx, const void *buf, int len) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    return tcp_write(&g_tcpsock[idx].c, (const uint8_t *)buf, len);
}
long net_tcp_sock_recv(int idx, void *buf, int max) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return -1;
    if (rxcount(idx) == 0) tcpsock_pump(idx);
    if (rxcount(idx) > 0) {
        int n = rxcount(idx); if (n > max) n = max;
        for (int k = 0; k < n; k++) ((uint8_t *)buf)[k] = g_tcpsock[idx].rx[g_tcpsock[idx].rxtail + k];
        g_tcpsock[idx].rxtail += n;
        if (g_tcpsock[idx].rxtail == g_tcpsock[idx].rxhead) g_tcpsock[idx].rxtail = g_tcpsock[idx].rxhead = 0;
        return n;
    }
    if (g_tcpsock[idx].eof || !g_tcpsock[idx].c.up) return 0;
    if (g_tcpsock[idx].nonblock) return NET_SOCK_EAGAIN;
    uint64_t ms = (uint64_t)g_tcpsock[idx].opt_rcvtimeo;
    uint64_t deadline = timer_ticks() + (ms ? (ms + 9) / 10 : 30000);
    for (;;) {
        if (tcpsock_pump(idx) > 0 || rxcount(idx) > 0) break;
        if (g_tcpsock[idx].eof || !g_tcpsock[idx].c.up) return 0;
        if (timer_ticks() >= deadline) return NET_SOCK_EAGAIN;
        task_sleep_ms(2);
    }
    {
        int n = rxcount(idx); if (n > max) n = max;
        for (int k = 0; k < n; k++) ((uint8_t *)buf)[k] = g_tcpsock[idx].rx[g_tcpsock[idx].rxtail + k];
        g_tcpsock[idx].rxtail += n;
        if (g_tcpsock[idx].rxtail == g_tcpsock[idx].rxhead) g_tcpsock[idx].rxtail = g_tcpsock[idx].rxhead = 0;
        return n;
    }
}
void net_tcp_sock_ref(int idx) { if (idx >= 0 && idx < TCPSOCK_N && g_tcpsock[idx].used) g_tcpsock[idx].refs++; }
void net_tcp_sock_close(int idx) {
    if (idx < 0 || idx >= TCPSOCK_N || !g_tcpsock[idx].used) return;
    if (--g_tcpsock[idx].refs > 0) return;
    tcp_close(&g_tcpsock[idx].c);
    g_tcpsock[idx].used = 0;
}

long net_tftp_get(const char *server_str, const char *filename, void *out, uint32_t max) {
    uint8_t srv[4];
    if (parse_ipv4(server_str, srv) < 0) return -1;
    uint8_t mac[6];
    if (!arp_resolve(next_hop(srv), mac)) return -1;

    const uint16_t myport = 0x8200;
    uint16_t tid = 0;

    uint8_t rrq[256]; int rl = 0;
    rrq[rl++] = 0; rrq[rl++] = 1;
    for (const char *p = filename; *p && rl < 220; p++) rrq[rl++] = (uint8_t)*p;
    rrq[rl++] = 0;
    for (const char *p = "octet"; *p; p++) rrq[rl++] = (uint8_t)*p;
    rrq[rl++] = 0;
    udp_send_to(mac, srv, myport, 69, rrq, rl);

    long total = 0;
    uint16_t expect = 1;
    uint8_t buf[1600];
    int idle = 0;
    for (;;) {
        int len = recv_timeout(buf, sizeof buf, 100, (int)myport);
        if (len <= 0) { if (++idle > 6) return -1; if (tid == 0) udp_send_to(mac, srv, myport, 69, rrq, rl); continue; }
        if (get16(buf + 12) != 0x0800 || buf[14 + 9] != 17) continue;
        int ihl = (buf[14] & 0x0F) * 4; if (ihl < 20) continue;
        uint8_t *udp = buf + 14 + ihl;
        if (get16(udp + 2) != myport) continue;
        int tlen = get16(udp + 4) - 8;
        if (tlen < 4 || 14 + ihl + 8 + tlen > len) continue;
        uint8_t *tp = udp + 8;
        uint16_t op = get16(tp);
        if (op == 5) return -1;
        if (op != 3) continue;
        uint16_t sport = get16(udp + 0);
        if (tid == 0) tid = sport;
        else if (sport != tid) continue;
        uint16_t blk = get16(tp + 2);
        if (blk == expect) {
            int dlen = tlen - 4;
            if ((uint32_t)(total + dlen) > max) return -1;
            for (int i = 0; i < dlen; i++) ((uint8_t *)out)[total + i] = tp[4 + i];
            total += dlen;
            uint8_t ack[4] = { 0, 4, tp[2], tp[3] };
            udp_send_to(mac, srv, myport, tid, ack, 4);
            expect++; idle = 0;
            if (dlen < 512) return total;
        } else {
            uint8_t ack[4] = { 0, 4, tp[2], tp[3] };
            udp_send_to(mac, srv, myport, tid, ack, 4);
        }
    }
}

static void unix_to_rtc(uint64_t u, struct rtc_time *t) {
    t->sec = (int)(u % 60); u /= 60;
    t->min = (int)(u % 60); u /= 60;
    t->hour = (int)(u % 24); u /= 24;
    long z = (long)u + 719468;
    long era = (z >= 0 ? z : z - 146096) / 146097;
    unsigned doe = (unsigned)(z - era * 146097);
    unsigned yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365;
    long y = (long)yoe + era * 400;
    unsigned doy = doe - (365*yoe + yoe/4 - yoe/100);
    unsigned mp = (5*doy + 2)/153;
    unsigned d  = doy - (153*mp + 2)/5 + 1;
    unsigned m  = mp < 10 ? mp + 3 : mp - 9;
    t->year = (int)(y + (m <= 2)); t->month = (int)m; t->day = (int)d;
}

int net_sntp(void) {
    uint8_t srv[4];
    if (dns_resolve("pool.ntp.org", srv) != 0) return -1;
    uint8_t mac[6];
    if (!arp_resolve(GW_IP, mac)) return -1;

    const uint16_t myport = 0x8300;
    uint8_t pkt[48]; for (int i = 0; i < 48; i++) pkt[i] = 0;
    pkt[0] = 0x23;
    udp_send_to(mac, srv, myport, 123, pkt, 48);

    uint8_t buf[1600];
    uint64_t deadline = timer_ticks() + 400;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof buf, 50, (int)myport);
        if (len < 14 + 20 + 8 + 48) continue;
        if (get16(buf + 12) != 0x0800 || buf[14 + 9] != 17) continue;
        int ihl = (buf[14] & 0x0F) * 4; if (ihl < 20) continue;
        uint8_t *udp = buf + 14 + ihl;
        if (get16(udp + 2) != myport) continue;
        uint8_t *ntp = udp + 8;
        uint32_t secs = ((uint32_t)ntp[40] << 24) | ((uint32_t)ntp[41] << 16)
                      | ((uint32_t)ntp[42] << 8)  | (uint32_t)ntp[43];
        if (secs < 2208988800u) continue;
        struct rtc_time t;
        unix_to_rtc((uint64_t)secs - 2208988800ull, &t);
        rtc_set(&t);
        return 0;
    }
    return -1;
}

#define TCP_FIN 0x01
#define TCP_SYN 0x02
#define TCP_RST 0x04
#define TCP_PSH 0x08
#define TCP_ACK 0x10

#define SA_RING 96
static struct { uint16_t port; uint8_t hop; } g_sa[SA_RING];
static unsigned g_sa_n;
static uint64_t g_sa_hits[3];
static void synack_trace(int hop, const uint8_t *f, int len) {
    if (len < 34 || get16(f + 12) != 0x0800 || f[14 + 9] != 6) return;
    int ihl = (f[14] & 0x0F) * 4;
    if (ihl < 20 || 14 + ihl + 20 > len) return;
    const uint8_t *t = f + 14 + ihl;
    if (!((t[13] & TCP_SYN) && (t[13] & TCP_ACK))) return;
    g_sa_hits[hop]++;
    g_sa[g_sa_n % SA_RING].port = get16(t + 2);
    g_sa[g_sa_n % SA_RING].hop  = (uint8_t)hop;
    g_sa_n++;
}
static int sa_saw(int hop, uint16_t port) {
    unsigned n = g_sa_n < SA_RING ? g_sa_n : SA_RING;
    for (unsigned i = 0; i < n; i++) {
        unsigned k = (g_sa_n - 1 - i) % SA_RING;
        if (g_sa[k].hop == (uint8_t)hop && g_sa[k].port == port) return 1;
    }
    return 0;
}

static void put32(uint8_t *p, uint32_t v) { p[0]=v>>24; p[1]=v>>16; p[2]=v>>8; p[3]=v; }
static uint32_t get32(const uint8_t *p) { return (uint32_t)p[0]<<24|(uint32_t)p[1]<<16|(uint32_t)p[2]<<8|p[3]; }

static uint16_t l4_checksum(const uint8_t *sip, const uint8_t *dip,
                            uint8_t proto, const uint8_t *seg, int len) {
    uint32_t sum = 0;
    sum += sip[0]<<8|sip[1]; sum += sip[2]<<8|sip[3];
    sum += dip[0]<<8|dip[1]; sum += dip[2]<<8|dip[3];
    sum += proto;
    sum += len;
    for (int i = 0; i + 1 < len; i += 2) sum += seg[i]<<8|seg[i+1];
    if (len & 1) sum += seg[len-1]<<8;
    while (sum >> 16) sum = (sum & 0xFFFF) + (sum >> 16);
    return (uint16_t)~sum;
}

static uint16_t g_ipid = 0x100;

static void tcp_send_seg(const uint8_t *dmac, const uint8_t *dip,
                         uint16_t sport, uint16_t dport,
                         uint32_t seq, uint32_t ack, uint8_t flags,
                         const uint8_t *data, int dlen) {
    uint8_t pkt[1600];
    const uint8_t *me = nic_mac();
    memcpy(pkt + 0, dmac, 6); memcpy(pkt + 6, me, 6); put16(pkt + 12, 0x0800);
    uint8_t *ip = pkt + 14, *tcp = pkt + 34;

    put16(tcp + 0, sport); put16(tcp + 2, dport);
    put32(tcp + 4, seq);   put32(tcp + 8, ack);
    int optlen = 0;
    if ((flags & TCP_SYN) && dlen == 0) {
        tcp[20] = 2; tcp[21] = 4; put16(tcp + 22, 1460);
        optlen = 4;
    }
    tcp[12] = (uint8_t)(((20 + optlen) / 4) << 4);
    tcp[13] = flags;
    put16(tcp + 14, 32768);
    put16(tcp + 16, 0);
    put16(tcp + 18, 0);
    if (dlen > 0) memcpy(tcp + 20 + optlen, data, dlen);
    int tcplen = 20 + optlen + dlen;
    put16(tcp + 16, l4_checksum(OUR_IP, dip, 6, tcp, tcplen));

    ip[0] = 0x45; ip[1] = 0; put16(ip + 2, 20 + tcplen);
    put16(ip + 4, g_ipid++); put16(ip + 6, 0x4000 ); ip[8] = 64; ip[9] = 6;
    put16(ip + 10, 0); memcpy(ip + 12, OUR_IP, 4); memcpy(ip + 16, dip, 4);
    put16(ip + 10, inet_checksum(ip, 20));

    nic_send(pkt, 34 + tcplen);
}

#define PARK_N    256
#define PARK_MAX  1600
#define PARK_TTL  200
static struct {
    uint8_t  buf[PARK_MAX];
    int      len;
    uint64_t at;
} g_park[PARK_N];

static int park_matches(const uint8_t *f, int len, const uint8_t *dip,
                        uint16_t sport, uint16_t dport) {
    if (len < 34) return 0;
    if (get16(f + 12) != 0x0800 || f[14 + 9] != 6) return 0;
    if (memcmp(f + 26, dip, 4) != 0) return 0;
    int ihl = (f[14] & 0x0F) * 4;
    if (ihl < 20 || 14 + ihl + 20 > len) return 0;
    const uint8_t *t = f + 14 + ihl;
    return get16(t + 0) == dport && get16(t + 2) == sport;
}

uint64_t g_park_evicted;
static void park_put(const uint8_t *f, int len) {
    if (len <= 0 || len > PARK_MAX) return;
    uint64_t pfl = park_take_lk();
    uint64_t now = timer_ticks();
    int slot = -1, evicted = 0;
    for (int i = 0; i < PARK_N; i++) {
        if (g_park[i].len && now - g_park[i].at > PARK_TTL) g_park[i].len = 0;
        if (!g_park[i].len && slot < 0) slot = i;
    }
    if (slot < 0) {
        g_park_evicted++;
        evicted = 1;
        uint64_t oldest = ~0ull; slot = -1;
        for (int i = 0; i < PARK_N; i++) {
            if (!g_park[i].len) continue;
            const uint8_t *f = g_park[i].buf;
            int ihl = (f[14] & 0x0F) * 4;
            int handshake = 0;
            if (ihl >= 20 && 14 + ihl + 20 <= g_park[i].len) {
                uint8_t fl = f[14 + ihl + 13];
                handshake = (fl & TCP_SYN) && (fl & TCP_ACK);
            }
            if (handshake) continue;
            if (g_park[i].at < oldest) { oldest = g_park[i].at; slot = i; }
        }
        if (slot < 0) {
            oldest = ~0ull; slot = 0;
            for (int i = 0; i < PARK_N; i++)
                if (g_park[i].at < oldest) { oldest = g_park[i].at; slot = i; }
        }
    }
    synack_trace(SA_PARK, f, len);
    memcpy(g_park[slot].buf, f, (size_t)len);
    g_park[slot].len = len;
    g_park[slot].at  = now;
    uint64_t ev = g_park_evicted;
    park_give_lk(pfl);
    if (evicted && (ev == 1 || ev == 10 || ev == 100 || ev == 1000 || (ev % 5000) == 0))
        kprintf("[park] ** the TCP park ring is FULL: %lu segment(s) evicted "
                "(%d slots). An evicted SYN-ACK is a connection that cannot "
                "be opened. **\n", (unsigned long)ev, PARK_N);
}

static int park_take(uint8_t *buf, int max, const uint8_t *dip,
                     uint16_t sport, uint16_t dport) {
    uint64_t pfl = park_take_lk();
    uint64_t now = timer_ticks();
    for (int i = 0; i < PARK_N; i++) {
        if (!g_park[i].len) continue;
        if (now - g_park[i].at > PARK_TTL) { g_park[i].len = 0; continue; }
        if (!park_matches(g_park[i].buf, g_park[i].len, dip, sport, dport)) continue;
        int n = g_park[i].len; if (n > max) n = max;
        memcpy(buf, g_park[i].buf, (size_t)n);
        g_park[i].len = 0;
        park_give_lk(pfl);
        synack_trace(SA_TAKE, buf, n);
        return n;
    }
    park_give_lk(pfl);
    return 0;
}

static int tcp_recv_seg(uint8_t *buf, int max, const uint8_t *dip,
                        uint16_t sport, uint16_t dport, uint64_t ticks,
                        uint8_t **tcp_out, int *dlen_out) {
    uint64_t deadline = timer_ticks() + ticks;
    for (;;) {
        int len = park_take(buf, max, dip, sport, dport);
        if (len == 0) {
            if (ticks == 0) {
                len = rx_next(buf, max);
                if (len <= 0) return 0;
            } else {
                if (timer_ticks() >= deadline) return 0;
                len = rx_next(buf, max);
            }
            if (len < 34) continue;
            if (get16(buf + 12) != 0x0800 || buf[14 + 9] != 6) { net_rx_file_foreign(buf, len, 1); continue; }
            if (!park_matches(buf, len, dip, sport, dport)) { park_put(buf, len); continue; }
        }
        if (memcmp(buf + 26, dip, 4) != 0) continue;
        int ihl = (buf[14] & 0x0F) * 4;
        if (ihl < 20 || 14 + ihl + 20 > len) continue;
        uint8_t *tcp = buf + 14 + ihl;
        if (get16(tcp + 0) != dport || get16(tcp + 2) != sport) continue;
        int thl = (tcp[12] >> 4) * 4;
        if (thl < 20 || 14 + ihl + thl > len) continue;
        int iptotal = get16(buf + 16);
        if (iptotal > len - 14) iptotal = len - 14;
        int dlen = iptotal - ihl - thl;
        if (dlen < 0) dlen = 0;
        *tcp_out = tcp;
        *dlen_out = dlen;
        return 1;
    }
}

static int ooo_claim(void);
static int ooo_slots(void);
static void tcp_snd_open(int idx, uint32_t isn, uint32_t peer_wnd);

int tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port) {
    memset(c, 0, sizeof(*c));
    c->ooo_idx = -1;
    memcpy(c->ip, ip, 4);
    if (!arp_resolve(GW_IP, c->gw)) {
        static unsigned long nfail;
        nfail++;
        if (nfail <= 8 || (nfail % 50) == 0)
            kprintf("[tcp] connect %u.%u.%u.%u:%u ABANDONED BEFORE THE FIRST SYN: could not "
                    "ARP the gateway %u.%u.%u.%u in 2 s (%lu-th time). No SYN was ever sent, "
                    "so this failure is invisible on the wire.\n",
                    ip[0], ip[1], ip[2], ip[3], port,
                    GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3], nfail);
        c->errno_hint = ENETUNREACH; return -1;
    }
    c->dport = port;
    static uint32_t conn_ctr = 0; conn_ctr++;
    c->sport = (uint16_t)(40000 + ((timer_ticks() + conn_ctr * 2179u) & 0x3FFF));
    c->myseq = ((uint32_t)(timer_ticks() * 2654435761u) ^ (conn_ctr * 0x9E3779B9u)) | 1;
    uint8_t buf[1600];
    int saw_any = 0, saw_synack = 0, saw_badack = 0, saw_rst = 0;
    for (int attempt = 0; attempt < 4; attempt++) {
        tcp_send_seg(c->gw, c->ip, c->sport, port, c->myseq, 0, TCP_SYN, 0, 0);
        uint8_t *tcp; int dlen;
        uint64_t deadline = timer_ticks() + 120;
        while (timer_ticks() < deadline) {
            if (!tcp_recv_seg(buf, sizeof(buf), c->ip, c->sport, port, 30, &tcp, &dlen)) continue;
            uint8_t fl = tcp[13];
            saw_any++;
            if (fl & TCP_RST) saw_rst++;
            if ((fl & TCP_SYN) && (fl & TCP_ACK)) {
                saw_synack++;
                if (get32(tcp + 8) != c->myseq + 1) saw_badack++;
            }
            if (fl & TCP_RST) { c->errno_hint = ECONNREFUSED; return -1; }
            if ((fl & TCP_SYN) && (fl & TCP_ACK) && get32(tcp + 8) == c->myseq + 1) {
                c->theirseq = get32(tcp + 4) + 1;
                c->myseq += 1;
                c->ooo_idx = ooo_claim();
                if (c->ooo_idx < 0) {
                    tcp_send_seg(c->gw, c->ip, c->sport, port, c->myseq, c->theirseq, TCP_RST | TCP_ACK, 0, 0);
                    static int told;
                    if (told++ < 4)
                        kprintf("[tcp] connect %u.%u.%u.%u:%u REFUSED locally: all %d connection slots "
                                "are in use, and a connection without one would not be reliable\n",
                                c->ip[0], c->ip[1], c->ip[2], c->ip[3], port, ooo_slots());
                    c->errno_hint = ENOBUFS;
                    return -1;
                }
                tcp_send_seg(c->gw, c->ip, c->sport, port, c->myseq, c->theirseq, TCP_ACK, 0, 0);
                c->up = 1;
                tcp_snd_open(c->ooo_idx, c->myseq, get16(tcp + 14));
                return 0;
            }
        }
    }
    {   static int told;
        if (told < 12) { told++;
            kprintf("[tcp] connect %u.%u.%u.%u:%u FAILED after 4 SYNs (sport %u): "
                    "%d segment(s) matched this 4-tuple, %d were SYN|ACK, %d of those had "
                    "the WRONG ack number, %d RST -- %s\n",
                    c->ip[0], c->ip[1], c->ip[2], c->ip[3], port, c->sport,
                    saw_any, saw_synack, saw_badack, saw_rst,
                    saw_any == 0 ? "NOTHING came back: the SYN or the reply is being lost"
                    : saw_synack == 0 ? "traffic arrived but no SYN|ACK among it"
                    : "a SYN|ACK arrived and was REJECTED -- look at the ack number");
            kprintf("[tcp]   a SYN|ACK for port %u reached: card=%s park=%s take=%s"
                    "  (totals card=%lu park=%lu take=%lu)\n", c->sport,
                    sa_saw(SA_CARD, c->sport) ? "YES" : "no",
                    sa_saw(SA_PARK, c->sport) ? "YES" : "no",
                    sa_saw(SA_TAKE, c->sport) ? "YES" : "no",
                    (unsigned long)g_sa_hits[SA_CARD], (unsigned long)g_sa_hits[SA_PARK],
                    (unsigned long)g_sa_hits[SA_TAKE]); }
    }
    c->errno_hint = ETIMEDOUT;
    return -1;
}

static int park_take_syn(uint16_t lport, uint8_t *buf, int max) {
    uint64_t pfl = park_take_lk();
    uint64_t now = timer_ticks();
    for (int i = 0; i < PARK_N; i++) {
        if (!g_park[i].len) continue;
        if (now - g_park[i].at > PARK_TTL) { g_park[i].len = 0; continue; }
        const uint8_t *f = g_park[i].buf;
        int flen = g_park[i].len;
        if (flen < 34 || get16(f + 12) != 0x0800 || f[14 + 9] != 6) continue;
        int ihl = (f[14] & 0x0F) * 4;
        if (ihl < 20 || 14 + ihl + 20 > flen) continue;
        const uint8_t *t = f + 14 + ihl;
        if (get16(t + 2) != lport || !(t[13] & TCP_SYN) || (t[13] & TCP_ACK)) continue;
        int n = flen < max ? flen : max;
        memcpy(buf, f, (size_t)n);
        g_park[i].len = 0;
        park_give_lk(pfl);
        return n;
    }
    park_give_lk(pfl);
    return 0;
}

static int srv_rx(uint8_t *buf, int max, uint16_t port, uint16_t cport,
                  const uint8_t *cip, uint64_t deadline, uint8_t **tcp_out, int *dlen_out) {
    while (timer_ticks() < deadline) {
        int len = cport ? 0 : park_take_syn(port, buf, max);
        if (len <= 0) len = rx_next(buf, max);
        if (len < 34) {
            uint64_t fl; __asm__ volatile("pushfq; pop %0" : "=r"(fl));
            if (fl & (1u << 9)) __asm__ volatile("hlt"); else __asm__ volatile("pause");
            continue;
        }
        if (arp_maybe_reply(buf, len)) continue;
        if (get16(buf + 12) != 0x0800 || buf[14 + 9] != 6) { net_rx_file_foreign(buf, len, 1); continue; }
        int ihl = (buf[14] & 0x0F) * 4;
        if (ihl < 20 || 14 + ihl + 20 > len) continue;
        uint8_t *tcp = buf + 14 + ihl;
        if (get16(tcp + 2) != port) { park_put(buf, len); continue; }
        int other_peer = (cport && get16(tcp + 0) != cport) || (cip && memcmp(buf + 26, cip, 4) != 0);
        if (other_peer) {
            if ((tcp[13] & TCP_SYN) && !(tcp[13] & TCP_ACK)) park_put(buf, len);
            continue;
        }
        int thl = (tcp[12] >> 4) * 4;
        if (thl < 20 || 14 + ihl + thl > len) continue;
        int iptotal = get16(buf + 16);
        if (iptotal > len - 14) iptotal = len - 14;
        int dlen = iptotal - ihl - thl; if (dlen < 0) dlen = 0;
        *tcp_out = tcp; *dlen_out = dlen;
        return len;
    }
    return 0;
}

static struct { uint8_t cmac[6], cip[4]; uint16_t cport, lport; uint32_t our_seq, their_seq; int active; int peer_fin; } g_srvconn;

static void srv_announce(uint16_t port) {
    static uint16_t announced[8]; static int nann;
    for (int i = 0; i < nann; i++) if (announced[i] == port) return;
    if (nann < 8) announced[nann++] = port;
    kprintf("[net] tcp listening on port %u (server app is up)\n", (unsigned)port);
}

int net_tcp_accept(uint16_t port, uint8_t *reqbuf, int reqmax, uint64_t timeout_ticks) {
    uint8_t buf[1600], *tcp; int dlen;
    uint8_t cmac[6], cip[4]; uint16_t cport;
    uint32_t their_seq, our_seq;
    srv_announce(port);
    g_srvconn.active = 0;
    uint64_t deadline = timer_ticks() + timeout_ticks;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, port, 0, 0, deadline, &tcp, &dlen)) return -1;
        if ((tcp[13] & TCP_SYN) && !(tcp[13] & TCP_ACK)) break;
    }
    memcpy(cmac, buf + 6, 6); memcpy(cip, buf + 26, 4);
    cport = get16(tcp + 0);
    their_seq = get32(tcp + 4) + 1;
    our_seq = ((uint32_t)(timer_ticks() * 2654435761u)) | 1;
    tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_SYN | TCP_ACK, 0, 0);
    our_seq += 1;
    int reqlen = 0;
    uint64_t hdl = timer_ticks() + 200;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, port, cport, cip, hdl, &tcp, &dlen)) return -1;
        if (tcp[13] & TCP_RST) return -1;
        int thl = (tcp[12] >> 4) * 4;
        if (dlen > 0 && get32(tcp + 4) == their_seq) {
            int copy = dlen < reqmax ? dlen : reqmax;
            for (int i = 0; i < copy; i++) reqbuf[i] = tcp[thl + i];
            reqlen = copy;
            their_seq += dlen;
            tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_ACK, 0, 0);
            break;
        }
    }
    memcpy(g_srvconn.cmac, cmac, 6); memcpy(g_srvconn.cip, cip, 4);
    g_srvconn.cport = cport; g_srvconn.lport = port;
    g_srvconn.our_seq = our_seq; g_srvconn.their_seq = their_seq; g_srvconn.active = 1; g_srvconn.peer_fin = 0;
    return reqlen;
}

int net_tcp_respond(const uint8_t *resp, int resp_len) {
    if (!g_srvconn.active) return -1;
    uint8_t buf[1600], *tcp; int dlen;
    uint8_t *cmac = g_srvconn.cmac, *cip = g_srvconn.cip;
    uint16_t cport = g_srvconn.cport, port = g_srvconn.lport;
    uint32_t our_seq = g_srvconn.our_seq, their_seq = g_srvconn.their_seq;
    for (int off = 0; off < resp_len; ) {
        int chunk = resp_len - off; if (chunk > 1400) chunk = 1400;
        tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_PSH | TCP_ACK, resp + off, chunk);
        our_seq += chunk; off += chunk;
    }
    tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_FIN | TCP_ACK, 0, 0);
    our_seq += 1;
    uint64_t fdl = timer_ticks() + 50;
    while (srv_rx(buf, sizeof buf, port, cport, cip, fdl, &tcp, &dlen)) {
        if (tcp[13] & TCP_FIN) {
            tcp_send_seg(cmac, cip, port, cport, our_seq, get32(tcp + 4) + 1, TCP_ACK, 0, 0);
            break;
        }
    }
    g_srvconn.active = 0;
    return 0;
}

int net_tcp_accept_ready(uint16_t port) {
    if (g_srvconn.active && g_srvconn.lport == port) return 1;
    return net_tcp_accept_open(port, 1) == 0;
}
int net_tcp_accept_readable(void) {
    if (!g_srvconn.active) return 0;
    if (g_srvconn.peer_fin) return 1;
    uint8_t buf[1600], *tcp; int dlen;
    if (!srv_rx(buf, sizeof buf, g_srvconn.lport, g_srvconn.cport, g_srvconn.cip,
                timer_ticks(), &tcp, &dlen)) return 0;
    return dlen > 0 || (tcp[13] & (TCP_FIN | TCP_RST)) ? 1 : 0;
}

int net_tcp_accept_open(uint16_t port, uint64_t timeout_ticks) {
    uint8_t buf[1600], *tcp; int dlen;
    srv_announce(port);
    uint8_t cmac[6], cip[4]; uint16_t cport;
    uint32_t their_seq, our_seq;
    g_srvconn.active = 0;
    uint64_t deadline = timer_ticks() + timeout_ticks;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, port, 0, 0, deadline, &tcp, &dlen)) return -1;
        if ((tcp[13] & TCP_SYN) && !(tcp[13] & TCP_ACK)) break;
    }
    memcpy(cmac, buf + 6, 6); memcpy(cip, buf + 26, 4);
    cport = get16(tcp + 0);
    their_seq = get32(tcp + 4) + 1;
    our_seq = ((uint32_t)(timer_ticks() * 2654435761u)) | 1;
    tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_SYN | TCP_ACK, 0, 0);
    our_seq += 1;
    memcpy(g_srvconn.cmac, cmac, 6); memcpy(g_srvconn.cip, cip, 4);
    g_srvconn.cport = cport; g_srvconn.lport = port;
    g_srvconn.our_seq = our_seq; g_srvconn.their_seq = their_seq; g_srvconn.active = 1; g_srvconn.peer_fin = 0;
    return 0;
}

long net_tcp_accept_recv(uint8_t *out, int max, uint64_t timeout_ticks) {
    if (!g_srvconn.active) return -1;
    if (g_srvconn.peer_fin) return -1;
    uint8_t buf[1600], *tcp; int dlen;
    uint64_t deadline = timer_ticks() + timeout_ticks;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, g_srvconn.lport, g_srvconn.cport, g_srvconn.cip,
                    deadline, &tcp, &dlen))
            return 0;
        if (tcp[13] & TCP_RST) { g_srvconn.active = 0; return -1; }
        int thl = (tcp[12] >> 4) * 4;
        if (tcp[13] & TCP_FIN) {
            int copy = 0;
            if (dlen > 0 && get32(tcp + 4) == g_srvconn.their_seq) {
                copy = dlen < max ? dlen : max;
                memcpy(out, tcp + thl, copy);
            }
            g_srvconn.their_seq += dlen + 1;
            tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                         g_srvconn.our_seq, g_srvconn.their_seq, TCP_ACK, 0, 0);
            g_srvconn.peer_fin = 1;
            return copy > 0 ? copy : -1;
        }
        if (dlen <= 0 || get32(tcp + 4) != g_srvconn.their_seq) continue;
        int copy = dlen < max ? dlen : max;
        memcpy(out, tcp + thl, copy);
        g_srvconn.their_seq += dlen;
        tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                     g_srvconn.our_seq, g_srvconn.their_seq, TCP_ACK, 0, 0);
        return copy;
    }
}

int net_tcp_accept_send(const uint8_t *data, int len) {
    if (!g_srvconn.active) return -1;
    for (int off = 0; off < len; ) {
        int chunk = len - off; if (chunk > 1400) chunk = 1400;
        tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                     g_srvconn.our_seq, g_srvconn.their_seq, TCP_PSH | TCP_ACK,
                     data + off, chunk);
        g_srvconn.our_seq += chunk; off += chunk;
    }
    return len;
}

void net_tcp_accept_close(void) {
    if (!g_srvconn.active) return;
    tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                 g_srvconn.our_seq, g_srvconn.their_seq, TCP_FIN | TCP_ACK, 0, 0);
    g_srvconn.our_seq += 1;
    g_srvconn.active = 0;
}

static int ci_find_hdr(const char *buf, const char *name, char *val, int valmax) {
    for (const char *p = buf; *p; p++) {
        const char *a = p, *b = name; int m = 1;
        while (*b) { char ca = *a, cb = *b; if (ca>='A'&&ca<='Z') ca+=32; if (cb>='A'&&cb<='Z') cb+=32; if (ca!=cb){m=0;break;} a++; b++; }
        if (!m) continue;
        while (*a == ' ' || *a == ':') a++;
        int i = 0; while (*a && *a != '\r' && *a != '\n' && i < valmax-1) val[i++] = *a++;
        val[i] = 0; return i;
    }
    return 0;
}
int ws_serve(uint16_t port, char *lastmsg, int lastmax, int *nframes) {
    if (nframes) *nframes = 0;
    static uint8_t req[2048];
    int reqlen = net_tcp_accept(port, req, sizeof req - 1, 6000);
    if (reqlen < 0) return -1;
    req[reqlen] = 0;

    char key[96];
    if (!ci_find_hdr((const char *)req, "sec-websocket-key:", key, sizeof key)) {
        const char *no = "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nnot a WebSocket upgrade\n";
        net_tcp_respond((const uint8_t *)no, (int)strlen(no));
        return -1;
    }
    char cat[160]; int cl = 0;
    for (const char *s = key; *s && cl < 120; s++) cat[cl++] = *s;
    for (const char *s = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"; *s && cl < 158; s++) cat[cl++] = *s;
    uint8_t dg[20]; sha1_hash((const uint8_t *)cat, (size_t)cl, dg);
    char accept[32]; ws_base64(dg, 20, accept);

    char resp[256]; int rl = 0;
    const char *parts[] = { "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                            "Connection: Upgrade\r\nSec-WebSocket-Accept: ", accept, "\r\n\r\n" };
    for (unsigned k = 0; k < 3; k++) for (const char *s = parts[k]; *s && rl < (int)sizeof resp; s++) resp[rl++] = *s;
    tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                 g_srvconn.our_seq, g_srvconn.their_seq, TCP_PSH | TCP_ACK, (uint8_t *)resp, rl);
    g_srvconn.our_seq += rl;

    static uint8_t rbuf[8192], of[8300], payload[8192];
    int rn = 0, frames = 0, closing = 0;
    uint8_t buf[1600], *tcp; int dlen;
    uint64_t budget = timer_ticks() + 6000;
    while (!closing && timer_ticks() < budget) {
        if (!srv_rx(buf, sizeof buf, g_srvconn.lport, g_srvconn.cport, g_srvconn.cip,
                    timer_ticks() + 100, &tcp, &dlen)) continue;
        if (tcp[13] & TCP_RST) break;
        int thl = (tcp[12] >> 4) * 4;
        if (tcp[13] & TCP_FIN) { g_srvconn.their_seq += dlen + 1;
            tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                         g_srvconn.our_seq, g_srvconn.their_seq, TCP_ACK, 0, 0);
            closing = 1; break;
        }
        if (dlen <= 0 || get32(tcp + 4) != g_srvconn.their_seq) continue;
        if (rn + dlen <= (int)sizeof rbuf) { memcpy(rbuf + rn, tcp + thl, dlen); rn += dlen; }
        g_srvconn.their_seq += dlen;
        tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                     g_srvconn.our_seq, g_srvconn.their_seq, TCP_ACK, 0, 0);
        int fin, op; uint64_t pl; size_t used; int r;
        while ((r = ws_parse_frame(rbuf, (size_t)rn, &fin, &op, payload, sizeof payload - 1, &pl, &used)) == 1) {
            if (op == WS_OP_CLOSE) { closing = 1; }
            else if (op == WS_OP_TEXT || op == WS_OP_BIN) {
                long ol = ws_build_server_frame((uint8_t)op, payload, pl, of, sizeof of);
                if (ol > 0) {
                    tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                                 g_srvconn.our_seq, g_srvconn.their_seq, TCP_PSH | TCP_ACK, of, (int)ol);
                    g_srvconn.our_seq += ol;
                }
                frames++;
                if (lastmsg && lastmax > 0) { int c = pl < (uint64_t)(lastmax - 1) ? (int)pl : lastmax - 1; memcpy(lastmsg, payload, c); lastmsg[c] = 0; }
            }
            memmove(rbuf, rbuf + used, (size_t)rn - used); rn -= (int)used;
            if (closing) break;
        }
        if (r == -1) break;
    }
    uint8_t cf[4]; long cfl = ws_build_server_frame(WS_OP_CLOSE, (const uint8_t *)"", 0, cf, sizeof cf);
    if (cfl > 0) { tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                                g_srvconn.our_seq, g_srvconn.their_seq, TCP_PSH | TCP_ACK, cf, (int)cfl); g_srvconn.our_seq += cfl; }
    tcp_send_seg(g_srvconn.cmac, g_srvconn.cip, g_srvconn.lport, g_srvconn.cport,
                 g_srvconn.our_seq, g_srvconn.their_seq, TCP_FIN | TCP_ACK, 0, 0);
    g_srvconn.our_seq += 1;
    g_srvconn.active = 0;
    if (nframes) *nframes = frames;
    return frames;
}

int net_tcp_serve(uint16_t port, const uint8_t *resp, int resp_len,
                  uint8_t *reqbuf, int reqmax, uint64_t timeout_ticks) {
    uint8_t buf[1600], *tcp; int dlen;
    uint8_t cmac[6], cip[4]; uint16_t cport;
    uint32_t their_seq, our_seq;

    uint64_t deadline = timer_ticks() + timeout_ticks;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, port, 0, 0, deadline, &tcp, &dlen)) return -1;
        if ((tcp[13] & TCP_SYN) && !(tcp[13] & TCP_ACK)) break;
    }
    memcpy(cmac, buf + 6, 6); memcpy(cip, buf + 26, 4);
    cport = get16(tcp + 0);
    their_seq = get32(tcp + 4) + 1;

    our_seq = ((uint32_t)(timer_ticks() * 2654435761u)) | 1;
    tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_SYN | TCP_ACK, 0, 0);
    our_seq += 1;

    int reqlen = 0;
    uint64_t hdl = timer_ticks() + 200;
    for (;;) {
        if (!srv_rx(buf, sizeof buf, port, cport, cip, hdl, &tcp, &dlen)) return -1;
        if (tcp[13] & TCP_RST) return -1;
        int thl = (tcp[12] >> 4) * 4;
        if (dlen > 0 && get32(tcp + 4) == their_seq) {
            int copy = dlen < reqmax ? dlen : reqmax;
            for (int i = 0; i < copy; i++) reqbuf[i] = tcp[thl + i];
            reqlen = copy;
            their_seq += dlen;
            tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_ACK, 0, 0);
            break;
        }
    }

    for (int off = 0; off < resp_len; ) {
        int chunk = resp_len - off; if (chunk > 1400) chunk = 1400;
        tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_PSH | TCP_ACK, resp + off, chunk);
        our_seq += chunk; off += chunk;
    }

    tcp_send_seg(cmac, cip, port, cport, our_seq, their_seq, TCP_FIN | TCP_ACK, 0, 0);
    our_seq += 1;
    uint64_t fdl = timer_ticks() + 50;
    while (srv_rx(buf, sizeof buf, port, cport, cip, fdl, &tcp, &dlen)) {
        if (tcp[13] & TCP_FIN) {
            tcp_send_seg(cmac, cip, port, cport, our_seq, get32(tcp + 4) + 1, TCP_ACK, 0, 0);
            break;
        }
    }
    return reqlen;
}

#define OOO_CAP (96 * 1024)
#define OOO_N   24

#define TCP_MSS   1400
#define SND_CAP   (32 * 1024)
#define RTO_MIN   30
#define RTO_MAX   500
#define RTO_INIT  100
#define CWND_INIT (10 * TCP_MSS)

struct ooo_state {
    int      used;
    uint8_t  buf[OOO_CAP];
    uint8_t  have[OOO_CAP / 8];
    uint32_t base;
    int      active;
    int      hi;
    int      fin_seen;
    uint32_t fin_at;
    uint32_t snd_una;
    uint32_t snd_nxt;
    int      sndbuf_len;
    uint8_t  sndbuf[SND_CAP];
    uint64_t rto_at;
    uint32_t rto;
    int32_t  srtt, rttvar;
    uint64_t rtt_start;
    uint32_t rtt_seq;
    int      rtt_timing;
    uint32_t peer_wnd;
    int      dupacks;
    uint32_t cwnd, ssthresh;
    int      in_fastrec;
};
static struct ooo_state ooo_tab[OOO_N];
static int ooo_slots(void) { return OOO_N; }
static volatile int ooo_lock;
static inline uint64_t ooo_irq_save(void) {
    uint64_t fl;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(fl) :: "memory");
    while (__atomic_exchange_n(&ooo_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return fl;
}
static inline void ooo_irq_restore(uint64_t fl) {
    __atomic_store_n(&ooo_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(fl) : "memory", "cc");
}

static inline int seq_lt(uint32_t a, uint32_t b) { return (int32_t)(a - b) < 0; }
static inline int seq_le(uint32_t a, uint32_t b) { return (int32_t)(a - b) <= 0; }
static inline int seq_gt(uint32_t a, uint32_t b) { return (int32_t)(a - b) > 0; }
static inline int ooo_bit(struct ooo_state *o, int i) { return o->have[i >> 3] & (1 << (i & 7)); }
static inline void ooo_setbit(struct ooo_state *o, int i) { o->have[i >> 3] |= (uint8_t)(1 << (i & 7)); }

static int ooo_claim(void) {
    uint64_t fl = ooo_irq_save();
    for (int i = 0; i < OOO_N; i++) if (!ooo_tab[i].used) {
        struct ooo_state *o = &ooo_tab[i];
        o->used = 1; o->active = 0; o->hi = 0;
        o->fin_seen = 0; o->fin_at = 0;
        o->snd_una = o->snd_nxt = 0; o->sndbuf_len = 0;
        o->rto_at = 0; o->rto = RTO_INIT; o->srtt = -1; o->rttvar = 0;
        o->rtt_start = 0; o->rtt_seq = 0; o->rtt_timing = 0;
        o->peer_wnd = SND_CAP; o->dupacks = 0;
        ooo_irq_restore(fl);
        return i;
    }
    ooo_irq_restore(fl);
    return -1;
}
static void ooo_release(int idx) {
    if (idx < 0 || idx >= OOO_N) return;
    uint64_t fl = ooo_irq_save();
    ooo_tab[idx].used = 0;
    ooo_irq_restore(fl);
}
static struct ooo_state *ooo_lookup(int idx) {
    return (idx >= 0 && idx < OOO_N && ooo_tab[idx].used) ? &ooo_tab[idx] : 0;
}

static void ooo_reset(struct ooo_state *o) { o->active = 0; o->hi = 0; }

static void ooo_store(struct ooo_state *o, uint32_t theirseq, uint32_t seq, const uint8_t *data, int dlen) {
    if (!o->active) {
        o->active = 1; o->base = theirseq; o->hi = 0;
        memset(o->have, 0, sizeof(o->have));
    }
    int off = (int)(seq - o->base);
    if (off < 0 || dlen < 0 || dlen > OOO_CAP || off > OOO_CAP - dlen) return;
    memcpy(o->buf + off, data, dlen);
    for (int i = off; i < off + dlen; i++) ooo_setbit(o, i);
    if (off + dlen > o->hi) o->hi = off + dlen;
}

static void ooo_drain(struct ooo_state *o, tcp_conn *c, uint8_t *out, int *total, int max) {
    if (!o->active) return;
    int rel = (int)(c->theirseq - o->base);
    while (rel >= 0 && rel < o->hi && ooo_bit(o, rel) && *total < max) {
        int run = rel; while (run < o->hi && ooo_bit(o, run)) run++;
        int runlen = run - rel;
        int n = runlen; if (*total + n > max) n = max - *total;
        memcpy(out + *total, o->buf + rel, n);
        *total += n; c->theirseq += n; rel += n;
        if (n < runlen) break;
    }
    if (rel >= o->hi) ooo_reset(o);
}

static uint32_t tcp_snd_wnd(struct ooo_state *o) {
    uint32_t w = o->cwnd < o->peer_wnd ? o->cwnd : o->peer_wnd;
    if (w < TCP_MSS) w = TCP_MSS;
    return w < SND_CAP ? w : SND_CAP;
}

static void tcp_snd_open(int idx, uint32_t isn, uint32_t peer_wnd) {
    struct ooo_state *o = ooo_lookup(idx);
    if (!o) return;
    o->snd_una = o->snd_nxt = isn;
    o->sndbuf_len = 0;
    o->rto_at = 0; o->rto = RTO_INIT;
    o->srtt = -1; o->rttvar = 0; o->rtt_timing = 0; o->dupacks = 0;
    o->peer_wnd = peer_wnd;
    o->cwnd = CWND_INIT; o->ssthresh = SND_CAP; o->in_fastrec = 0;
}

static void tcp_rtt_update(struct ooo_state *o, int32_t r) {
    if (r < 0) r = 0;
    if (o->srtt < 0) { o->srtt = r; o->rttvar = r / 2; }
    else {
        int32_t d = r - o->srtt; if (d < 0) d = -d;
        o->rttvar = (3 * o->rttvar + d) / 4;
        o->srtt   = (7 * o->srtt + r) / 8;
    }
    int32_t rto = o->srtt + 4 * o->rttvar;
    if (rto < RTO_MIN) rto = RTO_MIN;
    if (rto > RTO_MAX) rto = RTO_MAX;
    o->rto = (uint32_t)rto;
}

static void tcp_output(tcp_conn *c, struct ooo_state *o) {
    uint32_t wnd = tcp_snd_wnd(o);
    for (;;) {
        uint32_t inflight = o->snd_nxt - o->snd_una;
        uint32_t queued   = (uint32_t)o->sndbuf_len - inflight;
        if (queued == 0 || inflight >= wnd) break;
        uint32_t room = wnd - inflight;
        uint32_t n = queued; if (n > room) n = room; if (n > TCP_MSS) n = TCP_MSS;
        tcp_send_seg(c->gw, c->ip, c->sport, c->dport, o->snd_nxt, c->theirseq,
                     TCP_PSH | TCP_ACK, o->sndbuf + inflight, (int)n);
        if (!o->rtt_timing) {
            o->rtt_timing = 1; o->rtt_start = timer_ticks(); o->rtt_seq = o->snd_nxt + n;
        }
        o->snd_nxt += n; c->myseq = o->snd_nxt;
        if (!o->rto_at) o->rto_at = timer_ticks() + o->rto;
    }
}

static void tcp_retransmit(tcp_conn *c, struct ooo_state *o) {
    uint32_t inflight = o->snd_nxt - o->snd_una, off = 0;
    while (off < inflight) {
        uint32_t n = inflight - off; if (n > TCP_MSS) n = TCP_MSS;
        tcp_send_seg(c->gw, c->ip, c->sport, c->dport, o->snd_una + off, c->theirseq,
                     TCP_PSH | TCP_ACK, o->sndbuf + off, (int)n);
        off += n;
    }
    o->rtt_timing = 0;
    o->rto_at = timer_ticks() + o->rto;
}

static void tcp_ack_input(tcp_conn *c, struct ooo_state *o, const uint8_t *tcp, uint8_t fl, int dlen) {
    if (!(fl & TCP_ACK)) return;
    uint32_t ackno = get32(tcp + 8);
    o->peer_wnd = get16(tcp + 14);
    uint32_t inflight = o->snd_nxt - o->snd_una;

    if (seq_gt(ackno, o->snd_una) && seq_le(ackno, o->snd_nxt)) {
        uint32_t acked = ackno - o->snd_una;
        memmove(o->sndbuf, o->sndbuf + acked, (uint32_t)o->sndbuf_len - acked);
        o->sndbuf_len -= (int)acked;
        o->snd_una = ackno;
        o->dupacks = 0;
        if (o->in_fastrec) { o->cwnd = o->ssthresh; o->in_fastrec = 0; }
        else if (o->cwnd < o->ssthresh) o->cwnd += (acked < TCP_MSS ? acked : TCP_MSS);
        else { uint32_t inc = TCP_MSS * TCP_MSS / o->cwnd; o->cwnd += inc ? inc : 1; }
        if (o->cwnd > SND_CAP) o->cwnd = SND_CAP;
        if (o->rtt_timing && seq_le(o->rtt_seq, ackno)) {
            tcp_rtt_update(o, (int32_t)(timer_ticks() - o->rtt_start));
            o->rtt_timing = 0;
        }
        o->rto_at = (o->snd_una == o->snd_nxt) ? 0 : timer_ticks() + o->rto;
    } else if (inflight > 0 && ackno == o->snd_una && dlen == 0 && !(fl & (TCP_SYN | TCP_FIN))) {
        if (++o->dupacks == 3) {
            o->ssthresh = inflight / 2; if (o->ssthresh < 2 * TCP_MSS) o->ssthresh = 2 * TCP_MSS;
            o->cwnd = o->ssthresh + 3 * TCP_MSS;
            o->in_fastrec = 1;
            tcp_retransmit(c, o);
        } else if (o->in_fastrec) {
            o->cwnd += TCP_MSS;
            if (o->cwnd > SND_CAP) o->cwnd = SND_CAP;
        }
    }
    tcp_output(c, o);
}

static void tcp_rto_check(tcp_conn *c, struct ooo_state *o) {
    if (o->rto_at && o->snd_nxt != o->snd_una && timer_ticks() >= o->rto_at) {
        uint32_t inflight = o->snd_nxt - o->snd_una;
        o->ssthresh = inflight / 2; if (o->ssthresh < 2 * TCP_MSS) o->ssthresh = 2 * TCP_MSS;
        o->cwnd = TCP_MSS; o->in_fastrec = 0;
        o->rto *= 2; if (o->rto > RTO_MAX) o->rto = RTO_MAX;
        tcp_retransmit(c, o);
    }
}

int tcp_write(tcp_conn *c, const uint8_t *data, int len) {
    if (!c->up) return -1;
    if (len <= 0) return len;
    struct ooo_state *o = ooo_lookup(c->ooo_idx);
    if (!o) {
        int off = 0;
        while (off < len) {
            int chunk = len - off; if (chunk > TCP_MSS) chunk = TCP_MSS;
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq,
                         TCP_PSH | TCP_ACK, data + off, chunk);
            c->myseq += chunk; off += chunk;
        }
        return len;
    }
    int off = 0;
    uint64_t giveup = timer_ticks() + 2000;
    while (off < len) {
        int room = SND_CAP - o->sndbuf_len;
        if (room > 0) {
            int n = len - off; if (n > room) n = room;
            memcpy(o->sndbuf + o->sndbuf_len, data + off, n);
            o->sndbuf_len += n; off += n;
            tcp_output(c, o);
            if (off >= len) break;
        }
        tcp_rto_check(c, o);
        uint8_t buf[1600]; uint8_t *tcp; int dlen;
        if (tcp_recv_seg(buf, sizeof buf, c->ip, c->sport, c->dport, 20, &tcp, &dlen)) {
            uint8_t fl = tcp[13];
            if (fl & TCP_RST) { c->up = 0; return -1; }
            tcp_ack_input(c, o, tcp, fl, dlen);
        }
        if (timer_ticks() >= giveup) return -1;
    }
    return len;
}

int tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks) {
    if (!c->up) return -1;
    struct ooo_state *o = ooo_lookup(c->ooo_idx);
    uint8_t buf[1600];
    int total = 0;
    uint64_t deadline = timer_ticks() + ticks;
    if (o) ooo_drain(o, c, out, &total, max);
    if (o && o->fin_seen && seq_le(o->fin_at, c->theirseq)) {
        c->theirseq = o->fin_at + 1;
        tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_FIN | TCP_ACK, 0, 0);
        c->up = 0; return total > 0 ? total : -1;
    }
    int nb = (ticks == 0);
    while ((nb || timer_ticks() < deadline) && total < max) {
        uint8_t *tcp; int dlen;
        if (o) { tcp_rto_check(c, o); tcp_output(c, o); }
        if (!tcp_recv_seg(buf, sizeof(buf), c->ip, c->sport, c->dport, nb ? 0 : 20, &tcp, &dlen)) {
            if (nb) break;
            if (total > 0) break;
            continue;
        }
        uint8_t fl = tcp[13];
        uint32_t seq = get32(tcp + 4);
        if (fl & TCP_RST) { c->up = 0; return total > 0 ? total : -1; }
        int thl = (tcp[12] >> 4) * 4;
        uint8_t *data = tcp + thl;
        if (o) tcp_ack_input(c, o, tcp, fl, dlen);
        if (o && (fl & TCP_FIN)) {
            uint32_t f = seq + dlen;
            if (!o->fin_seen || seq_gt(f, o->fin_at)) o->fin_at = f;
            o->fin_seen = 1;
        }

        if (dlen > 0 && seq_le(seq, c->theirseq) && seq_lt(c->theirseq, seq + dlen)) {
            int skip = (int)(c->theirseq - seq);
            int n = dlen - skip; if (total + n > max) n = max - total;
            if (n > 0) { memcpy(out + total, data + skip, n); total += n; c->theirseq += n; }
            if (o) ooo_drain(o, c, out, &total, max);
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_ACK, 0, 0);
        } else if (dlen > 0 && seq_gt(seq, c->theirseq)) {
            if (o) ooo_store(o, c->theirseq, seq, data, dlen);
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_ACK, 0, 0);
        } else {
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_ACK, 0, 0);
        }

        if (o && o->fin_seen && seq_le(o->fin_at, c->theirseq)) {
            c->theirseq = o->fin_at + 1;
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_FIN | TCP_ACK, 0, 0);
            c->up = 0;
            return total > 0 ? total : -1;
        }
    }
    return total;
}

void tcp_close(tcp_conn *c) {
    if (c->up) {
        struct ooo_state *o = ooo_lookup(c->ooo_idx);
        if (o) {
            uint64_t giveup = timer_ticks() + 200;
            int spins = 0;
            while (o->snd_una != o->snd_nxt && timer_ticks() < giveup && ++spins < 4000) {
                tcp_rto_check(c, o); tcp_output(c, o);
                uint8_t buf[1600]; uint8_t *tcp; int dlen;
                if (tcp_recv_seg(buf, sizeof buf, c->ip, c->sport, c->dport, 20, &tcp, &dlen)) {
                    uint8_t fl = tcp[13];
                    if (fl & TCP_RST) { c->up = 0; break; }
                    tcp_ack_input(c, o, tcp, fl, dlen);
                }
            }
        }
        if (c->up)
            tcp_send_seg(c->gw, c->ip, c->sport, c->dport, c->myseq, c->theirseq, TCP_FIN | TCP_ACK, 0, 0);
        c->up = 0;
    }
    ooo_release(c->ooo_idx); c->ooo_idx = -1;
}

int http_get(const char *host, const char *path, char *out, int max) {
    if (max <= 0) return 0;
    char bare[256]; uint16_t port = (uint16_t)url_host_port(host, bare, sizeof(bare), 80);
    uint8_t ip[4];
    if (dns_resolve(bare, ip) != 0) return -1;
    tcp_conn c;
    if (tcp_connect(&c, ip, port) != 0) return -1;

    char rpath[1024]; url_request_path(path, rpath, sizeof(rpath));
    char req[1600]; int rl = 0;
    static char ckbuf[1024]; ckbuf[0] = 0;
    int ckn = cookie_header_for(bare, rpath, 0, ckbuf, (int)sizeof ckbuf);
    const char *parts[] = { "GET ", rpath, " HTTP/1.0\r\nHost: ", host,
                            ckn ? "\r\nCookie: " : "", ckn ? ckbuf : "",
                            "\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n" };
    for (unsigned k = 0; k < sizeof(parts)/sizeof(parts[0]); k++)
        for (const char *s = parts[k]; *s && rl < (int)sizeof(req); s++) req[rl++] = *s;
    tcp_write(&c, (uint8_t *)req, rl);

    int total = 0;
    uint64_t budget = timer_ticks() + 600;
    while (c.up && total < max && timer_ticks() < budget) {
        int n = tcp_read(&c, (uint8_t *)out + total, max - total, 60);
        if (n < 0) break;
        total += n;
    }
    if (total > 0) cookie_harvest_from(bare, rpath, out, total);
    tcp_close(&c);
    return total;
}

static int http_sse_first_event(const char *buf, int n) {
    int bodyoff = -1;
    for (int i = 0; i + 1 < n; i++) {
        if (i + 3 < n && buf[i]=='\r' && buf[i+1]=='\n' && buf[i+2]=='\r' && buf[i+3]=='\n') { bodyoff = i + 4; break; }
        if (buf[i]=='\n' && buf[i+1]=='\n') { bodyoff = i + 2; break; }
    }
    if (bodyoff < 0) return 0;
    for (int i = bodyoff; i + 1 < n; i++) {
        if (buf[i]=='\n' && buf[i+1]=='\n') return 1;
        if (i + 2 < n && buf[i]=='\r' && buf[i+1]=='\n' && buf[i+2]=='\r') return 1;
    }
    return 0;
}
int http_get_sse(const char *host, const char *path, char *out, int max) {
    if (max <= 0) return 0;
    char bare[256]; uint16_t port = (uint16_t)url_host_port(host, bare, sizeof(bare), 80);
    uint8_t ip[4];
    if (dns_resolve(bare, ip) != 0) return -1;
    tcp_conn c;
    if (tcp_connect(&c, ip, port) != 0) return -1;
    char rpath[1024]; url_request_path(path, rpath, sizeof(rpath));
    char req[512]; int rl = 0;
    const char *parts[] = { "GET ", rpath, " HTTP/1.0\r\nHost: ", host,
                            "\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n" };
    for (unsigned k = 0; k < sizeof(parts)/sizeof(parts[0]); k++)
        for (const char *s = parts[k]; *s && rl < (int)sizeof(req); s++) req[rl++] = *s;
    tcp_write(&c, (uint8_t *)req, rl);
    int total = 0;
    uint64_t budget = timer_ticks() + 600;
    while (c.up && total < max && timer_ticks() < budget) {
        int n = tcp_read(&c, (uint8_t *)out + total, max - total, 60);
        if (n < 0) break;
        total += n;
        if (http_sse_first_event(out, total)) break;
    }
    tcp_close(&c);
    return total;
}

static tcp_conn g_wsc;
static int      g_ws_up;
static int      g_ws_secure;
static uint8_t  g_ws_carry[512];
static int      g_ws_carry_n;

static void ws_mask_key(uint8_t k[4]) {
    static uint32_t s;
    if (!s) s = (uint32_t)timer_ticks() ^ 0x9e3779b9u;
    for (int i = 0; i < 4; i++) { s ^= s << 13; s ^= s >> 17; s ^= s << 5; k[i] = (uint8_t)(s >> (i * 8)); }
}

static int  wsio_write(const uint8_t *b, int n) { return g_ws_secure ? tls_ws_write(b, n) : tcp_write(&g_wsc, b, n); }
static int  wsio_read(uint8_t *b, int n)        { return g_ws_secure ? tls_ws_read(b, n)  : tcp_read(&g_wsc, b, n, 60); }
static void wsio_teardown(void)                 { if (g_ws_secure) tls_ws_close(); else tcp_close(&g_wsc); }

int ws_open(const char *url, int *status) {
    *status = 0;
    if (g_ws_up) { wsio_teardown(); g_ws_up = 0; }
    g_ws_carry_n = 0;

    const char *u = url; g_ws_secure = 0;
    if (u[0]=='w'&&u[1]=='s'&&u[2]=='s'&&u[3]==':'&&u[4]=='/'&&u[5]=='/') { u += 6; g_ws_secure = 1; }
    else if (u[0]=='w'&&u[1]=='s'&&u[2]==':'&&u[3]=='/'&&u[4]=='/') u += 5;
    else return -1;

    char authority[256]; int ai = 0;
    while (*u && *u != '/' && ai < (int)sizeof(authority)-1) authority[ai++] = *u++;
    authority[ai] = 0;
    const char *path = (*u == '/') ? u : "/";

    if (g_ws_secure) {
        if (tls_ws_open(authority, (uint32_t)timer_ticks()) != 0) return -1;
    } else {
        char bare[256]; uint16_t port = (uint16_t)url_host_port(authority, bare, sizeof(bare), 80);
        uint8_t ip[4];
        if (parse_ipv4(bare, ip) != 0 && dns_resolve(bare, ip) != 0) return -1;
        if (tcp_connect(&g_wsc, ip, port) != 0) return -1;
    }

    uint8_t nonce[16]; for (int i = 0; i < 16; i++) nonce[i] = (uint8_t)((timer_ticks() >> (i & 7)) ^ (i * 37 + 1));
    char key[25]; ws_base64(nonce, 16, key);
    char req[640];
    long rl = ws_build_handshake(authority, path, key, req, sizeof(req));
    if (rl <= 0 || wsio_write((uint8_t *)req, (int)rl) < 0) { wsio_teardown(); return -1; }

    char resp[2048]; int total = 0, hdr_end = -1;
    uint64_t budget = timer_ticks() + 300;
    while (total < (int)sizeof(resp)-1 && timer_ticks() < budget) {
        int n = wsio_read((uint8_t *)resp + total, sizeof(resp)-1 - total);
        if (n < 0) break;
        if (n == 0) continue;
        total += n;
        for (int i = 3; i < total; i++)
            if (resp[i-3]=='\r'&&resp[i-2]=='\n'&&resp[i-1]=='\r'&&resp[i]=='\n') { hdr_end = i + 1; break; }
        if (hdr_end >= 0) break;
    }
    int code = ws_handshake_status(resp, (size_t)total);
    *status = code;
    if (code != 101 || hdr_end < 0) { wsio_teardown(); return -1; }

    int leftover = total - hdr_end;
    if (leftover > 0 && leftover <= (int)sizeof(g_ws_carry)) {
        memcpy(g_ws_carry, resp + hdr_end, leftover);
        g_ws_carry_n = leftover;
    }
    g_ws_up = 1;
    return 1;
}

int ws_exchange(int id, const char *sendbuf, int sendtot, char *out, int outmax, int *nrecv) {
    (void)id; *nrecv = 0;
    if (!g_ws_up) return -1;
    int RC = 131072;
    uint8_t *raw = kmalloc(RC), *tx = kmalloc(RC + 16);
    if (!raw || !tx) { if(raw)kfree(raw); if(tx)kfree(tx); wsio_teardown(); g_ws_up=0; return -1; }

    const uint8_t *p = (const uint8_t *)sendbuf, *pend = p + sendtot;
    while (p + 5 <= pend) {
        uint8_t recop = p[0];
        uint32_t L = (uint32_t)p[1] | ((uint32_t)p[2] << 8) | ((uint32_t)p[3] << 16) | ((uint32_t)p[4] << 24);
        p += 5;
        if ((uint64_t)(pend - p) < L) break;
        if (L <= (uint32_t)RC) {
            uint8_t mk[4]; ws_mask_key(mk);
            uint8_t wsop = (recop == WS_OP_BIN) ? WS_OP_BIN : WS_OP_TEXT;
            long fl = ws_build_client_frame(wsop, p, (uint64_t)L, mk, tx, RC + 16);
            if (fl > 0) wsio_write(tx, (int)fl);
        }
        p += L;
    }

    int rn = 0, ooff = 0;
    if (g_ws_carry_n > 0 && g_ws_carry_n <= RC) { memcpy(raw, g_ws_carry, g_ws_carry_n); rn = g_ws_carry_n; g_ws_carry_n = 0; }
    uint64_t budget = timer_ticks() + 400;
    int closing = 0;
    while (!closing && timer_ticks() < budget) {
        int fin, op; uint64_t pl; size_t used;
        int r = 0;
        while (ooff + 5 < outmax &&
               (r = ws_parse_frame(raw, (size_t)rn, &fin, &op,
                                   (uint8_t *)out + ooff + 5, (size_t)(outmax - ooff - 5), &pl, &used)) == 1) {
            if (op == WS_OP_CLOSE) { closing = 1; }
            else if (op == WS_OP_TEXT || op == WS_OP_BIN) {
                out[ooff]     = (char)op;
                out[ooff + 1] = (char)((uint32_t)pl & 0xff);
                out[ooff + 2] = (char)(((uint32_t)pl >> 8) & 0xff);
                out[ooff + 3] = (char)(((uint32_t)pl >> 16) & 0xff);
                out[ooff + 4] = (char)(((uint32_t)pl >> 24) & 0xff);
                ooff += 5 + (int)pl;
                (*nrecv)++;
            }
            memmove(raw, raw + used, (size_t)rn - used);
            rn -= (int)used;
            if (closing || ooff + 5 >= outmax) { closing = 1; break; }
        }
        if (r == -1) { closing = 1; break; }
        if (closing) break;
        if (rn >= RC) { closing = 1; break; }
        int n = wsio_read(raw + rn, RC - rn);
        if (n < 0) break;
        if (n == 0) { if (*nrecv > 0) break; else continue; }
        rn += n;
    }

    if (!g_ws_secure && g_wsc.up) {
        uint8_t mk[4]; ws_mask_key(mk);
        long cf = ws_build_client_frame(WS_OP_CLOSE, (const uint8_t *)"", 0, mk, tx, RC + 16);
        if (cf > 0) tcp_write(&g_wsc, tx, (int)cf);
    }
    wsio_teardown(); g_ws_up = 0;
    kfree(raw); kfree(tx);
    return ooff;
}

#define NETCONN_N 4
static struct { int used, connected; tcp_conn c; } nconn[NETCONN_N];

static int nfs_streq(const char *a, const char *b) { while (*a && *a == *b) { a++; b++; } return *a == *b; }
static int nfs_idx(const char **sub) {
    const char *s = *sub; int n = 0, any = 0;
    while (*s >= '0' && *s <= '9') { n = n * 10 + (*s - '0'); s++; any = 1; }
    if (!any || *s != '/') return -1;
    *sub = s + 1;
    return n;
}

long netfs_read(const char *sub, void *buf, unsigned long max) {
    if (nfs_streq(sub, "clone")) {
        for (int i = 0; i < NETCONN_N; i++) if (!nconn[i].used) {
            nconn[i].used = 1; nconn[i].connected = 0;
            char *b = (char *)buf; int p = 0;
            if (i >= 10 && p < (int)max) b[p++] = (char)('0' + i / 10);
            if (p < (int)max) b[p++] = (char)('0' + i % 10);
            if (p < (int)max) b[p++] = '\n';
            return p;
        }
        return -1;
    }
    int idx = nfs_idx(&sub);
    if (idx < 0 || idx >= NETCONN_N || !nconn[idx].used) return -1;
    if (nfs_streq(sub, "data")) {
        if (!nconn[idx].connected) return -1;
        __asm__ volatile("sti");
        int n = tcp_read(&nconn[idx].c, buf, (int)max, 200);
        return n < 0 ? 0 : n;
    }
    return -1;
}

long netfs_write(const char *sub, const void *buf, unsigned long len) {
    int idx = nfs_idx(&sub);
    if (idx < 0 || idx >= NETCONN_N || !nconn[idx].used) return -1;

    if (nfs_streq(sub, "ctl")) {
        char cmd[128]; unsigned long n = len < 127 ? len : 127;
        for (unsigned long i = 0; i < n; i++) cmd[i] = ((const char *)buf)[i];
        cmd[n] = 0;
        while (n && (cmd[n-1] == '\n' || cmd[n-1] == '\r' || cmd[n-1] == ' ')) cmd[--n] = 0;
        if (cmd[0]=='c'&&cmd[1]=='l'&&cmd[2]=='o') {
            if (nconn[idx].connected) { __asm__ volatile("sti"); tcp_close(&nconn[idx].c); }
            nconn[idx].used = 0; nconn[idx].connected = 0;
            return (long)len;
        }
        if (cmd[0]=='c'&&cmd[1]=='o'&&cmd[2]=='n') {
            char *h = cmd; while (*h && *h != ' ') h++; while (*h == ' ') h++;
            char *bang = h; while (*bang && *bang != '!' && *bang != ':') bang++;
            if (*bang != '!' && *bang != ':') return -1;
            *bang = 0;
            uint16_t port = 0; for (char *p = bang + 1; *p >= '0' && *p <= '9'; p++) port = (uint16_t)(port * 10 + (*p - '0'));
            if (!port) return -1;
            uint8_t ip[4];
            if (parse_ipv4(h, ip) != 0) {
                __asm__ volatile("sti");
                if (dns_resolve(h, ip) != 0) return -1;
            }
            __asm__ volatile("sti");
            if (tcp_connect(&nconn[idx].c, ip, port) != 0) return -1;
            nconn[idx].connected = 1;
            return (long)len;
        }
        return -1;
    }
    if (nfs_streq(sub, "data")) {
        if (!nconn[idx].connected) return -1;
        __asm__ volatile("sti");
        int w = tcp_write(&nconn[idx].c, (const uint8_t *)buf, (int)len);
        return w < 0 ? -1 : w;
    }
    return -1;
}

int http_post(const char *host, const char *path, const char *ctype,
              const char *body, int bodylen, char *out, int max) {
    if (max <= 0) return 0;
    if (bodylen < 0) bodylen = 0;
    uint8_t ip[4];
    if (dns_resolve(host, ip) != 0) return -1;
    tcp_conn c;
    if (tcp_connect(&c, ip, 80) != 0) return -1;

    char clen[12]; { unsigned b = (unsigned)bodylen; int t = 0; char tmp[12];
        do { tmp[t++] = (char)('0' + b % 10); b /= 10; } while (b && t < 11);
        int ci = 0; while (t) clen[ci++] = tmp[--t]; clen[ci] = 0; }
    char req[640]; int rl = 0;
    const char *parts[] = { "POST ", path, " HTTP/1.0\r\nHost: ", host,
                            "\r\nContent-Type: ", ctype ? ctype : "text/plain",
                            "\r\nContent-Length: ", clen,
                            "\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n" };
    for (unsigned k = 0; k < sizeof(parts)/sizeof(parts[0]); k++)
        for (const char *s = parts[k]; *s && rl < (int)sizeof(req); s++) req[rl++] = *s;
    tcp_write(&c, (uint8_t *)req, rl);
    if (bodylen > 0) tcp_write(&c, (uint8_t *)body, bodylen);

    int total = 0;
    uint64_t budget = timer_ticks() + 600;
    while (c.up && total < max && timer_ticks() < budget) {
        int n = tcp_read(&c, (uint8_t *)out + total, max - total, 60);
        if (n < 0) break;
        total += n;
    }
    tcp_close(&c);
    return total;
}

static void net_selftest_cookies(void);
static void net_selftest_rx_demux(const uint8_t *gw_mac) {
    uint8_t buf[1600], dummy[64], sip[4];
    uint16_t sport;

    while (recv_timeout(buf, sizeof buf, 0, 0) > 0) { }

    ping_send(GW_IP, gw_mac, 0xBEEF);
    (void)net_udp_recv(60999, dummy, sizeof dummy, sip, &sport, 300);

    int got = 0;
    uint64_t deadline = timer_ticks() + 100;
    while (timer_ticks() < deadline) {
        int len = recv_timeout(buf, sizeof buf, 20, 0);
        if (len >= 42 && get16(buf + 12) == 0x0800 && buf[14 + 9] == 1 &&
            buf[34] == 0 && memcmp(buf + 26, GW_IP, 4) == 0) { got = 1; break; }
    }
    kprintf("[%s] net: an ICMP reply SURVIVES another consumer draining the NIC\n",
            got ? " ok " : "FAIL");
}

static void net_selftest_cookies(void) {
    cookie_reset();
    const char *resp =
        "HTTP/1.1 302 Found\r\n"
        "Set-Cookie: clearance=abc123; Path=/\r\n"
        "Set-Cookie: hidden=zz; Path=/; HttpOnly\r\n"
        "Location: /\r\n\r\n";
    int n = 0; while (resp[n]) n++;
    int got = cookie_harvest_from("example.com", "/", resp, n);
    char buf[256];
    int hl = cookie_header_for("example.com", "/", 0, buf, sizeof buf);
    int sl = cookie_script_view("example.com", "/", 0, buf, sizeof buf);
    kprintf("[%s] net: cookies survive a response and come back on the next request (%d set, hdr=%d, script=%d)\n",
            (got == 2 && hl > 0 && sl > 0 && sl < hl) ? " ok " : "FAIL", got, hl, sl);
    cookie_reset();
}

void net_demo(void) {
    if (nic_init() != 0) {
        kprintf("[net] no supported NIC found (tried e1000, rtl8139).\n\n");
        goto done;
    }

    kprintf("[net] %s up. our MAC = ", nic_name());
    print_mac(nic_mac());
    {
        const uint8_t *ip = net_ip();
        kprintf(", IP = %u.%u.%u.%u (%s)\n", ip[0], ip[1], ip[2], ip[3],
                net_have_lease() ? "DHCP" : "no lease -- SLIRP default");
    }

    uint8_t gw_mac[6];
    if (!arp_resolve(GW_IP, gw_mac)) {
        const uint8_t *g = GW_IP;
        kprintf("[net] ARP for %u.%u.%u.%u timed out.\n\n", g[0], g[1], g[2], g[3]);
        goto done;
    }
    kprintf("[net] ARP: %u.%u.%u.%u is at ", GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3]);
    print_mac(gw_mac);
    kprintf("\n");

    net_selftest_rx_demux(gw_mac);

    net_selftest_cookies();
    int got = 0;
    for (uint16_t seq = 1; seq <= 3; seq++) {
        if (ping(GW_IP, gw_mac, seq)) {
            kprintf("[net] ping %u.%u.%u.%u: reply seq=%u\n",
                    GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3], seq);
            got++;
        } else {
            kprintf("[net] ping %u.%u.%u.%u: seq=%u timed out\n",
                    GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3], seq);
        }
    }
    kprintf("[net] %d/3 echo replies. Networking works!\n", got);

    static char page[2048];
    int n = http_get("example.com", "/", page, sizeof(page) - 1);
    if (n > 0) {
        page[n] = 0;
        int eol = 0; while (eol < n && page[eol] != '\r' && page[eol] != '\n') eol++;
        page[eol] = 0;
        kprintf("[net] HTTP GET example.com -> %d bytes, status: %s\n\n", n, page);
    } else {
        uint8_t rip[4] = {0,0,0,0};
        int rr = dns_resolve("example.com", rip);
        if (rr != 0)
            kprintf("[net] HTTP GET example.com failed: the NAME did not resolve "
                    "(dns %u.%u.%u.%u, gw %u.%u.%u.%u)\n\n",
                    DNS_IP[0], DNS_IP[1], DNS_IP[2], DNS_IP[3],
                    GW_IP[0], GW_IP[1], GW_IP[2], GW_IP[3]);
        else
            kprintf("[net] HTTP GET example.com failed: the name resolved to "
                    "%u.%u.%u.%u but the HTTP exchange did not complete\n\n",
                    rip[0], rip[1], rip[2], rip[3]);
    }

    static uint8_t tpage[4096];
    int tn = tls_get("example.com", "/", tpage, sizeof(tpage) - 1, (uint32_t)timer_ticks());
    if (tn > 0) {
        tpage[tn] = 0;
        int eol = 0; while (eol < tn && tpage[eol] != '\r' && tpage[eol] != '\n') eol++;
        tpage[eol] = 0;
        kprintf("[tls] HTTPS GET example.com -> %d bytes, status: %s\n", tn, (char *)tpage);
        kprintf("[tls] cert CN=%s expires %s | chain=%s host=%s certverify=%s\n\n",
                tls_leaf_cn(), tls_leaf_expiry(),
                tls_chain_anchored()      ? "trusted-root" : "UNVERIFIED",
                tls_host_match() == 1 ? "match" : tls_host_match() == 0 ? "MISMATCH" : "n/a",
                tls_cert_status() == 0  ? "ok"   : "FAIL");
    } else {
        kprintf("[tls] HTTPS GET example.com failed (no internet route, blocked :443, or handshake error)\n\n");
    }

done:
    kprintf("[net] boot network self-test finished\n");
}

static int np_str(char *b, int p, int max, const char *s) { while (*s && p < max - 1) b[p++] = *s++; return p; }
static int np_dec(char *b, int p, int max, uint64_t v) {
    char t[20]; int n = 0; if (!v) t[n++] = '0';
    while (v) { t[n++] = (char)('0' + v % 10); v /= 10; }
    while (n && p < max - 1) b[p++] = t[--n];
    return p;
}
static int np_ip(char *b, int p, int max, const uint8_t *ip) {
    for (int i = 0; i < 4; i++) { if (i && p < max - 1) b[p++] = '.'; p = np_dec(b, p, max, ip[i]); }
    return p;
}
static int np_mac(char *b, int p, int max, const uint8_t *m) {
    const char *hex = "0123456789abcdef";
    for (int i = 0; i < 6; i++) {
        if (i && p < max - 1) b[p++] = ':';
        if (p < max - 1) b[p++] = hex[m[i] >> 4];
        if (p < max - 1) b[p++] = hex[m[i] & 15];
    }
    return p;
}

int net_proc(char *b, int max) {
    if (!b || max < 2) return 0;
    uint64_t now = timer_ticks();
    int p = 0;
    p = np_str(b, p, max, "iface    ip ");   p = np_ip(b, p, max, net_ip());
    p = np_str(b, p, max, "  mac ");          p = np_mac(b, p, max, net_mac());
    p = np_str(b, p, max, "\ngateway  ");     p = np_ip(b, p, max, net_gateway());
    p = np_str(b, p, max, "    dns ");        p = np_ip(b, p, max, net_dns());
    p = np_str(b, p, max, "\nroute    default via ");  p = np_ip(b, p, max, net_gateway());
    p = np_str(b, p, max, "\n\nARP cache (IP -> MAC):\n");
    int any = 0;
    for (int i = 0; i < ARP_CACHE_N; i++) if (arp_cache[i].used) {
        p = np_str(b, p, max, "  ");  p = np_ip(b, p, max, arp_cache[i].ip);
        p = np_str(b, p, max, "  ");  p = np_mac(b, p, max, arp_cache[i].mac);
        p = np_str(b, p, max, now < arp_cache[i].exp ? "  fresh\n" : "  stale\n");
        any = 1;
    }
    if (!any) p = np_str(b, p, max, "  (empty)\n");
    p = np_str(b, p, max, "\nDNS cache (host -> IP):\n");
    any = 0;
    for (int i = 0; i < DNS_CACHE_N; i++) if (dns_cache[i].used) {
        p = np_str(b, p, max, "  ");   p = np_str(b, p, max, dns_cache[i].host);
        p = np_str(b, p, max, " -> "); p = np_ip(b, p, max, dns_cache[i].ip);
        p = np_str(b, p, max, now < dns_cache[i].exp ? "  fresh\n" : "  stale\n");
        any = 1;
    }
    if (!any) p = np_str(b, p, max, "  (empty)\n");
    if (p < max) b[p] = 0;
    return p;
}
