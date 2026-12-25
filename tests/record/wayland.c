// newer: 1908ac75 wayland.c
// fixed: wayland.c s/pop %0; cli"/pop %0"/
#include "record.h"
int app_memfd_mapper_at(int index, unsigned long offset, uint64_t *address, uint64_t *frame);
unsigned long memory_files_grown(void);
#include <wayland.c>

enum { ENDS = 48, MEMORIES = 6, MEMORY = 65536, IDS = 64, SESSIONS = 60, STEPS = 400, QUEUE = 1 << 16 };

struct end {
    uint8_t incoming[QUEUE], sent[QUEUE];
    int first, last, sent_size, room, piece, is_closed, is_gone;
    int files[8], file_count;
    char kinds[IDS];
};

static struct end ends[ENDS];
static int end_count, waiting, users[MEMORIES], rooms[MEMORIES];
static uint8_t memories[MEMORIES][MEMORY];
static uint64_t now = 1000;

static void note(const char *what, int64_t a, int64_t b, int64_t c) {
    fold(what, strlen(what));
    fold_number(a);
    fold_number(b);
    fold_number(c);
}

int unix_listen(const char *path) { return 0; }
int unix_pending(int listener) { return waiting > 0; }
int unix_accept_nb(int listener) { return end_count - waiting--; }
int unix_readable(int end) { return ends[end].first < ends[end].last || ends[end].is_closed; }
int unix_peer_pid(int end) { return 100 + end; }
int unix_close(int end) { note("close", end, 0, 0); ends[end].is_gone = 1; return 0; }
long unix_recv(int end, void *out, unsigned long most) {
    struct end *e = &ends[end];
    int size = e->last - e->first;
    if (size > e->piece) size = e->piece;
    if (size > (int)most) size = most;
    memcpy(out, e->incoming + e->first, size);
    e->first += size;
    return size;
}
long unix_send_ex(int end, const void *data, unsigned long size, int does_not_wait) {
    struct end *e = &ends[end];
    if (e->room == 0) return -11;
    if ((int)size > e->room) size = e->room;
    memcpy(e->sent + e->sent_size, data, size);
    e->sent_size += size;
    e->room -= size;
    return size;
}

int app_scm_take_memfd_idx(int end, void **start, unsigned long *size, int *index) {
    struct end *e = &ends[end];
    if (!e->file_count) return -1;
    *index = e->files[0];
    for (int i = 1; i < e->file_count; i++) e->files[i - 1] = e->files[i];
    e->file_count--;
    *start = memories[*index];
    *size = rooms[*index];
    users[*index]++;
    return 0;
}
int app_memfd_obj_info(int index, void **start, unsigned long *size, unsigned long *room) {
    if (start) *start = memories[index];
    if (size) *size = rooms[index];
    if (room) *room = rooms[index];
    return 0;
}
void app_memfd_obj_ref(int index) { users[index]++; }
void app_memfd_obj_unref(int index) { users[index]--; }
int app_memfd_mapper_at(int index, unsigned long offset, uint64_t *address, uint64_t *frame) { return -1; }
int app_scm_give_kernel_memfd(int end, const char *name, const void *data, unsigned long size) {
    note(name, end, size, 0);
    fold(data, size);
    return now % 5 ? 0 : -1;
}
unsigned long memory_files_grown(void) { return 0; }
uint64_t vmm_translate(uint64_t address) { return 0; }

int fb_width(void) { return 1920; }
int fb_height(void) { return 1080; }
uint64_t timer_ms(void) { return now; }
uint64_t timer_ticks(void) { return now / 10; }
void task_sleep_ms(uint64_t ms) { abort(); }
void kprintf(const char *format, ...) {}
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *block) { free(block); }

static const char *requests[] = {
    "C0ns", "C0ns", "C1nr", "H0npfyS_", "H0npfyS_", "p0nbL_", "p0nbL_", "p0nbL_", "p1!", "p2S_", "b0!", "s0!", "s1obi_i_",
    "s1obi_i_", "s1obi_i_", "s1obi_i_", "s1z_i_i_", "s2i_i_i_i_", "s3N_", "s3N_", "s4or", "s5or", "s5z_", "s6", "s6", "s6",
    "s6", "s6", "s6", "s7i_", "s8i_", "s9i_i_i_i_", "sai_i_", "r0!", "r1i_i_i_i_", "r1i_i_i_i_", "r2i_i_i_i_", "B0!", "B1nceses",
    "B1nceses", "c0!", "c1i_i_", "c1i_i_", "c2os", "c3os", "c4", "c5", "S0nm", "S1nk", "S2N_", "S3!", "m0i_osi_i_", "m0i_z_i_i_",
    "m1!", "k0!", "O0!", "D0nw", "D1nvoS", "w0t_", "w1!", "w2i_", "v0z_z_z_i_", "v1owi_", "v2!", "W0!", "W1nq", "W2nxes", "W2nxes",
    "W3i_", "q0!", "q1i_i_", "q2i_i_i_i_", "q3i_", "x0!", "x1nt", "x1nt", "x2nuoxoq", "x3i_i_i_i_", "x4i_", "t0!", "t1ot",
    "t2t_", "t2t_", "t3t_", "t7i_i_", "t9", "ta", "tbz_", "td", "u0!", "u1oSi_", "A0", "A1nT", "A2t_os", "T0i_oS", "T1t_", "T2os",
    "T3", "T4!", "G0i_", "?0",
};
static const char globals[] = "CBDHOSWAG";

static uint8_t message[256];
static int message_size;

static void put(uint32_t value) {
    memcpy(message + message_size, &value, 4);
    message_size += 4;
}

static uint32_t new_id(struct end *e, char kind) {
    uint32_t id = 2 + rng_below(IDS - 2);
    for (int i = 0; i < 1000 && e->kinds[id]; i++) id = 2 + rng_below(IDS - 2);
    e->kinds[id] = kind;
    return id;
}

static uint32_t known_id(struct end *e, char kind) {
    uint32_t start = rng_below(IDS);
    for (int i = 0; i < IDS; i++)
        if (e->kinds[(start + i) % IDS] == kind) return (start + i) % IDS;
    return 0;
}

static void put_text(void) {
    static const char *texts[] = { "", "a", "Page title", "xyz", "a title that is much longer than the sixty-four bytes there is room for" };
    const char *text = texts[rng_below(5)];
    int size = strlen(text) + 1;
    put(rng_below(30) ? size : 5000 + size);
    memset(message + message_size, 0, size + 3);
    memcpy(message + message_size, text, size);
    message_size += (size + 3) / 4 * 4;
}

static void put_argument(struct end *e, char what, char kind) {
    static const int sizes[] = { 4096, 8192, 16384, 30000, 65536, 100000 };
    switch (what) {
    case 'n': put(new_id(e, kind)); break;
    case 'N': put(200 + rng_below(1000)); break;
    case 'o': put(rng_below(25) ? known_id(e, kind) : rng_below(IDS)); break;
    case 'e': put(known_id(e, kind)); break;
    case 'z': put(0); break;
    case 'i': put((int)rng_below(200) - 40); break;
    case 't': put_text(); break;
    case 'S': put(sizes[rng_below(6)]); break;
    case 'f':
        if (rng_below(12) && e->file_count < 8) e->files[e->file_count++] = rng_below(MEMORIES);
        break;
    case 'L': {
        uint32_t width = 1 + rng_below(40), extra = rng_below(4) == 0;
        put(rng_below(20) * 256);
        put(width);
        put(1 + rng_below(40));
        put(rng_below(15) ? width * 4 + extra * 32 : width * 3);
        put(rng_below(15) ? rng_below(2) : 7);
    }
    }
}

static void finish_message(struct end *e, uint32_t object, uint32_t opcode) {
    uint32_t header[2] = { object, (uint32_t)message_size << 16 | opcode };
    memcpy(message, header, 8);
    if (rng_below(150) == 0) {
        int place = 4 + rng_below(4);
        message[place] ^= 1 << rng_below(8);
        e->is_closed = 1;
    }
    if (e->last + message_size > QUEUE) return;
    memcpy(e->incoming + e->last, message, message_size);
    e->last += message_size;
}

static int opcode_of(char digit) { return digit <= '9' ? digit - '0' : digit - 'a' + 10; }

static void send_request(struct end *e) {
    for (int attempt = 0; attempt < 20; attempt++) {
        const char *request = requests[rng_below(sizeof requests / sizeof requests[0])];
        uint32_t object = known_id(e, request[0]);
        if (!object) continue;
        message_size = 8;
        int is_end = request[2] == '!';
        for (const char *argument = request + 2; !is_end && *argument; argument += 2) put_argument(e, argument[0], argument[1]);
        if (is_end) e->kinds[object] = 0;
        return finish_message(e, object, opcode_of(request[1]));
    }
}

static void request(struct end *e, uint32_t object, uint32_t opcode, int count, const uint32_t *values) {
    message_size = 8;
    for (int i = 0; i < count; i++) put(values[i]);
    finish_message(e, object, opcode);
}
#define REQUEST(object, opcode, ...) do { \
    uint32_t to = object; \
    uint32_t values[] = { __VA_ARGS__ }; \
    request(e, to, opcode, sizeof values / 4, values); \
} while (0)

static void open_window(struct end *e) {
    uint32_t surface = new_id(e, 's'), role = new_id(e, 'x'), window = new_id(e, 't'), pool = new_id(e, 'p');
    uint32_t buffer = new_id(e, 'b'), child = new_id(e, 's'), link = new_id(e, 'c'), region = new_id(e, 'r');
    uint32_t width = 10 + rng_below(60), height = 10 + rng_below(60), file = rng_below(MEMORIES);
    rooms[file] = MEMORY;
    if (e->file_count < 8) e->files[e->file_count++] = file;
    REQUEST(known_id(e, 'C'), 0, surface);
    REQUEST(known_id(e, 'W'), 2, role, surface);
    REQUEST(role, 1, window);
    message_size = 8;
    put_text();
    finish_message(e, window, 2);
    REQUEST(known_id(e, 'H'), 0, pool, MEMORY);
    REQUEST(pool, 0, buffer, rng_below(8) * 64, width, height, width * 4, rng_below(2));
    REQUEST(surface, 1, buffer, 0, 0);
    REQUEST(surface, 3, 700 + rng_below(100));
    request(e, surface, 6, 0, 0);
    REQUEST(known_id(e, 'S'), 0, new_id(e, 'm'));
    REQUEST(known_id(e, 'S'), 1, new_id(e, 'k'));
    REQUEST(known_id(e, 'C'), 0, child);
    REQUEST(known_id(e, 'B'), 1, link, child, surface);
    REQUEST(link, 1, rng_below(20), rng_below(20));
    REQUEST(known_id(e, 'C'), 1, region);
    if (rng_below(3)) REQUEST(region, 1, rng_below(10), rng_below(10), rng_below(30), rng_below(30));
    if (rng_below(2)) REQUEST(child, 5, region);
    REQUEST(child, 1, buffer, 0, 0);
    request(e, child, 6, 0, 0);
}

static void bind_globals(struct end *e) {
    message_size = 8;
    put(2);
    finish_message(e, 1, 1);
    e->kinds[2] = 'R';
    for (int i = 0; i < 9; i++) {
        if (rng_below(10) == 0) continue;
        message_size = 8;
        put(1 + i);
        put(6);
        put(0x656D616E);
        put(0);
        put(1 + rng_below(7));
        put(new_id(e, globals[i]));
        finish_message(e, 2, 0);
    }
    message_size = 8;
    put(500);
    finish_message(e, 1, 0);
    if (rng_below(4)) open_window(e);
}

static void change_connections(void) {
    if (rng_below(3) == 0) {
        int end = rng_below(end_count + 1);
        if (end < end_count) ends[end].is_closed = 1;
    } else if (end_count < ENDS) {
        struct end *e = &ends[end_count++];
        *e = (struct end){ .room = 1 << 15, .piece = 1 + rng_below(4000) };
        waiting++;
        bind_globals(e);
    }
}

static void press_something(void) {
    int x = (int)rng_below(70) - 5;
    int y = (int)rng_below(70) - 5;
    uint32_t kind = rng_below(9), value = (uint32_t)rng_next();
    static const uint8_t held[] = { 42, 54, 29, 97, 56, 100, 125, 126 };
    switch (kind) {
    case 0: return wl_set_focus_client((int)(value % 5) - 1);
    case 1: return wl_set_pointer_client((int)(value % 5) - 1);
    case 2: return wl_post_pointer_leave();
    case 3: case 4: return wl_post_motion(x, y);
    case 5: return wl_post_button(x, y, 0x110 + value % 3, value >> 8 & 1);
    case 6: return wl_post_axis(x, y, (int)(value % 7) - 3);
    case 7: return wl_post_key(1 + value % 100, value >> 8 & 1);
    default: return wl_post_key(held[value % 8], value >> 8 & 1);
    }
}

static void act(void) {
    now += rng_below(20);
    uint32_t kind = rng_below(40);
    if (kind == 0) change_connections();
    else if (kind < 8) press_something();
    else if (kind == 8) wl_frame_tick();
    else if (kind == 9) {
        int file = rng_below(MEMORIES);
        rooms[file] = 4096 << rng_below(5);
    }
    else if (end_count) {
        struct end *e = &ends[rng_below(8) ? end_count - 1 - rng_below(end_count < 3 ? end_count : 3) : rng_below(end_count)];
        e->room = rng_below(6) ? 1 << 15 : rng_below(60);
        e->piece = rng_below(4) ? 1 << 15 : 1 + rng_below(30);
        for (int count = 1 + rng_below(6); count; count--) send_request(e);
    }
}

static void look(void) {
    for (int i = 0; i < end_count; i++) {
        fold(ends[i].sent, ends[i].sent_size);
        ends[i].sent_size = 0;
    }
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_layer layers[24];
        uint32_t width, height;
        int count = wl_client_layers(i, layers, 24);
        wl_client_extent(i, &width, &height);
        note("client", wl_client_used(i), wl_client_window_ready(i), wl_client_used(i) ? wl_client_pid(i) : 0);
        note(wl_client_title_of(i), width, height, count);
        for (int j = 0; j < count; j++) {
            int64_t place = (const uint8_t *)layers[j].px - memories[0];
            note("layer", layers[j].x, layers[j].y, place);
            note("size", layers[j].w, layers[j].h, (int64_t)layers[j].stride * 2 + (layers[j].format == 0));
        }
    }
    note("counts", wl_content_dirty(), wl_clients_connected(), wl_messages_handled());
}

int main(void) {
    static char output[1 << 20];
    setvbuf(stdout, output, _IOFBF, sizeof output);
    wl_compositor_init();
    for (int session = 0; session < SESSIONS; session++) {
        rng_seed(session);
        for (int i = 0; i < MEMORIES; i++) rooms[i] = 4096 << rng_below(5);
        end_count = waiting = 0;
        g_wl_drm_enable = session % 2;
        for (int step = 0; step < STEPS; step++) {
            act();
            wl_compositor_poll();
            look();
            if (step % 20 == 19) record_fold("steps");
        }
        for (int i = 0; i < end_count; i++) ends[i].is_closed = 1;
        for (int i = 0; i < 70; i++) {
            for (int j = 0; j < end_count; j++) ends[j].piece = 1 << 15;
            wl_compositor_poll();
        }
        look();
        for (int i = 0; i < MEMORIES; i++) fold_number(users[i]);
        record_fold("end");
    }
    return 0;
}
