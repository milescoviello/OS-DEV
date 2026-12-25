#include "wayland.h"
#include "unixsock.h"
#include "console.h"
#include "fb.h"
#include "string.h"
#include "timer.h"
#include "task.h"
#include "app.h"
#include "kheap.h"
#include "xkbmap.h"

#define WL_SOCK_PATH "/disk2/run/wayland-0"

#define WL_MAXCLIENT 8
#define WL_INBUF     16384
#define WL_OUTBUF 262144

#define WL_DISPLAY_ID 1

#define WL_DISPLAY_SYNC          0
#define WL_DISPLAY_GET_REGISTRY  1
#define WL_DISPLAY_EV_ERROR      0
#define WL_DISPLAY_EV_DELETE_ID  1
#define WL_REGISTRY_BIND         0
#define WL_REGISTRY_EV_GLOBAL    0
#define WL_CALLBACK_EV_DONE      0
#define WL_COMPOSITOR_CREATE_SURFACE 0
#define WL_COMPOSITOR_CREATE_REGION  1
#define WL_SHM_CREATE_POOL       0
#define WL_SHM_RELEASE           1
#define WL_SHM_EV_FORMAT         0
#define WL_SHM_ERR_INVALID_FD    2
#define WL_SHM_POOL_CREATE_BUFFER 0
#define WL_SHM_POOL_DESTROY       1
#define WL_SHM_POOL_RESIZE        2
#define WL_SURFACE_DESTROY       0
#define WL_SURFACE_ATTACH        1
#define WL_SURFACE_DAMAGE        2
#define WL_SURFACE_FRAME         3
#define WL_SURFACE_COMMIT        6
unsigned long g_wl_shm_mismatch, g_wl_shm_ok;
extern uint64_t vmm_translate(uint64_t virt);
extern int app_memfd_mapper_at(int mfd, unsigned long off, uint64_t *out_va, uint64_t *out_phys);
#define WL_BUFFER_DESTROY        0
#define WL_BUFFER_EV_RELEASE     0
#define WL_REGION_DESTROY        0
#define XDG_WM_BASE_DESTROY           0
#define XDG_WM_BASE_CREATE_POSITIONER 1
#define XDG_WM_BASE_GET_XDG_SURFACE 2
#define XDG_WM_BASE_PONG            3
#define XDG_SURFACE_DESTROY         0
#define XDG_SURFACE_GET_TOPLEVEL    1
#define XDG_SURFACE_GET_POPUP       2
#define XDG_SURFACE_ACK_CONFIGURE   4
#define XDG_SURFACE_EV_CONFIGURE    0
#define XDG_TOPLEVEL_DESTROY        0
#define XDG_TOPLEVEL_SET_TITLE      2
#define XDG_TOPLEVEL_SET_MAXIMIZED    9
#define XDG_TOPLEVEL_UNSET_MAXIMIZED 10
#define XDG_STATE_MAXIMIZED   1
#define XDG_STATE_ACTIVATED   4
#define XDG_TOPLEVEL_EV_CONFIGURE   0
#define XDG_POPUP_DESTROY           0
#define XDG_POSITIONER_DESTROY      0
#define WL_SEAT_GET_POINTER      0
#define WL_SEAT_GET_KEYBOARD     1
#define WL_SEAT_RELEASE          3
#define WL_POINTER_SET_CURSOR    0
#define WL_POINTER_RELEASE       1
#define WL_KEYBOARD_RELEASE      0
#define WL_SEAT_EV_CAPABILITIES  0
#define WL_SEAT_EV_NAME          1
#define WL_SEAT_CAP_POINTER      1
#define WL_SEAT_CAP_KEYBOARD     2
#define WL_POINTER_EV_ENTER      0
#define WL_POINTER_EV_LEAVE      1
#define WL_POINTER_EV_MOTION     2
#define WL_POINTER_EV_BUTTON     3
unsigned long g_inpreg_calls, g_inpreg_obj;
#define WL_SURFACE_EV_ENTER      0
#define WL_POINTER_EV_AXIS       4
#define WL_POINTER_EV_AXIS_SOURCE   6
#define WL_POINTER_EV_AXIS_STOP     7
#define WL_POINTER_EV_AXIS_DISCRETE 8
#define WL_AXIS_SOURCE_WHEEL        0
#define WL_AXIS_VERTICAL            0
#define WL_POINTER_EV_FRAME      5
#define WL_KEYBOARD_EV_KEYMAP    0
#define WL_KEYBOARD_EV_ENTER     1
#define WL_KEYBOARD_EV_LEAVE     2
#define WL_KEYBOARD_EV_KEY       3
#define WL_KEYBOARD_EV_MODIFIERS 4

static void wl_inlat_start(void);
static void wl_inlat_stop_for(int slot);
static void wl_inlat_woke(int slot);
#define WL_KEYBOARD_EV_REPEAT    5
#define WL_KEYBOARD_KEYMAP_NONE  0

#define WL_OUTPUT_EV_GEOMETRY    0
#define WL_OUTPUT_EV_MODE        1
#define WL_OUTPUT_EV_DONE        2
#define WL_OUTPUT_EV_SCALE       3
#define WL_OUTPUT_EV_NAME        4
#define WL_OUTPUT_EV_DESCRIPTION 5
#define WL_OUTPUT_MODE_CURRENT   0x1
#define WL_OUTPUT_MODE_PREFERRED 0x2
#define WL_DDM_CREATE_DATA_SOURCE 0
#define WL_DDM_GET_DATA_DEVICE    1
#define WL_SUBCOMP_DESTROY        0
#define WL_SUBCOMP_GET_SUBSURFACE 1
#define WL_SUBSURFACE_DESTROY     0
#define WL_DATA_SOURCE_DESTROY    1
#define WL_DATA_DEVICE_RELEASE    2
#define WL_OUTPUT_RELEASE         0

#define WL_SHM_FORMAT_ARGB8888   0
#define WL_SHM_FORMAT_XRGB8888   1

enum wl_kind { WLK_NONE = 0, WLK_COMPOSITOR, WLK_SHM, WLK_SEAT, WLK_XDG_WM_BASE,
               WLK_SURFACE, WLK_SHM_POOL, WLK_BUFFER,
               WLK_XDG_SURFACE, WLK_XDG_TOPLEVEL, WLK_POINTER, WLK_KEYBOARD,
               WLK_OUTPUT, WLK_DDM, WLK_DATA_DEVICE, WLK_DATA_SOURCE,
               WLK_SUBCOMPOSITOR, WLK_SUBSURFACE,
               WLK_REGION, WLK_XDG_POPUP, WLK_XDG_POSITIONER,
               WLK_ACTIVATION, WLK_ACTIVATION_TOKEN,
               WLK_DRM };

enum wl_role { WLR_NONE = 0,
               WLR_TOPLEVEL,
               WLR_POPUP,
               WLR_SUBSURFACE,
               WLR_CURSOR };

struct wl_global { const char *iface; uint32_t version; int kind; };
static const struct wl_global g_globals[] = {
    { "wl_compositor",           4, WLK_COMPOSITOR },
    { "wl_subcompositor",        1, WLK_SUBCOMPOSITOR },
    { "wl_data_device_manager",  3, WLK_DDM },
    { "wl_shm",                  1, WLK_SHM },
    { "wl_output",               4, WLK_OUTPUT },
    { "wl_seat",                 7, WLK_SEAT },
    { "xdg_wm_base",             3, WLK_XDG_WM_BASE },
    { "xdg_activation_v1",       1, WLK_ACTIVATION },
    { "wl_drm",                  2, WLK_DRM },
};
#define WL_NGLOBAL (int)(sizeof(g_globals) / sizeof(g_globals[0]))

#define WL_MAXOBJ 512
#define WL_MAXSEATRES 8
struct wl_object {
    uint32_t id;
    int      kind;
    uint8_t *base; unsigned long size;
    uint32_t off, width, height, stride, format;
    int      shmchk;
    unsigned long cap;
    int      mfd;
    int      rgn_any;
    int      rgn_x, rgn_y, rgn_w, rgn_h;
    int      in_rgn_set;
    int      in_any, in_x, in_y, in_w, in_h;
    uint32_t attached;
    int      attach_set;
    int      role;
    uint32_t role_id;
    uint32_t version;
    uint32_t link;
    uint32_t frame_cb;
    uint32_t parent;
    int32_t  sub_x, sub_y;
};

struct wl_client {
    int      used;
    int      ep;
    uint8_t  in[WL_INBUF];
    uint8_t  out[WL_OUTBUF];
    int      outlen;
    unsigned long sent;
    unsigned long nin;
    int      inlen;
    uint32_t registry;
    uint32_t serial;
    uint32_t pointer, keyboard;
    uint32_t ptrs[WL_MAXSEATRES]; uint8_t ptrv[WL_MAXSEATRES]; int nptr;
    uint32_t kbds[WL_MAXSEATRES]; uint8_t kbdv[WL_MAXSEATRES]; int nkbd;
    uint32_t surface;
    uint32_t output;
    uint32_t surf_entered;
    uint32_t ptr_surface;
    int      ptr_ox, ptr_oy;
    int      ptr_in, kbd_in;
    uint32_t seat_version;
    char     title[64];
    struct { uint32_t tl; char s[64]; } tl_title[8];
    struct wl_object obj[WL_MAXOBJ]; int nobj;
};
static struct wl_client g_cl[WL_MAXCLIENT];
static int g_listener = -1;
int g_wl_verbose;

#define WL_COMMIT_SEEN 64
static int commit_say(unsigned sid) {
    static unsigned long n;
    static unsigned seen[WL_COMMIT_SEEN]; static unsigned nseen;
    n++;
    if (g_wl_verbose) return 1;
    for (unsigned i = 0; i < nseen; i++) if (seen[i] == sid) goto repeat;
    if (nseen < WL_COMMIT_SEEN) seen[nseen++] = sid;
    return 1;
repeat:
    if (n <= 8) return 1;
    if ((n % 512) == 0) { kprintf("[wl] (commit log rate-limited: %lu frames so far)\n", n); return 1; }
    return 0;
}
static unsigned g_nconn, g_nmsg, g_nglobal, g_ncommit;
static unsigned g_frame_ticks, g_frame_done, g_frame_done_commit, g_frame_req;
static unsigned g_nsurface;
static unsigned g_nrole;
static unsigned g_ndestroy;
static unsigned g_nprotoerr;

static struct wl_object *obj_find(struct wl_client *c, uint32_t id) {
    if (!id) return 0;
    for (int i = 0; i < c->nobj; i++) if (c->obj[i].id == id) return &c->obj[i];
    return 0;
}
static struct wl_object *obj_find_kind(struct wl_client *c, uint32_t id, int kind) {
    struct wl_object *o = obj_find(c, id);
    return (o && o->kind == kind) ? o : 0;
}
static struct wl_object *obj_add(struct wl_client *c, uint32_t id, int kind) {
    struct wl_object *o = 0;
    for (int i = 0; i < c->nobj; i++) if (!c->obj[i].id) { o = &c->obj[i]; break; }
    if (!o) {
        if (c->nobj >= WL_MAXOBJ) { kprintf("[wl] object table full\n"); return 0; }
        o = &c->obj[c->nobj++];
    }
    for (unsigned b = 0; b < sizeof *o; b++) ((char *)o)[b] = 0;
    o->id = id; o->kind = kind; o->mfd = -1;
    return o;
}

static int wl_surface_rank_ex(const struct wl_object *o, int has_content) {
    if (o->kind != WLK_SURFACE) return 0;
    int mapped = o->base && o->width && o->height && o->stride;
    if (!mapped && !has_content) return 0;
    switch (o->role) {
    case WLR_TOPLEVEL:   return 3;
    case WLR_NONE:       return mapped ? 2 : 0;
    case WLR_POPUP:
    case WLR_SUBSURFACE: return mapped ? 1 : 0;
    default:             return 0;
    }
}
static int wl_has_mapped_child(struct wl_client *c, uint32_t id) {
    for (int j = 0; j < c->nobj; j++) {
        struct wl_object *o = &c->obj[j];
        if (!o->id || o->kind != WLK_SURFACE || o->parent != id) continue;
        if (o->base && o->width && o->height && o->stride) return 1;
        for (int k = 0; k < c->nobj; k++) {
            struct wl_object *g = &c->obj[k];
            if (!g->id || g->kind != WLK_SURFACE || g->parent != o->id) continue;
            if (g->base && g->width && g->height && g->stride) return 1;
        }
    }
    return 0;
}
static struct wl_object *wl_draw_surface(struct wl_client **owner) {
    struct wl_object *best = 0; int bestrank = 0; struct wl_client *bestc = 0;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (!c->used) continue;
        for (int j = 0; j < c->nobj; j++) {
            struct wl_object *o = &c->obj[j];
            int r = wl_surface_rank_ex(o, wl_has_mapped_child(c, o->id));
            if (!r) continue;
            if (r > bestrank) { best = o; bestrank = r; bestc = c; }
            else if (r == bestrank && c == bestc && best && o->id < best->id) best = o;
        }
    }
    if (owner) *owner = bestc;
    return best;
}

const uint32_t *wl_surface_pixels(uint32_t *w, uint32_t *h, uint32_t *stride) {
    struct wl_object *o = wl_draw_surface(0);
    if (!o) return 0;
    if (w) *w = o->width;
    if (h) *h = o->height;
    if (stride) *stride = o->stride;
    return (const uint32_t *)o->base;
}

static int wl_layers_of(struct wl_client *c, struct wl_object *root, struct wl_layer *out, int max);
void wl_largest_window(uint32_t *w, uint32_t *h) {
    uint32_t bw = 0, bh = 0;
    for (int ci = 0; ci < WL_MAXCLIENT; ci++) {
        uint32_t cw = 0, ch = 0;
        wl_client_extent(ci, &cw, &ch);
        if ((unsigned long)cw * ch > (unsigned long)bw * bh) { bw = cw; bh = ch; }
    }
    if (w) *w = bw;
    if (h) *h = bh;
}
int wl_client_used(int ci) {
    return ci >= 0 && ci < WL_MAXCLIENT && g_cl[ci].used;
}
int wl_client_count(void) { return WL_MAXCLIENT; }

static struct wl_object *wl_client_root(struct wl_client *c) {
    if (!c || !c->used) return 0;
    struct wl_object *best = 0; int bestrank = 0;
    for (int j = 0; j < c->nobj; j++) {
        struct wl_object *o = &c->obj[j];
        int r = wl_surface_rank_ex(o, wl_has_mapped_child(c, o->id));
        if (!r) continue;
        if (r > bestrank) { best = o; bestrank = r; }
        else if (r == bestrank && best && o->id < best->id) best = o;
    }
    return best;
}

int wl_client_layers(int ci, struct wl_layer *out, int max) {
    if (!wl_client_used(ci) || !out || max <= 0) return 0;
    struct wl_client *c = &g_cl[ci];
    struct wl_object *root = wl_client_root(c);
    if (!root) return 0;
    return wl_layers_of(c, root, out, max);
}

void wl_client_extent(int ci, uint32_t *w, uint32_t *h) {
    struct wl_layer l[24];
    int n = wl_client_layers(ci, l, 24);
    int maxx = 0, maxy = 0;
    for (int i = 0; i < n; i++) {
        int rx = l[i].x + (int)l[i].w, ry = l[i].y + (int)l[i].h;
        if (rx > maxx) maxx = rx;
        if (ry > maxy) maxy = ry;
    }
    if (w) *w = maxx > 0 ? (uint32_t)maxx : 0;
    if (h) *h = maxy > 0 ? (uint32_t)maxy : 0;
}

int wl_client_pid(int ci) {
    if (!wl_client_used(ci)) return -1;
    return unix_peer_pid(g_cl[ci].ep);
}

static int wl_client_has_shell(int ci) {
    if (!wl_client_used(ci)) return 0;
    struct wl_client *c = &g_cl[ci];
    for (int j = 0; j < c->nobj; j++)
        if (c->obj[j].id && c->obj[j].kind == WLK_XDG_WM_BASE) return 1;
    return 0;
}

int wl_client_window_ready(int ci) {
    if (!wl_client_used(ci)) return 0;
    struct wl_client *c = &g_cl[ci];
    int has_shell = 0;
    for (int j = 0; j < c->nobj; j++) {
        struct wl_object *o = &c->obj[j];
        if (!o->id) continue;
        if (o->kind == WLK_XDG_WM_BASE) has_shell = 1;
        if (o->kind == WLK_SURFACE && o->role == WLR_TOPLEVEL) return 1;
    }
    if (has_shell) return 0;
    for (int k = 0; k < WL_MAXCLIENT; k++)
        if (k != ci && wl_client_has_shell(k)) return 0;
    return 1;
}

const char *wl_client_title_of(int ci) {
    if (!wl_client_used(ci)) return "";
    struct wl_client *c = &g_cl[ci];
    struct wl_object *o = wl_client_root(c);
    if (!o) return "";
    if (o->role == WLR_TOPLEVEL && o->role_id)
        for (int i = 0; i < (int)(sizeof c->tl_title / sizeof c->tl_title[0]); i++)
            if (c->tl_title[i].tl == o->role_id && c->tl_title[i].s[0])
                return c->tl_title[i].s;
    return c->title[0] ? c->title : "Wayland client";
}

static int wl_layers_of(struct wl_client *c, struct wl_object *root, struct wl_layer *out, int max) {
    int n = 0;
    if (root->base && root->width && root->height && root->stride) {
        out[n].x = 0; out[n].y = 0;
        out[n].w = root->width; out[n].h = root->height;
        out[n].stride = root->stride;
        out[n].format = root->format;
        out[n].px = (const uint32_t *)root->base;
        n++;
    }
    struct { uint32_t id; int x, y; } gen[16], next[16];
    int ngen = 1; gen[0].id = root->id; gen[0].x = 0; gen[0].y = 0;
    for (int depth = 0; depth < 4 && ngen && n < max; depth++) {
        int nnext = 0;
        for (int j = 0; j < c->nobj && n < max; j++) {
            struct wl_object *o = &c->obj[j];
            if (!o->id || o->kind != WLK_SURFACE || !o->parent) continue;
            int px = 0, py = 0, isChild = 0;
            for (int g = 0; g < ngen; g++)
                if (o->parent == gen[g].id) { isChild = 1; px = gen[g].x; py = gen[g].y; break; }
            if (!isChild) continue;
            int ax = px + o->sub_x, ay = py + o->sub_y;
            if (nnext < 16) { next[nnext].id = o->id; next[nnext].x = ax; next[nnext].y = ay; nnext++; }
            if (!o->base || !o->width || !o->height || !o->stride) continue;
            out[n].x = ax; out[n].y = ay;
            out[n].w = o->width; out[n].h = o->height;
            out[n].stride = o->stride;
            out[n].format = o->format;
            out[n].px = (const uint32_t *)o->base;
            n++;
        }
        ngen = nnext;
        for (int g = 0; g < ngen; g++) gen[g] = next[g];
    }
    return n;
}

int wl_layers(struct wl_layer *out, int max) {
    struct wl_client *c = 0;
    struct wl_object *root = wl_draw_surface(&c);
    if (!root || !c || !out || max <= 0) return 0;
    return wl_layers_of(c, root, out, max);
}

void wl_window_extent(uint32_t *w, uint32_t *h) {
    struct wl_layer l[24];
    int n = wl_layers(l, 24);
    int maxx = 0, maxy = 0;
    for (int i = 0; i < n; i++) {
        int rx = l[i].x + (int)l[i].w, ry = l[i].y + (int)l[i].h;
        if (rx > maxx) maxx = rx;
        if (ry > maxy) maxy = ry;
    }
    if (w) *w = maxx > 0 ? (uint32_t)maxx : 0;
    if (h) *h = maxy > 0 ? (uint32_t)maxy : 0;
}

const char *wl_surface_title(void) {
    struct wl_client *c = 0;
    struct wl_object *o = wl_draw_surface(&c);
    if (!o || !c) return "";
    if (o->role == WLR_TOPLEVEL && o->role_id)
        for (int i = 0; i < (int)(sizeof c->tl_title / sizeof c->tl_title[0]); i++)
            if (c->tl_title[i].tl == o->role_id && c->tl_title[i].s[0])
                return c->tl_title[i].s;
    return c->title[0] ? c->title : "Wayland client";
}

unsigned wl_commits(void)      { return g_ncommit; }
unsigned wl_surfaces(void)     { return g_nsurface; }
unsigned wl_roles(void)        { return g_nrole; }
unsigned wl_destroys(void)     { return g_ndestroy; }
unsigned wl_proto_errors(void) { return g_nprotoerr; }
uint32_t wl_last_pixel(void) {
    struct wl_object *o = wl_draw_surface(0);
    return o ? ((uint32_t)o->base[0] | ((uint32_t)o->base[1] << 8) |
                ((uint32_t)o->base[2] << 16) | ((uint32_t)o->base[3] << 24)) : 0;
}

int wl_content_dirty(void) {
    static unsigned seen;
    unsigned now = g_ncommit;
    if (now == seen) return 0;
    seen = now;
    return 1;
}
uint32_t wl_last_width(void)  { struct wl_object *o = wl_draw_surface(0); return o ? o->width : 0; }
uint32_t wl_last_height(void) { struct wl_object *o = wl_draw_surface(0); return o ? o->height : 0; }

unsigned wl_clients_connected(void) { return g_nconn; }
unsigned wl_messages_handled(void)  { return g_nmsg; }
unsigned wl_globals_sent(void)      { return g_nglobal; }

static uint32_t rd32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}
static void wr32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v; p[1] = (uint8_t)(v >> 8); p[2] = (uint8_t)(v >> 16); p[3] = (uint8_t)(v >> 24);
}

static volatile int g_wl_out_lock;
static inline uint64_t wl_out_take(void) {
    uint64_t fl;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(fl) :: "memory");
    while (__atomic_exchange_n(&g_wl_out_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return fl;
}
static inline void wl_out_give(uint64_t fl) {
    __atomic_store_n(&g_wl_out_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(fl) : "memory", "cc");
}

static void wl_flush_locked(struct wl_client *c);
static void wl_flush(struct wl_client *c);
static void wl_send(struct wl_client *c, uint32_t obj, uint16_t opcode,
                    const uint8_t *body, int blen) {
    uint8_t msg[512];
    int total = 8 + blen;
    if (total > (int)sizeof msg) return;
    wr32(msg + 0, obj);
    wr32(msg + 4, ((uint32_t)total << 16) | opcode);
    for (int i = 0; i < blen; i++) msg[8 + i] = body[i];
    uint64_t ofl = wl_out_take();
    if (c->outlen + total > WL_OUTBUF) {
        kprintf("[wl] output queue FULL (%d bytes): dropping obj=%u op=%u size=%d, "
                "the connection is now desynced\n", c->outlen, obj, opcode, total);
        wl_out_give(ofl);
        return;
    }
    for (int i = 0; i < total; i++) c->out[c->outlen + i] = msg[i];
    c->outlen += total;
    if (g_wl_verbose) {
        kprintf("[wl] -> obj=%u op=%u size=%d :", obj, opcode, total);
        for (int i = 0; i < total; i++) kprintf(" %02x", msg[i]);
        kprintf("\n");
    }
    wl_flush_locked(c);
    wl_out_give(ofl);
}

static void wl_flush(struct wl_client *c) {
    uint64_t fl = wl_out_take();
    wl_flush_locked(c);
    wl_out_give(fl);
}
static void wl_flush_locked(struct wl_client *c) {
    int sent_any = 0;
    while (c->outlen > 0) {
        long n = unix_send_ex(c->ep, c->out, (unsigned long)c->outlen, 1);
        if (n <= 0) break;
        sent_any = 1;
        c->sent += (unsigned long)n;
        if (n >= c->outlen) { c->outlen = 0; break; }
        for (int i = 0; i + (int)n < c->outlen; i++) c->out[i] = c->out[i + (int)n];
        c->outlen -= (int)n;
    }
    if (sent_any) app_unix_peer_ready(c->ep ^ 1);
}

static int put_string(uint8_t *b, int p, const char *s) {
    int n = 0; while (s[n]) n++;
    int len = n + 1;
    wr32(b + p, (uint32_t)len); p += 4;
    for (int i = 0; i < n; i++) b[p + i] = (uint8_t)s[i];
    b[p + n] = 0;
    p += len;
    while (p & 3) b[p++] = 0;
    return p;
}

int g_wl_drm_enable;

static int wl_global_enabled(int idx) {
    return !(g_globals[idx].kind == WLK_DRM && !g_wl_drm_enable);
}

static void send_global(struct wl_client *c, int idx) {
    uint8_t body[128];
    int p = 0;
    wr32(body + p, (uint32_t)(idx + 1)); p += 4;
    p = put_string(body, p, g_globals[idx].iface);
    wr32(body + p, g_globals[idx].version); p += 4;
    wl_send(c, c->registry, WL_REGISTRY_EV_GLOBAL, body, p);
    g_nglobal++;
}

static const char *wl_kind_name(int k) {
    switch (k) {
    case WLK_COMPOSITOR: return "wl_compositor";
    case WLK_SHM: return "wl_shm";
    case WLK_SHM_POOL: return "wl_shm_pool";
    case WLK_BUFFER: return "wl_buffer";
    case WLK_SURFACE: return "wl_surface";
    case WLK_SEAT: return "wl_seat";
    case WLK_POINTER: return "wl_pointer";
    case WLK_KEYBOARD: return "wl_keyboard";
    case WLK_XDG_WM_BASE: return "xdg_wm_base";
    case WLK_DRM: return "wl_drm";
    case WLK_ACTIVATION: return "xdg_activation_v1";
    case WLK_ACTIVATION_TOKEN: return "xdg_activation_token_v1";
    case WLK_XDG_SURFACE: return "xdg_surface";
    case WLK_XDG_TOPLEVEL: return "xdg_toplevel";
    case WLK_OUTPUT: return "wl_output";
    case WLK_DDM: return "wl_data_device_manager";
    case WLK_DATA_DEVICE: return "wl_data_device";
    case WLK_DATA_SOURCE: return "wl_data_source";
    case WLK_SUBCOMPOSITOR: return "wl_subcompositor";
    case WLK_SUBSURFACE: return "wl_subsurface";
    case WLK_NONE: return "an object we never created";
    default: return "?";
    }
}
static struct { int kind; int op; } g_unhandled[64];
static int g_nunhandled;
static void wl_unhandled(int kind, uint32_t obj, int opcode) {
    for (int i = 0; i < g_nunhandled; i++)
        if (g_unhandled[i].kind == kind && g_unhandled[i].op == opcode) return;
    if (g_nunhandled < 64) {
        g_unhandled[g_nunhandled].kind = kind;
        g_unhandled[g_nunhandled].op = opcode;
        g_nunhandled++;
    }
    kprintf("[wl] UNHANDLED request: %s(id %u).opcode %d -- the client gets no reply\n",
            wl_kind_name(kind), obj, opcode);
}
unsigned wl_unhandled_count(void) { return (unsigned)g_nunhandled; }

static void wl_post_error(struct wl_client *c, uint32_t obj, uint32_t code, const char *msg) {
    uint8_t b[256]; int p = 0;
    wr32(b + p, obj);  p += 4;
    wr32(b + p, code); p += 4;
    p = put_string(b, p, msg);
    wl_send(c, WL_DISPLAY_ID, WL_DISPLAY_EV_ERROR, b, p);
    g_nprotoerr++;
    kprintf("[wl] protocol error posted on object %u: code %u, \"%s\"\n", obj, code, msg);
}

static const char *wl_role_name(int r) {
    switch (r) {
    case WLR_TOPLEVEL:   return "toplevel";
    case WLR_POPUP:      return "popup";
    case WLR_SUBSURFACE: return "subsurface";
    case WLR_CURSOR:     return "cursor";
    default:             return "no role";
    }
}

static void wl_surface_unmap(struct wl_object *sf) {
    sf->base = 0; sf->size = 0;
    sf->off = sf->width = sf->height = sf->stride = sf->format = 0;
    if (sf->mfd >= 0) { app_memfd_obj_unref(sf->mfd); sf->mfd = -1; }
}

static struct wl_object *wl_role_surface(struct wl_client *c, struct wl_object *o) {
    switch (o->kind) {
    case WLK_XDG_SURFACE:
    case WLK_SUBSURFACE:
        return obj_find_kind(c, o->link, WLK_SURFACE);
    case WLK_XDG_TOPLEVEL:
    case WLK_XDG_POPUP: {
        struct wl_object *xs = obj_find_kind(c, o->link, WLK_XDG_SURFACE);
        return xs ? obj_find_kind(c, xs->link, WLK_SURFACE) : 0;
    }
    default: return 0;
    }
}

static void wl_give_role(struct wl_client *c, uint32_t sid, int role, uint32_t role_id) {
    struct wl_object *sf = obj_find_kind(c, sid, WLK_SURFACE);
    if (!sf) return;
    if (sf->role != WLR_NONE && sf->role != role) {
        kprintf("[wl] surface %u already has the %s role; refusing to make it a %s\n",
                sid, wl_role_name(sf->role), wl_role_name(role));
        return;
    }
    if (sf->role == WLR_NONE) g_nrole++;
    sf->role = role; sf->role_id = role_id;
    kprintf("[wl] surface %u is a %s (role object %u)\n", sid, wl_role_name(role), role_id);
}

static void wl_seat_res_add(struct wl_client *c, uint32_t id, uint32_t ver, int kbd) {
    if (!id) return;
    uint32_t *v = kbd ? c->kbds : c->ptrs;
    uint8_t  *w = kbd ? c->kbdv : c->ptrv;
    int      *n = kbd ? &c->nkbd : &c->nptr;
    for (int i = 0; i < *n; i++) if (v[i] == id) { w[i] = (uint8_t)ver; return; }
    if (*n >= WL_MAXSEATRES) {
        kprintf("[wl] client ep %d has %d %s resources already -- NOT tracking id %u, "
                "it will receive no input\n", c->ep, *n, kbd ? "keyboard" : "pointer", id);
        return;
    }
    v[*n] = id; w[*n] = (uint8_t)ver; (*n)++;
}
static void wl_seat_res_del(struct wl_client *c, uint32_t id, int kbd) {
    uint32_t *v = kbd ? c->kbds : c->ptrs;
    uint8_t  *w = kbd ? c->kbdv : c->ptrv;
    int      *n = kbd ? &c->nkbd : &c->nptr;
    for (int i = 0; i < *n; i++)
        if (v[i] == id) {
            for (int j = i; j < *n - 1; j++) { v[j] = v[j + 1]; w[j] = w[j + 1]; }
            (*n)--;
            return;
        }
}

static void wl_role_gone(struct wl_client *c, struct wl_object *role) {
    struct wl_object *sf = wl_role_surface(c, role);
    if (!sf) return;
    if (!sf->role_id || sf->role_id == role->id) { sf->role = WLR_NONE; sf->role_id = 0; }
    wl_surface_unmap(sf);
}

static int wl_destructor_op(int kind) {
    switch (kind) {
    case WLK_SURFACE:        return WL_SURFACE_DESTROY;
    case WLK_BUFFER:         return WL_BUFFER_DESTROY;
    case WLK_REGION:         return WL_REGION_DESTROY;
    case WLK_SUBSURFACE:     return WL_SUBSURFACE_DESTROY;
    case WLK_SUBCOMPOSITOR:  return WL_SUBCOMP_DESTROY;
    case WLK_XDG_WM_BASE:    return XDG_WM_BASE_DESTROY;
    case WLK_XDG_SURFACE:    return XDG_SURFACE_DESTROY;
    case WLK_XDG_TOPLEVEL:   return XDG_TOPLEVEL_DESTROY;
    case WLK_XDG_POPUP:      return XDG_POPUP_DESTROY;
    case WLK_XDG_POSITIONER: return XDG_POSITIONER_DESTROY;
    case WLK_KEYBOARD:       return WL_KEYBOARD_RELEASE;
    case WLK_OUTPUT:         return WL_OUTPUT_RELEASE;
    case WLK_SHM_POOL:       return WL_SHM_POOL_DESTROY;
    case WLK_POINTER:        return WL_POINTER_RELEASE;
    case WLK_SHM:            return WL_SHM_RELEASE;
    case WLK_DATA_SOURCE:    return WL_DATA_SOURCE_DESTROY;
    case WLK_DATA_DEVICE:    return WL_DATA_DEVICE_RELEASE;
    case WLK_SEAT:           return WL_SEAT_RELEASE;
    default:                 return -1;
    }
}

static void wl_destroy_obj(struct wl_client *c, struct wl_object *o) {
    uint32_t id = o->id;
    int kind = o->kind;
    switch (kind) {
    case WLK_SURFACE:
        if (c->surface == id) { c->surface = 0; c->ptr_in = c->kbd_in = 0; }
        if (c->ptr_surface == id) { c->ptr_surface = 0; c->ptr_in = 0; }
        if (c->surf_entered == id) c->surf_entered = 0;
        if (o->mfd >= 0) { app_memfd_obj_unref(o->mfd); o->mfd = -1; }
        break;
    case WLK_BUFFER:
        for (int i = 0; i < c->nobj; i++)
            if (c->obj[i].id && c->obj[i].kind == WLK_SURFACE && c->obj[i].attached == id)
                { c->obj[i].attached = 0; c->obj[i].attach_set = 0; }
        if (o->mfd >= 0) { app_memfd_obj_unref(o->mfd); o->mfd = -1; }
        break;
    case WLK_SHM_POOL:
        if (o->mfd >= 0) { app_memfd_obj_unref(o->mfd); o->mfd = -1; }
        break;
    case WLK_XDG_SURFACE:
    case WLK_XDG_TOPLEVEL:
    case WLK_XDG_POPUP:
    case WLK_SUBSURFACE:
        wl_role_gone(c, o);
        if (kind == WLK_XDG_TOPLEVEL)
            for (int i = 0; i < (int)(sizeof c->tl_title / sizeof c->tl_title[0]); i++)
                if (c->tl_title[i].tl == id) { c->tl_title[i].tl = 0; c->tl_title[i].s[0] = 0; }
        break;
    case WLK_POINTER:
        wl_seat_res_del(c, id, 0);
        if (c->pointer  == id) { c->pointer  = c->nptr ? c->ptrs[c->nptr - 1] : 0; }
        if (!c->nptr) c->ptr_in = 0;
        break;
    case WLK_KEYBOARD:
        wl_seat_res_del(c, id, 1);
        if (c->keyboard == id) { c->keyboard = c->nkbd ? c->kbds[c->nkbd - 1] : 0; }
        if (!c->nkbd) c->kbd_in = 0;
        break;
    default: break;
    }
    for (int i = 0; i < c->nobj; i++)
        if (c->obj[i].id && c->obj[i].link == id) c->obj[i].link = 0;
    for (unsigned b = 0; b < sizeof *o; b++) ((char *)o)[b] = 0;
    o->mfd = -1;
    g_ndestroy++;
    uint8_t d[4]; wr32(d, id);
    wl_send(c, WL_DISPLAY_ID, WL_DISPLAY_EV_DELETE_ID, d, 4);
    if (g_wl_verbose) kprintf("[wl] destroyed %s@%u\n", wl_kind_name(kind), id);
}

static void wl_client_release(struct wl_client *c) {
    int freed = 0;
    for (int i = 0; i < c->nobj; i++) {
        if (!c->obj[i].id) continue;
        if (c->obj[i].mfd >= 0) { app_memfd_obj_unref(c->obj[i].mfd); c->obj[i].mfd = -1; freed++; }
        c->obj[i].id = 0;
    }
    c->nobj = 0; c->inlen = 0; c->outlen = 0; c->registry = 0;
    c->surface = 0; c->pointer = 0; c->keyboard = 0; c->ptr_in = 0; c->kbd_in = 0;
    c->nptr = 0; c->nkbd = 0;
    if (freed)
        kprintf("[wl] client ep %d released %d shared-memory reference(s) on disconnect\n", c->ep, freed);
    unix_close(c->ep);
    c->ep = -1;
    c->used = 0;
}

static void wl_toplevel_configure(struct wl_client *c, struct wl_object *o, uint32_t tid,
                                  uint32_t w, uint32_t h, int maximized) {
    uint8_t b[32]; int p = 0;
    wr32(b + p, w); p += 4;
    wr32(b + p, h); p += 4;
    if (maximized) {
        wr32(b + p, 8); p += 4;
        wr32(b + p, XDG_STATE_MAXIMIZED); p += 4;
        wr32(b + p, XDG_STATE_ACTIVATED); p += 4;
    } else {
        wr32(b + p, 4); p += 4;
        wr32(b + p, XDG_STATE_ACTIVATED); p += 4;
    }
    wl_send(c, tid, XDG_TOPLEVEL_EV_CONFIGURE, b, p);
    uint8_t sb[4]; wr32(sb, ++c->serial);
    wl_send(c, o->id, XDG_SURFACE_EV_CONFIGURE, sb, 4);
}

static void wl_kbd_enter(struct wl_client *c);
static int wl_focus_client(void);
static uint32_t g_wl_watch_colour;
static unsigned g_wl_page_best, g_wl_page_commits, g_wl_commits_seen;
void wl_page_watch(uint32_t argb) { g_wl_watch_colour = argb; }

#define WL_FPS_TRACK 8
static struct { unsigned id, w, h, n; } g_fps[WL_FPS_TRACK];
static unsigned      g_fps_nt;
static unsigned long g_fps_t0;
static unsigned      g_fps_last;
unsigned wl_fps_last(void) { return g_fps_last; }

static void wl_fps_note(unsigned id, unsigned w, unsigned h) {
    unsigned long now = timer_ms();
    if (!g_fps_t0) { g_fps_t0 = now; return; }
    int f = -1;
    for (unsigned i = 0; i < g_fps_nt; i++) if (g_fps[i].id == id) { f = (int)i; break; }
    if (f < 0 && g_fps_nt < WL_FPS_TRACK) { f = (int)g_fps_nt++; g_fps[f].id = id; g_fps[f].n = 0; }
    if (f >= 0) { g_fps[f].w = w; g_fps[f].h = h; g_fps[f].n++; }

    if (now - g_fps_t0 < 1000) return;
    {   unsigned long dt = now - g_fps_t0;
        int best = -1; unsigned tot = 0;
        for (unsigned i = 0; i < g_fps_nt; i++) {
            tot += g_fps[i].n;
            if (g_fps[i].n && (best < 0 || g_fps[i].n > g_fps[best].n)) best = (int)i;
        }
        if (best >= 0) {
            unsigned rate = (unsigned)((unsigned long)g_fps[best].n * 1000ul / dt);
            g_fps_last = rate;
            kprintf("[fps] %lu ms: surface %u %ux%u committed %u frame(s) = %u fps "
                    "(busiest of %u tracked, %u commit(s) in total)\n",
                    dt, g_fps[best].id, g_fps[best].w, g_fps[best].h,
                    g_fps[best].n, rate, g_fps_nt, tot);
        }
        for (unsigned i = 0; i < g_fps_nt; i++) g_fps[i].n = 0;
        g_fps_t0 = now;
    }
}

static int wl_str_arg(int alen, int off, const uint8_t *args, uint32_t *slen, int *next) {
    if (off < 0 || (int64_t)off + 4 > alen) return -1;
    uint32_t n = rd32(args + off);
    uint64_t end = (uint64_t)off + 4 + (((uint64_t)n + 3) & ~(uint64_t)3);
    if (end > (uint64_t)alen) return -1;
    if (slen) *slen = n;
    if (next) *next = (int)end;
    return 0;
}

static void wl_dispatch(struct wl_client *c, const uint8_t *m, int len) {
    wl_inlat_woke((int)(c - g_cl));
    uint32_t obj = rd32(m + 0);
    uint32_t sz_op = rd32(m + 4);
    uint16_t opcode = (uint16_t)(sz_op & 0xFFFF);
    if (g_wl_verbose) kprintf("[wl] <- obj=%u op=%u size=%d\n", obj, opcode, len);
    const uint8_t *args = m + 8;
    int alen = len - 8;
    g_nmsg++;
    c->nin++;

    if (obj == WL_DISPLAY_ID && opcode == WL_DISPLAY_GET_REGISTRY && alen >= 4) {
        c->registry = rd32(args);
        for (int i = 0; i < WL_NGLOBAL; i++) if (wl_global_enabled(i)) send_global(c, i);
        return;
    }
    if (obj == WL_DISPLAY_ID && opcode == WL_DISPLAY_SYNC && alen >= 4) {
        uint32_t cb = rd32(args);
        uint8_t body[4]; wr32(body, 0);
        wl_send(c, cb, WL_CALLBACK_EV_DONE, body, 4);
        uint8_t d[4]; wr32(d, cb);
        wl_send(c, WL_DISPLAY_ID, WL_DISPLAY_EV_DELETE_ID, d, 4);
        return;
    }
    if (c->registry && obj == c->registry && opcode == WL_REGISTRY_BIND && alen >= 4) {
        uint32_t name = rd32(args + 0);
        int p;
        if (wl_str_arg(alen, 4, args, 0, &p) < 0) return;
        uint32_t ver = (p + 4 <= alen) ? rd32(args + p) : 1;
        p += 4;
        if (p + 4 > alen) return;
        uint32_t nid = rd32(args + p);
        int kind = WLK_NONE;
        if (name >= 1 && name <= (uint32_t)WL_NGLOBAL) kind = g_globals[name - 1].kind;
        struct wl_object *bo = obj_add(c, nid, kind);
        if (bo) bo->version = ver;
        if (kind == WLK_SEAT) c->seat_version = ver;
        kprintf("[wl] bind %s -> id %u\n",
                (name >= 1 && name <= (uint32_t)WL_NGLOBAL) ? g_globals[name - 1].iface : "?", nid);
        if (kind == WLK_DRM) {
            uint8_t d[64]; int dp = 0;
            dp = put_string(d, dp, "/dev/dri/renderD128");
            wl_send(c, nid, 0 , d, dp);
            {   static const uint32_t fmts[] = { 0x34325241u , 0x34325258u };
                for (unsigned k = 0; k < sizeof fmts / sizeof fmts[0]; k++) {
                    uint8_t f[8]; wr32(f, fmts[k]);
                    wl_send(c, nid, 1 , f, 4);
                }
            }
            {   uint8_t cap[8]; wr32(cap, 1u );
                wl_send(c, nid, 3 , cap, 4);
            }
            kprintf("[wl] wl_drm: told the client to use /dev/dri/renderD128 "
                    "(render node, PRIME) -- it can now pick hardware\n");
        }
        if (kind == WLK_OUTPUT) {
            c->output = nid;
            uint32_t ow = fb_width(), oh = fb_height();
            uint8_t g[96]; int gp = 0;
            wr32(g + gp, 0); gp += 4;
            wr32(g + gp, 0); gp += 4;
            wr32(g + gp, (uint32_t)(ow / 4)); gp += 4;
            wr32(g + gp, (uint32_t)(oh / 4)); gp += 4;
            wr32(g + gp, 0); gp += 4;
            gp = put_string(g, gp, "OS-DEV");
            gp = put_string(g, gp, "Framebuffer");
            wr32(g + gp, 0); gp += 4;
            wl_send(c, nid, WL_OUTPUT_EV_GEOMETRY, g, gp);
            uint8_t m[16]; int mp = 0;
            wr32(m + mp, WL_OUTPUT_MODE_CURRENT | WL_OUTPUT_MODE_PREFERRED); mp += 4;
            wr32(m + mp, ow); mp += 4;
            wr32(m + mp, oh); mp += 4;
            wr32(m + mp, 60000); mp += 4;
            wl_send(c, nid, WL_OUTPUT_EV_MODE, m, mp);
            uint8_t sc[4]; wr32(sc, 1);
            wl_send(c, nid, WL_OUTPUT_EV_SCALE, sc, 4);
            if (ver >= 4) {
                uint8_t nb2[64]; int np2 = put_string(nb2, 0, "OSDEV-1");
                wl_send(c, nid, WL_OUTPUT_EV_NAME, nb2, np2);
                uint8_t db[64]; int dp = put_string(db, 0, "OS-DEV built-in display");
                wl_send(c, nid, WL_OUTPUT_EV_DESCRIPTION, db, dp);
            }
            wl_send(c, nid, WL_OUTPUT_EV_DONE, 0, 0);
        }
        if (kind == WLK_SEAT) {
            uint8_t cb2[4];
            wr32(cb2, WL_SEAT_CAP_POINTER | WL_SEAT_CAP_KEYBOARD);
            wl_send(c, nid, WL_SEAT_EV_CAPABILITIES, cb2, 4);
            if (ver >= 2) {
                uint8_t nb[64]; int np = put_string(nb, 0, "osdev-seat0");
                wl_send(c, nid, WL_SEAT_EV_NAME, nb, np);
            }
        }
        if (kind == WLK_SHM) {
            uint8_t b[4];
            wr32(b, WL_SHM_FORMAT_ARGB8888); wl_send(c, nid, WL_SHM_EV_FORMAT, b, 4);
            wr32(b, WL_SHM_FORMAT_XRGB8888); wl_send(c, nid, WL_SHM_EV_FORMAT, b, 4);
        }
        return;
    }

    struct wl_object *o = obj_find(c, obj);
    if (!o) { wl_unhandled(WLK_NONE, obj, opcode); return; }

    if (opcode == wl_destructor_op(o->kind)) { wl_destroy_obj(c, o); return; }

    if (o->kind == WLK_COMPOSITOR && opcode == WL_COMPOSITOR_CREATE_SURFACE && alen >= 4) {
        uint32_t sid = rd32(args);
        obj_add(c, sid, WLK_SURFACE);
        if (!c->surface) c->surface = sid;
        g_nsurface++;
        kprintf("[wl] surface %u created (client ep %d, %u so far)\n", sid, c->ep, g_nsurface);
        return;
    }
    if (o->kind == WLK_COMPOSITOR && opcode == WL_COMPOSITOR_CREATE_REGION && alen >= 4) {
        obj_add(c, rd32(args), WLK_REGION);
        return;
    }
    if (o->kind == WLK_SHM && opcode == WL_SHM_CREATE_POOL && alen >= 8) {
        uint32_t nid = rd32(args + 0);
        uint32_t size = rd32(args + 4);
        struct wl_object *po = obj_add(c, nid, WLK_SHM_POOL);
        if (!po) return;
        void *base = 0; unsigned long msz = 0; int mi = -1;
        if (app_scm_take_memfd_idx(c->ep, &base, &msz, &mi) == 0) {
            po->base = (uint8_t *)base;
            po->size = msz < size ? msz : size;
            po->mfd  = mi;
            po->cap  = po->size;
            unsigned long mcap = 0;
            if (app_memfd_obj_info(mi, 0, 0, &mcap) == 0 && mcap > po->cap) po->cap = mcap;
            kprintf("[wl] shm pool %u: %lu bytes of the client's own memory (%lu usable)\n",
                    nid, po->size, po->cap);
        } else {
            kprintf("[wl] shm pool %u: NO descriptor arrived (SCM_RIGHTS missing)\n", nid);
        }
        return;
    }
    if (o->kind == WLK_SHM_POOL && opcode == WL_SHM_POOL_RESIZE && alen >= 4) {
        uint32_t want = rd32(args + 0);
        void *nb = 0; unsigned long mcap = 0;
        if (o->mfd >= 0 && app_memfd_obj_info(o->mfd, &nb, 0, &mcap) == 0) {
            o->base = (uint8_t *)nb;
            o->cap  = mcap;
        }
        if ((unsigned long)want <= o->size) {
            kprintf("[wl] shm pool %u: resize to %u is not bigger than the current %lu -- "
                    "the protocol only allows growing\n", o->id, want, o->size);
            wl_post_error(c, o->id, WL_SHM_ERR_INVALID_FD,
                          "wl_shm_pool.resize can only make a pool bigger");
            return;
        }
        if ((unsigned long)want > o->cap) {
            kprintf("[wl] shm pool %u: resize to %u but the backing memfd owns only %lu bytes -- "
                    "the client's own ftruncate/fallocate must have failed (MEMFD_MAX is the "
                    "remaining reason it can). Refusing rather than reading past the pool.\n",
                    o->id, want, o->cap);
            wl_post_error(c, o->id, WL_SHM_ERR_INVALID_FD,
                          "the file behind this pool is smaller than the requested size");
            return;
        }
        o->size = want;
        for (int i = 0; i < c->nobj; i++)
            if (c->obj[i].id && c->obj[i].kind == WLK_BUFFER && c->obj[i].link == o->id) {
                c->obj[i].base = o->base; c->obj[i].size = o->size;
            }
        kprintf("[wl] shm pool %u: resized to %lu bytes\n", o->id, o->size);
        return;
    }
    if (o->kind == WLK_SHM_POOL && opcode == WL_SHM_POOL_CREATE_BUFFER && alen >= 24) {
        struct wl_object *bo = obj_add(c, rd32(args + 0), WLK_BUFFER);
        if (!bo) return;
        bo->base   = o->base; bo->size = o->size;
        bo->link   = o->id;
        bo->mfd = o->mfd;
        if (bo->mfd >= 0) app_memfd_obj_ref(bo->mfd);
        bo->off    = rd32(args + 4);
        bo->width  = rd32(args + 8);
        bo->height = rd32(args + 12);
        bo->stride = rd32(args + 16);
        bo->format = rd32(args + 20);
        uint64_t need = (uint64_t)bo->off + (uint64_t)bo->stride * bo->height;
        if (!bo->width || !bo->height || bo->width > 16384 || bo->height > 16384 ||
            (uint64_t)bo->stride < (uint64_t)bo->width * 4 ||
            (bo->format != WL_SHM_FORMAT_ARGB8888 && bo->format != WL_SHM_FORMAT_XRGB8888) ||
            need > (uint64_t)bo->size) {
            static int told;
            if (told++ < 8)
                kprintf("[wl] refusing shm buffer %u: %ux%u stride %u format %u at %u in a %lu-byte pool\n",
                        bo->id, bo->width, bo->height, bo->stride, bo->format, bo->off,
                        (unsigned long)bo->size);
            bo->width = bo->height = bo->stride = 0;
        }
        return;
    }
    if (o->kind == WLK_DDM && opcode == WL_DDM_CREATE_DATA_SOURCE && alen >= 4) {
        obj_add(c, rd32(args), WLK_DATA_SOURCE);
        return;
    }
    if (o->kind == WLK_DDM && opcode == WL_DDM_GET_DATA_DEVICE && alen >= 8) {
        obj_add(c, rd32(args + 0), WLK_DATA_DEVICE);
        return;
    }
    if (o->kind == WLK_SUBCOMPOSITOR && opcode == WL_SUBCOMP_GET_SUBSURFACE && alen >= 12) {
        uint32_t sid = rd32(args + 4);
        uint32_t pid = rd32(args + 8);
        struct wl_object *ss = obj_add(c, rd32(args + 0), WLK_SUBSURFACE);
        if (ss) {
            ss->link = sid;
            wl_give_role(c, sid, WLR_SUBSURFACE, ss->id);
            struct wl_object *child = obj_find_kind(c, sid, WLK_SURFACE);
            if (child) { child->parent = pid; child->sub_x = child->sub_y = 0; }
            kprintf("[wl] subsurface %u: surface %u is now a child of surface %u\n",
                    ss->id, sid, pid);
        }
        return;
    }
    if (o->kind == WLK_SUBSURFACE && opcode == 1 && alen >= 8) {
        struct wl_object *child = obj_find_kind(c, o->link, WLK_SURFACE);
        if (child) { child->sub_x = (int32_t)rd32(args + 0); child->sub_y = (int32_t)rd32(args + 4); }
        return;
    }
    if (o->kind == WLK_SUBSURFACE && (opcode == 2 || opcode == 3 || opcode == 4 || opcode == 5)) {
        return;
    }
    if (o->kind == WLK_POINTER && opcode == WL_POINTER_SET_CURSOR && alen >= 8) {
        uint32_t sid = rd32(args + 4);
        if (sid) wl_give_role(c, sid, WLR_CURSOR, o->id);
        return;
    }
    if (o->kind == WLK_SEAT && opcode == WL_SEAT_GET_POINTER && alen >= 4) {
        c->pointer = rd32(args);
        struct wl_object *po = obj_add(c, c->pointer, WLK_POINTER);
        if (po) po->version = o->version ? o->version : 1;
        wl_seat_res_add(c, c->pointer, o->version ? o->version : 1, 0);
        kprintf("[wl] client ep %d asked the seat for a POINTER (id %u, seat v%u) "
                "-- it now holds %d pointer resource(s)\n",
                c->ep, c->pointer, o->version, c->nptr);
        return;
    }
    if (o->kind == WLK_SEAT && opcode == WL_SEAT_GET_KEYBOARD && alen >= 4) {
        c->keyboard = rd32(args);
        struct wl_object *ko = obj_add(c, c->keyboard, WLK_KEYBOARD);
        if (ko) ko->version = o->version ? o->version : 1;
        wl_seat_res_add(c, c->keyboard, o->version ? o->version : 1, 1);
        kprintf("[wl] client ep %d asked the seat for a KEYBOARD (id %u, seat v%u) "
                "-- it now holds %d keyboard resource(s)\n",
                c->ep, c->keyboard, o->version, c->nkbd);
        unsigned long klen = 0; while (osdev_xkb_keymap[klen]) klen++;
        klen++;
        if (app_scm_give_kernel_memfd(c->ep, "osdev-keymap", osdev_xkb_keymap, klen) == 0) {
            uint8_t kb[8];
            wr32(kb + 0, 1);
            wr32(kb + 4, (uint32_t)klen);
            wl_send(c, c->keyboard, WL_KEYBOARD_EV_KEYMAP, kb, 8);
            kprintf("[wl] sent xkb keymap (%u bytes) as a memfd\n", (unsigned)klen);
        } else {
            kprintf("[wl] could not hand over the keymap\n");
        }
        uint8_t ri[8];
        wr32(ri + 0, 25); wr32(ri + 4, 400);
        if ((o->version ? o->version : 1) >= 4)
            wl_send(c, c->keyboard, WL_KEYBOARD_EV_REPEAT, ri, 8);
        return;
    }
    if (o->kind == WLK_XDG_WM_BASE && opcode == XDG_WM_BASE_GET_XDG_SURFACE && alen >= 8) {
        struct wl_object *xs = obj_add(c, rd32(args + 0), WLK_XDG_SURFACE);
        if (xs) xs->link = rd32(args + 4);
        return;
    }
    if (o->kind == WLK_XDG_WM_BASE && opcode == XDG_WM_BASE_CREATE_POSITIONER && alen >= 4) {
        obj_add(c, rd32(args + 0), WLK_XDG_POSITIONER);
        return;
    }
    if (o->kind == WLK_XDG_POSITIONER && opcode == 1 && alen >= 8) {
        o->width = rd32(args + 0); o->height = rd32(args + 4);
        return;
    }
    if (o->kind == WLK_XDG_SURFACE && opcode == XDG_SURFACE_GET_POPUP && alen >= 12) {
        uint32_t pid = rd32(args + 0);
        struct wl_object *ps = obj_find_kind(c, rd32(args + 8), WLK_XDG_POSITIONER);
        struct wl_object *pp = obj_add(c, pid, WLK_XDG_POPUP);
        if (pp) { pp->link = o->id; wl_give_role(c, o->link, WLR_POPUP, pid); }
        uint8_t pb[16]; int pq = 0;
        wr32(pb + pq, 0); pq += 4;
        wr32(pb + pq, 0); pq += 4;
        wr32(pb + pq, ps && ps->width  ? ps->width  : 1); pq += 4;
        wr32(pb + pq, ps && ps->height ? ps->height : 1); pq += 4;
        wl_send(c, pid, 0 , pb, pq);
        uint8_t sb2[4]; wr32(sb2, ++c->serial);
        wl_send(c, o->id, XDG_SURFACE_EV_CONFIGURE, sb2, 4);
        return;
    }
    if (o->kind == WLK_XDG_SURFACE && opcode == XDG_SURFACE_GET_TOPLEVEL && alen >= 4) {
        uint32_t tid = rd32(args + 0);
        struct wl_object *tl = obj_add(c, tid, WLK_XDG_TOPLEVEL);
        if (tl) tl->link = o->id;
        wl_give_role(c, o->link, WLR_TOPLEVEL, tid);
        if (o->link && c->surface != o->link) {
            c->surface = o->link; c->ptr_in = c->kbd_in = 0;
        }
        wl_toplevel_configure(c, o, tid, 0, 0, 0);
        return;
    }
    if (o->kind == WLK_ACTIVATION && opcode == 1 && alen >= 4) {
        uint32_t nid = rd32(args + 0);
        if (obj_add(c, nid, WLK_ACTIVATION_TOKEN))
            kprintf("[wl] xdg_activation: token object %u created\n", nid);
        return;
    }
    if (o->kind == WLK_ACTIVATION && opcode == 2 && alen >= 4) {
        int after;
        uint32_t sid = (wl_str_arg(alen, 0, args, 0, &after) == 0 && after + 4 <= alen)
                       ? rd32(args + after) : 0;
        kprintf("[wl] xdg_activation: activate surface %u -- granting keyboard focus\n", sid);
        wl_kbd_enter(c);
        return;
    }
    if (o->kind == WLK_ACTIVATION_TOKEN) {
        if (opcode == 3) {
            static uint32_t g_tok;
            char tok[24]; int tp = 0;
            const char *pre = "osdev-";
            while (pre[tp]) { tok[tp] = pre[tp]; tp++; }
            uint32_t v = ++g_tok;
            char dg[12]; int nd = 0;
            do { dg[nd++] = (char)('0' + v % 10); v /= 10; } while (v);
            while (nd) tok[tp++] = dg[--nd];
            tok[tp] = 0;
            uint8_t b[32]; int p2 = put_string(b, 0, tok);
            wl_send(c, obj, 0 , b, p2);
            kprintf("[wl] xdg_activation: token committed -> done(\"%s\")\n", tok);
            return;
        }
        if (opcode == 0 || opcode == 1 || opcode == 2) return;
        if (opcode == 4) { wl_destroy_obj(c, o); return; }
    }
    if (o->kind == WLK_XDG_TOPLEVEL &&
        (opcode == XDG_TOPLEVEL_SET_MAXIMIZED || opcode == XDG_TOPLEVEL_UNSET_MAXIMIZED)) {
        int maxi = (opcode == XDG_TOPLEVEL_SET_MAXIMIZED);
        uint32_t mw = maxi ? fb_width() : 0, mh = maxi ? fb_height() : 0;
        struct wl_object *surf = 0;
        for (int i = 0; i < c->nobj; i++)
            if (c->obj[i].id == o->link && c->obj[i].kind == WLK_XDG_SURFACE)
                { surf = &c->obj[i]; break; }
        if (!surf) surf = o;
        kprintf("[wl] xdg_toplevel %s -> configure %ux%u with states\n",
                maxi ? "set_maximized" : "unset_maximized", mw, mh);
        wl_toplevel_configure(c, surf, obj, mw, mh, maxi);
        return;
    }
    if (o->kind == WLK_XDG_TOPLEVEL && opcode == XDG_TOPLEVEL_SET_TITLE && alen >= 4) {
        uint32_t slen = 0;
        if (wl_str_arg(alen, 0, args, &slen, 0) == 0 && slen > 0) {
            unsigned n = slen - 1;
            if (n > sizeof c->title - 1) n = sizeof c->title - 1;
            for (unsigned i = 0; i < n; i++) c->title[i] = (char)args[4 + i];
            c->title[n] = 0;
            int nt = (int)(sizeof c->tl_title / sizeof c->tl_title[0]), slot = -1;
            for (int i = 0; i < nt; i++) if (c->tl_title[i].tl == o->id) { slot = i; break; }
            if (slot < 0) for (int i = 0; i < nt; i++) if (!c->tl_title[i].tl) { slot = i; break; }
            if (slot >= 0) {
                c->tl_title[slot].tl = o->id;
                for (unsigned i = 0; i <= n; i++) c->tl_title[slot].s[i] = c->title[i];
            }
            kprintf("[wl] toplevel title: \"%s\"\n", c->title);
        }
        return;
    }
    if (o->kind == WLK_XDG_SURFACE && opcode == XDG_SURFACE_ACK_CONFIGURE) return;

    if (o->kind == WLK_SURFACE && opcode == WL_SURFACE_ATTACH && alen >= 4) {
        o->attached = rd32(args + 0);
        o->attach_set = 1;
        return;
    }
    if (o->kind == WLK_SURFACE && opcode == 5 ) {
        uint32_t rid = (alen >= 4) ? rd32(args) : 0;
        g_inpreg_calls++;
        if (rid) g_inpreg_obj++;
        o->in_rgn_set = rid ? 1 : 0;
        o->in_any = 0;
        if (rid) {
            for (int j = 0; j < c->nobj; j++)
                if (c->obj[j].id == rid && c->obj[j].kind == WLK_REGION) {
                    o->in_any = c->obj[j].rgn_any;
                    o->in_x = c->obj[j].rgn_x; o->in_y = c->obj[j].rgn_y;
                    o->in_w = c->obj[j].rgn_w; o->in_h = c->obj[j].rgn_h;
                    break;
                }
        }
        static int shown;
        if (shown < 12) { shown++;
            kprintf("[wl] set_input_region on surface %u (%ux%u) -> %s [%d,%d %dx%d]\n",
                    o->id, o->width, o->height,
                    !rid ? "NULL (whole surface)"
                         : (o->in_any ? "a region WITH area" : "an EMPTY region -- takes no input"),
                    o->in_x, o->in_y, o->in_w, o->in_h); }
        return;
    }
    if (o->kind == WLK_SURFACE && (opcode == WL_SURFACE_DAMAGE || opcode == 4 ||
                                   opcode == 7 ||
                                   opcode == 8 || opcode == 9 ||
                                   opcode == 10 )) return;
    if (o->kind == WLK_REGION) {
        if (opcode == 1 && alen >= 16) {
            int rx = (int)rd32(args), ry = (int)rd32(args + 4);
            int rw = (int)rd32(args + 8), rh = (int)rd32(args + 12);
            if (rw > 0 && rh > 0) {
                if (!o->rgn_any) { o->rgn_x = rx; o->rgn_y = ry; o->rgn_w = rw; o->rgn_h = rh; o->rgn_any = 1; }
                else {
                    int x0 = o->rgn_x < rx ? o->rgn_x : rx;
                    int y0 = o->rgn_y < ry ? o->rgn_y : ry;
                    int x1 = (o->rgn_x + o->rgn_w) > (rx + rw) ? (o->rgn_x + o->rgn_w) : (rx + rw);
                    int y1 = (o->rgn_y + o->rgn_h) > (ry + rh) ? (o->rgn_y + o->rgn_h) : (ry + rh);
                    o->rgn_x = x0; o->rgn_y = y0; o->rgn_w = x1 - x0; o->rgn_h = y1 - y0;
                }
            }
        }
        return;
    }
    if (o->kind == WLK_XDG_POSITIONER) return;
    if (o->kind == WLK_XDG_SURFACE && opcode == 3 ) return;
    if (o->kind == WLK_SURFACE && opcode == WL_SURFACE_FRAME && alen >= 4) {
        o->frame_cb = rd32(args + 0);
        g_frame_req++;
        return;
    }
    if (o->kind == WLK_SURFACE && opcode == WL_SURFACE_COMMIT) {
        struct wl_object *b = obj_find_kind(c, o->attached, WLK_BUFFER);
        if (o->attach_set && !o->attached) {
            wl_surface_unmap(o);
            o->attach_set = 0;
            kprintf("[wl] commit: surface %u attached NULL -- unmapped\n", o->id);
        } else if (o->attach_set && o->attached && !b) {
            kprintf("[wl] commit: surface %u attached object %u, which is NOT a live "
                    "wl_buffer -- the frame is being DROPPED\n", o->id, o->attached);
            o->attach_set = 0;
        } else if (b && !(b->base && b->height && b->stride)) {
            kprintf("[wl] commit: surface %u buffer %u is unusable (base %lx %ux%u stride %u) "
                    "-- the frame is being DROPPED\n", o->id, b->id,
                    (unsigned long)b->base, b->width, b->height, b->stride);
            o->attach_set = 0;
        } else if (b && b->base && b->height && b->stride) {
            unsigned long need = (unsigned long)b->off + (unsigned long)b->stride * b->height;
            if (need <= b->size) {
                if (o->mfd != b->mfd) {
                    if (o->mfd >= 0) app_memfd_obj_unref(o->mfd);
                    o->mfd = b->mfd;
                    if (o->mfd >= 0) app_memfd_obj_ref(o->mfd);
                }
                o->base   = b->base + b->off;
                o->size   = b->size - b->off;
                o->off    = 0;
                o->width  = b->width; o->height = b->height;
                o->stride = b->stride; o->format = b->format;
                g_ncommit++;
                wl_fps_note(o->id, o->width, o->height);
                {   static unsigned nth;
                    int loud = (nth++ % 64) == 0;
                    {
                        unsigned long need2 = (unsigned long)b->stride * b->height;
                        unsigned nz = 0, seen = 0, pagepx = 0, pageseen = 0;
                        if (loud && need2 <= o->size) {
                            for (unsigned y = 0; y < b->height; y += 16)
                                for (unsigned x = 0; x < b->width; x += 16) {
                                    uint32_t px = rd32(o->base + (unsigned long)y * b->stride + (unsigned long)x * 4);
                                    if (px & 0x00FFFFFFu) nz++;
                                    seen++;
                                    if (g_wl_watch_colour && y >= 92) {
                                        pageseen++;
                                        if ((px & 0x00FFFFFFu) ==
                                            (g_wl_watch_colour & 0x00FFFFFFu)) pagepx++;
                                    }
                                }
                        }
                        if (pageseen) {
                            unsigned pct = pagepx * 100 / pageseen;
                            if (pct > g_wl_page_best) g_wl_page_best = pct;
                            if (pct >= 50) g_wl_page_commits++;
                            g_wl_commits_seen++;
                        }
                        if (b->mfd >= 0 && !b->shmchk) {
                            b->shmchk = 1;
                            void *mb = 0;
                            unsigned long moff = 0;
                            if (app_memfd_obj_info(b->mfd, &mb, 0, 0) == 0 && mb &&
                                (uint8_t *)o->base >= (uint8_t *)mb)
                                moff = (unsigned long)((uint8_t *)o->base - (uint8_t *)mb);
                            uint64_t kp = vmm_translate((uint64_t)o->base);
                            uint64_t up = 0, uva = 0;
                            int upid = app_memfd_mapper_at(b->mfd, moff, &uva, &up);
                            if (kp && up && kp != up) {
                                g_wl_shm_mismatch++;
                                kprintf("[wl] ** THE COMPOSITOR IS NOT READING THE CLIENT'S "
                                        "MEMORY: memfd %d, compositor heap %lx -> phys %lx, "
                                        "client pid %d va %lx -> phys %lx. Every pixel blitted "
                                        "from this buffer is memory the client never wrote. **\n",
                                        b->mfd, (unsigned long)o->base, (unsigned long)kp,
                                        upid, (unsigned long)uva, (unsigned long)up);
                            } else if (kp && up) {
                                g_wl_shm_ok++;
                            }
                        }
                        uint32_t mid = 0;
                        if (need2 <= o->size && b->height && b->width)
                            mid = rd32(o->base + (unsigned long)(b->height / 2) * b->stride + (unsigned long)(b->width / 2) * 4);
                        wl_inlat_stop_for((int)(c - g_cl));
                        if (commit_say(o->id)) {
                            if (loud)
                                kprintf("[wl] commit: %ux%u stride %u format %u -> first 0x%08x mid 0x%08x, "
                                        "%u/%u sampled pixels have colour (surface %u, %s)\n",
                                        b->width, b->height, b->stride, b->format, rd32(o->base), mid,
                                        nz, seen, o->id, wl_role_name(o->role));
                            else
                                kprintf("[wl] commit: %ux%u stride %u format %u -> first 0x%08x "
                                        "(surface %u, %s)\n",
                                        b->width, b->height, b->stride, b->format, rd32(o->base),
                                        o->id, wl_role_name(o->role));
                        }
                    }
                }
            } else {
                kprintf("[wl] commit: buffer claims %lu bytes but the pool holds %lu -- refusing\n",
                        need, b->size);
            }
            o->attach_set = 0;
            wl_send(c, b->id, WL_BUFFER_EV_RELEASE, 0, 0);
        }
        if (o->frame_cb) {
            uint8_t ts[4]; uint32_t ms = (uint32_t)(timer_ticks() * 10u);
            ts[0] = (uint8_t)ms; ts[1] = (uint8_t)(ms >> 8);
            ts[2] = (uint8_t)(ms >> 16); ts[3] = (uint8_t)(ms >> 24);
            wl_send(c, o->frame_cb, WL_CALLBACK_EV_DONE, ts, 4);
            uint8_t dq[4]; wr32(dq, o->frame_cb);
            wl_send(c, WL_DISPLAY_ID, WL_DISPLAY_EV_DELETE_ID, dq, 4);
            o->frame_cb = 0;
            g_frame_done_commit++;
        }
        return;
    }
    wl_unhandled(o->kind, obj, opcode);
}

static int g_st_fail, g_st_checks;
static void st_ck(const char *what, int ok) {
    g_st_checks++;
    if (!ok) g_st_fail++;
    kprintf("WLSELFTEST: %s -- %s\n", ok ? "ok" : "FAIL", what);
}

static void st_req(struct wl_client *c, uint32_t obj, uint16_t op, const uint32_t *a, int n) {
    uint8_t m[128];
    int total = 8 + 4 * n;
    wr32(m + 0, obj);
    wr32(m + 4, ((uint32_t)total << 16) | op);
    for (int i = 0; i < n; i++) wr32(m + 8 + 4 * i, a[i]);
    wl_dispatch(c, m, total);
}
static void st_title(struct wl_client *c, uint32_t tl, const char *t) {
    uint8_t m[128];
    int p = put_string(m, 8, t);
    wr32(m + 0, tl);
    wr32(m + 4, ((uint32_t)p << 16) | XDG_TOPLEVEL_SET_TITLE);
    wl_dispatch(c, m, p);
}
static int st_seen(struct wl_client *c, uint32_t obj, uint16_t op, uint32_t a0, int check_a0) {
    int off = 0;
    while (off + 8 <= c->outlen) {
        uint32_t o = rd32(c->out + off);
        uint32_t so = rd32(c->out + off + 4);
        int sz = (int)(so >> 16);
        uint16_t opc = (uint16_t)(so & 0xFFFF);
        if (sz < 8 || off + sz > c->outlen) break;
        if (o == obj && opc == op &&
            (!check_a0 || (sz >= 12 && rd32(c->out + off + 8) == a0))) return 1;
        off += sz;
    }
    return 0;
}
static int st_streq(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}
static void st_fill(uint8_t *p, int npix, uint32_t v) {
    for (int i = 0; i < npix; i++) wr32(p + 4 * i, v);
}

void wl_selftest(void) {
    unsigned s_nmsg = g_nmsg, s_ncommit = g_ncommit, s_nglobal = g_nglobal;
    unsigned s_ndestroy = g_ndestroy, s_nproto = g_nprotoerr, s_nconn = g_nconn;
    int s_nunh = g_nunhandled;
    int slot = -1;
    for (int i = 0; i < WL_MAXCLIENT; i++) if (!g_cl[i].used) { slot = i; break; }
    if (slot < 0) { kprintf("WLSELFTEST: FAIL -- no free client slot\n"); return; }
    struct wl_client *c = &g_cl[slot];
    for (unsigned b = 0; b < sizeof *c; b++) ((char *)c)[b] = 0;
    c->used = 1;
    c->ep = -1;
    g_st_fail = 0; g_st_checks = 0;

    const unsigned long PSZ = 64 * 1024;
    uint8_t *pool = kmalloc(PSZ);
    if (!pool) { kprintf("WLSELFTEST: FAIL -- out of memory\n"); c->used = 0; return; }
    for (unsigned long i = 0; i < PSZ; i++) pool[i] = 0;
    st_fill(pool + 0,     32 * 16, 0x11223344u);
    st_fill(pool + 4096,  24 * 24, 0xCC00CC00u);
    st_fill(pool + 8192,  48 *  8, 0x33333333u);

    obj_add(c, 2, WLK_COMPOSITOR);
    obj_add(c, 3, WLK_XDG_WM_BASE);
    obj_add(c, 4, WLK_SEAT);
    struct wl_object *po = obj_add(c, 10, WLK_SHM_POOL);
    po->base = pool; po->size = 16384; po->cap = PSZ; po->mfd = -1;

    uint32_t a[6];
    a[0]=20; a[1]=0;    a[2]=32; a[3]=16; a[4]=128; a[5]=0; st_req(c, 10, WL_SHM_POOL_CREATE_BUFFER, a, 6);
    a[0]=21; a[1]=4096; a[2]=24; a[3]=24; a[4]=96;  a[5]=0; st_req(c, 10, WL_SHM_POOL_CREATE_BUFFER, a, 6);
    a[0]=22; a[1]=8192; a[2]=48; a[3]=8;  a[4]=192; a[5]=0; st_req(c, 10, WL_SHM_POOL_CREATE_BUFFER, a, 6);
    a[0]=30; st_req(c, 2, WL_COMPOSITOR_CREATE_SURFACE, a, 1);
    a[0]=31; st_req(c, 2, WL_COMPOSITOR_CREATE_SURFACE, a, 1);
    a[0]=32; st_req(c, 2, WL_COMPOSITOR_CREATE_SURFACE, a, 1);
    a[0]=40; a[1]=30; st_req(c, 3, XDG_WM_BASE_GET_XDG_SURFACE, a, 2);
    a[0]=41;          st_req(c, 40, XDG_SURFACE_GET_TOPLEVEL, a, 1);
    st_title(c, 41, "window one");
    a[0]=50; st_req(c, 4, WL_SEAT_GET_POINTER, a, 1);
    a[0]=1; a[1]=31; a[2]=12; a[3]=12; st_req(c, 50, WL_POINTER_SET_CURSOR, a, 4);

    uint32_t w = 0, h = 0, st = 0;
    st_ck("a surface with no committed buffer is not drawn", wl_surface_pixels(&w, &h, &st) == 0);

    a[0]=20; a[1]=0; a[2]=0; st_req(c, 30, WL_SURFACE_ATTACH, a, 3);
    st_req(c, 30, WL_SURFACE_COMMIT, 0, 0);
    const uint32_t *px = wl_surface_pixels(&w, &h, &st);
    st_ck("the committed toplevel is the drawn surface (32x16, stride 128)",
          px && w == 32 && h == 16 && st == 128 && px[0] == 0x11223344u);
    st_ck("wl_buffer.release was sent for the committed buffer",
          st_seen(c, 20, WL_BUFFER_EV_RELEASE, 0, 0));
    st_ck("the title comes from that toplevel", st_streq(wl_surface_title(), "window one"));

    a[0]=21; a[1]=0; a[2]=0; st_req(c, 31, WL_SURFACE_ATTACH, a, 3);
    st_req(c, 31, WL_SURFACE_COMMIT, 0, 0);
    px = wl_surface_pixels(&w, &h, &st);
    st_ck("a CURSOR committing last does NOT become the window's contents",
          px && w == 32 && h == 16 && px[0] == 0x11223344u);

    a[0]=42; a[1]=32; st_req(c, 3, XDG_WM_BASE_GET_XDG_SURFACE, a, 2);
    a[0]=43;          st_req(c, 42, XDG_SURFACE_GET_TOPLEVEL, a, 1);
    st_title(c, 43, "window two");
    a[0]=22; a[1]=0; a[2]=0; st_req(c, 32, WL_SURFACE_ATTACH, a, 3);
    st_req(c, 32, WL_SURFACE_COMMIT, 0, 0);
    px = wl_surface_pixels(&w, &h, &st);
    st_ck("a second toplevel does not displace the first", px && w == 32 && h == 16);
    st_ck("and the title is still the first window's", st_streq(wl_surface_title(), "window one"));

    int nobj_before = c->nobj;
    st_req(c, 30, WL_SURFACE_DESTROY, 0, 0);
    st_ck("wl_display.delete_id was sent for the destroyed surface",
          st_seen(c, WL_DISPLAY_ID, WL_DISPLAY_EV_DELETE_ID, 30, 1));
    px = wl_surface_pixels(&w, &h, &st);
    st_ck("destroying the drawn surface promotes the other toplevel (48x8)",
          px && w == 48 && h == 8 && st == 192 && px[0] == 0x33333333u);
    st_ck("...and the titlebar follows it", st_streq(wl_surface_title(), "window two"));

    a[0]=30; st_req(c, 2, WL_COMPOSITOR_CREATE_SURFACE, a, 1);
    st_ck("a destroyed object's table slot is reused, not leaked",
          c->nobj == nobj_before);
    struct wl_object *re = obj_find(c, 30);
    st_ck("and the reused slot carries none of the old object's state",
          re && re->role == WLR_NONE && re->width == 0 && re->base == 0 &&
          re->link == 0 && re->attached == 0);

    st_req(c, 43, XDG_TOPLEVEL_DESTROY, 0, 0);
    st_ck("destroying an xdg_toplevel unmaps its surface, and no cursor takes over",
          wl_surface_pixels(&w, &h, &st) == 0);

    a[0]=44; a[1]=30; st_req(c, 3, XDG_WM_BASE_GET_XDG_SURFACE, a, 2);
    a[0]=45;          st_req(c, 44, XDG_SURFACE_GET_TOPLEVEL, a, 1);
    a[0]=21; a[1]=0; a[2]=0; st_req(c, 30, WL_SURFACE_ATTACH, a, 3);
    st_req(c, 30, WL_SURFACE_COMMIT, 0, 0);
    st_ck("a remapped surface is drawn again", wl_surface_pixels(&w, &h, &st) != 0);
    a[0]=0; a[1]=0; a[2]=0; st_req(c, 30, WL_SURFACE_ATTACH, a, 3);
    st_req(c, 30, WL_SURFACE_COMMIT, 0, 0);
    st_ck("attaching NULL and committing unmaps it", wl_surface_pixels(&w, &h, &st) == 0);

    unsigned perr = g_nprotoerr;
    a[0]=32768; st_req(c, 10, WL_SHM_POOL_RESIZE, a, 1);
    struct wl_object *b21 = obj_find(c, 21);
    st_ck("wl_shm_pool.resize grows the pool within the object's capacity",
          po->size == 32768 && b21 && b21->size == 32768 && g_nprotoerr == perr);
    a[0]=1048576; st_req(c, 10, WL_SHM_POOL_RESIZE, a, 1);
    st_ck("a resize past the backing memfd is refused, not believed",
          po->size == 32768 && g_nprotoerr == perr + 1);
    st_ck("...and the client is told with wl_display.error",
          st_seen(c, WL_DISPLAY_ID, WL_DISPLAY_EV_ERROR, 10, 1));
    a[0]=4096; st_req(c, 10, WL_SHM_POOL_RESIZE, a, 1);
    st_ck("a SHRINKING resize is refused too", po->size == 32768 && g_nprotoerr == perr + 2);

    st_ck("every request this test sent had a handler", g_nunhandled == s_nunh);

    c->nobj = 0; c->used = 0; c->ep = -1;
    kfree(pool);
    g_nmsg = s_nmsg; g_ncommit = s_ncommit; g_nglobal = s_nglobal;
    g_ndestroy = s_ndestroy; g_nprotoerr = s_nproto; g_nconn = s_nconn;
    g_nunhandled = s_nunh;
    kprintf("WLSELFTEST: %s -- %d check(s), %d failure(s)\n",
            g_st_fail ? "FAILED" : "PASSED", g_st_checks, g_st_fail);
}

int wl_compositor_init(void) {
    g_listener = unix_listen(WL_SOCK_PATH);
    if (g_listener < 0) { kprintf("[wl] could not bind %s\n", WL_SOCK_PATH); return -1; }
    kprintf("[ ok ] wayland: display up at %s (%d globals advertised)\n", WL_SOCK_PATH, WL_NGLOBAL);
    return 0;
}

#define WL_DUMP_W 64
#define WL_DUMP_H 48
void wl_page_dump(void) {
    int best = -1; uint64_t barea = 0;
    for (int ci = 0; ci < WL_MAXCLIENT; ci++) {
        if (!g_cl[ci].used) continue;
        uint32_t w = 0, h = 0; wl_client_extent(ci, &w, &h);
        if ((uint64_t)w * h > barea) { barea = (uint64_t)w * h; best = ci; }
    }
    if (best < 0 || !barea) { kprintf("[dump] no window to dump\n"); return; }
    uint32_t ww = 0, wh = 0; wl_client_extent(best, &ww, &wh);
    struct wl_layer L[32];
    int nl = wl_client_layers(best, L, 32);
    if (nl <= 0) { kprintf("[dump] no layers\n"); return; }
    kprintf("[dump] PPMBEGIN %d %d (from a %ux%u window, %d layer(s))\n",
            WL_DUMP_W, WL_DUMP_H, ww, wh, nl);
    for (int gy = 0; gy < WL_DUMP_H; gy++) {
        for (int gx = 0; gx < WL_DUMP_W; gx++) {
            uint32_t x = (uint32_t)((uint64_t)gx * ww / WL_DUMP_W);
            uint32_t y = (uint32_t)((uint64_t)gy * wh / WL_DUMP_H);
            uint32_t got = 0;
            for (int i = 0; i < nl; i++) {
                if (!L[i].px) continue;
                if ((int)x < L[i].x || (int)y < L[i].y) continue;
                uint32_t lx = x - (uint32_t)L[i].x, ly = y - (uint32_t)L[i].y;
                if (lx >= L[i].w || ly >= L[i].h) continue;
                uint32_t v = L[i].px[ly * (L[i].stride / 4) + lx];
                if (L[i].format == 0 && !(v >> 24)) continue;
                got = v;
            }
            kprintf("%02x%02x%02x", (got >> 16) & 0xff, (got >> 8) & 0xff, got & 0xff);
        }
        kprintf("\n");
    }
    kprintf("[dump] PPMEND\n");
}

#define WL_PROBE_GRID 32
int wl_page_probe(uint32_t want) {
    int best = -1; uint64_t barea = 0;
    for (int ci = 0; ci < WL_MAXCLIENT; ci++) {
        if (!g_cl[ci].used) continue;
        uint32_t w = 0, h = 0; wl_client_extent(ci, &w, &h);
        if ((uint64_t)w * h > barea) { barea = (uint64_t)w * h; best = ci; }
    }
    if (best < 0 || barea == 0) { kprintf("[page] no client has a window to sample\n"); return 0; }
    uint32_t ww = 0, wh = 0; wl_client_extent(best, &ww, &wh);
    struct wl_layer L[WL_MAXOBJ > 32 ? 32 : WL_MAXOBJ];
    int nl = wl_client_layers(best, L, (int)(sizeof L / sizeof L[0]));
    if (nl <= 0) { kprintf("[page] client %d has a %ux%u extent but no layers\n", best, ww, wh); return 0; }

    uint32_t y0 = wh > 200 ? 92 : 0;
    struct { uint32_t c; int n; } tally[10];
    int nt = 0, sampled = 0, hit = 0, uncovered = 0;
    for (int gy = 0; gy < WL_PROBE_GRID; gy++) {
        for (int gx = 0; gx < WL_PROBE_GRID; gx++) {
            uint32_t x = (uint32_t)((uint64_t)gx * ww / WL_PROBE_GRID);
            uint32_t y = y0 + (uint32_t)((uint64_t)gy * (wh - y0) / WL_PROBE_GRID);
            uint32_t got = 0; int found = 0;
            for (int i = 0; i < nl; i++) {
                if (!L[i].px) continue;
                if ((int)x < L[i].x || (int)y < L[i].y) continue;
                uint32_t lx = x - (uint32_t)L[i].x, ly = y - (uint32_t)L[i].y;
                if (lx >= L[i].w || ly >= L[i].h) continue;
                uint32_t v = L[i].px[ly * (L[i].stride / 4) + lx];
                if (L[i].format == 0 && !(v >> 24)) continue;
                got = v; found = 1;
            }
            sampled++;
            if (!found) { uncovered++; continue; }
            if ((got & 0x00ffffffu) == (want & 0x00ffffffu)) hit++;
            int f = -1;
            for (int i = 0; i < nt; i++) if (tally[i].c == got) { f = i; break; }
            if (f < 0 && nt < 10) { f = nt++; tally[f].c = got; tally[f].n = 0; }
            if (f >= 0) tally[f].n++;
        }
    }
    kprintf("[page] client %d ('%s') %ux%u, %d layer(s): %d samples of the content area (y >= %u)\n",
            best, wl_client_title_of(best), ww, wh, nl, sampled, y0);
    kprintf("[page]   vsync: %u requested, %u answered (%u by the tick, %u by a commit), "
            "%u tick(s) offered, %u commit(s)\n",
            wl_frame_requests(), wl_frame_callbacks_sent(),
            wl_frame_callbacks_sent() - wl_frame_by_commit(), wl_frame_by_commit(),
            wl_frame_ticks(), wl_commits());
    for (int i = 0; i < nl; i++)
        kprintf("[page]   layer %d: %ux%u at +%d,+%d stride %u%s\n",
                i, L[i].w, L[i].h, L[i].x, L[i].y, L[i].stride,
                L[i].px ? "" : "  (NO BUFFER)");
    for (int i = 0; i < nl; i++) {
        if (!L[i].px) continue;
        int n = 0, hits = 0, opaque = 0;
        uint32_t first = 0; int uniform = 1;
        for (int gy = 0; gy < WL_PROBE_GRID; gy++)
            for (int gx = 0; gx < WL_PROBE_GRID; gx++) {
                uint32_t lx2 = (uint32_t)((uint64_t)gx * L[i].w / WL_PROBE_GRID);
                uint32_t ly2 = (uint32_t)((uint64_t)gy * L[i].h / WL_PROBE_GRID);
                uint32_t v = L[i].px[ly2 * (L[i].stride / 4) + lx2];
                if (!n) first = v;
                else if (v != first) uniform = 0;
                n++;
                if (L[i].format != 0 || (v >> 24)) opaque++;
                if ((v & 0x00ffffffu) == (want & 0x00ffffffu)) hits++;
            }
        kprintf("[page]   layer %d content: %d/%d sample(s) are the page's %06x, "
                "%d opaque, %s (first px %08x)\n",
                i, hits, n, (unsigned)(want & 0x00ffffffu), opaque,
                uniform ? "UNIFORM -- one colour everywhere" : "varied", first);
    }
    for (int i = 0; i < nt; i++) {
        int m = i;
        for (int j = i + 1; j < nt; j++) if (tally[j].n > tally[m].n) m = j;
        if (m != i) { uint32_t c = tally[i].c; int n = tally[i].n;
                      tally[i] = tally[m]; tally[m].c = c; tally[m].n = n; }
    }
    for (int i = 0; i < nt && i < 5; i++)
        kprintf("[page]   %08x  %d (%d%%)%s\n", tally[i].c, tally[i].n,
                sampled ? tally[i].n * 100 / sampled : 0,
                (tally[i].c & 0x00ffffffu) == (want & 0x00ffffffu) ? "   <-- the page background" : "");
    if (uncovered) kprintf("[page]   %d sample(s) were not covered by any layer at all\n", uncovered);
    {   extern unsigned long g_memfd_grown;
        kprintf("[page]   shm: %lu commit(s) blitted the client's OWN frame, %lu did not; "
                "%lu memfd page(s) added by growth (a grow never moves an object)\n",
                g_wl_shm_ok, g_wl_shm_mismatch, g_memfd_grown); }
    {   extern unsigned long app_memfd_share_audit(int verbose);
        app_memfd_share_audit(1); }
    int pct = sampled ? hit * 100 / sampled : 0;
    if (pct >= 50) {
        {   static int said;
            if (!said) { said = 1;
                kprintf("[time] PAGE ON SCREEN at %lu ms since boot\n",
                        (unsigned long)timer_ms()); } }
        kprintf("[page] VERDICT: the PAGE is on screen -- %d%% of the content area is %06x\n",
                pct, want & 0x00ffffffu);
    } else
        {   unsigned long ho = 0, hr = 0, hb = 0;
            extern void lx_html_stats(unsigned long *, unsigned long *, unsigned long *);
            lx_html_stats(&ho, &hr, &hb);
            kprintf("[page]   the document was OPENED %lu time(s) and %lu read(s) delivered %lu "
                    "byte(s) -- %s\n", ho, hr, hb,
                    hb ? "so it was fetched and the content area is still blank: look at "
                         "navigation, not at paint"
                       : "so it was never fetched: look at the load, not at the renderer"); }
        if (g_wl_commits_seen)
            kprintf("[page]   across ALL %u commit(s) the content area was at most %u%% the "
                    "page's colour, and %u commit(s) were mostly it -- %s\n",
                    g_wl_commits_seen, g_wl_page_best, g_wl_page_commits,
                    g_wl_page_commits ? "so the page WAS presented and is not on screen now"
                                      : "so the page was NEVER presented in any frame");
        kprintf("[page] VERDICT: only the CHROME -- %d%% of the content area is the page's %06x, "
                "so the content area is showing something else\n", pct, want & 0x00ffffffu);
    return pct >= 50;
}

unsigned wl_frame_ticks(void) { return g_frame_ticks; }
unsigned wl_frame_callbacks_sent(void) { return g_frame_done + g_frame_done_commit; }
unsigned wl_frame_requests(void) { return g_frame_req; }
unsigned wl_frame_by_commit(void) { return g_frame_done_commit; }
void wl_frame_tick(void) {
    g_frame_ticks++;
    {
        int best = wl_focus_client();
        if (best >= 0) wl_kbd_enter(&g_cl[best]);
        for (int ci2 = 0; ci2 < WL_MAXCLIENT; ci2++) {
            struct wl_client *cc = &g_cl[ci2];
            if (!cc->used || !cc->surface || !cc->output) continue;
            if (cc->surf_entered == cc->surface) continue;
            uint8_t ob[4]; wr32(ob, cc->output);
            wl_send(cc, cc->surface, WL_SURFACE_EV_ENTER, ob, 4);
            cc->surf_entered = cc->surface;
            kprintf("[wl] surface %u is on output %u (wl_surface.enter)\n",
                    cc->surface, cc->output);
        }
    }
    uint32_t ms = (uint32_t)timer_ms();
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (!c->used) continue;
        for (int o = 0; o < c->nobj; o++) {
            struct wl_object *ob = &c->obj[o];
            if (!ob->id || !ob->frame_cb) continue;
            uint32_t cb = ob->frame_cb;
            ob->frame_cb = 0;
            uint8_t ts[4]; wr32(ts, ms);
            wl_send(c, cb, WL_CALLBACK_EV_DONE, ts, 4);
            uint8_t dq[4]; wr32(dq, cb);
            wl_send(c, WL_DISPLAY_ID, WL_DISPLAY_EV_DELETE_ID, dq, 4);
            g_frame_done++;
        }
    }
}

void wl_server_task(void) {
    unsigned n = 0;
    for (;;) {
        wl_compositor_poll();
        if (++n % 3 == 0) wl_frame_tick();
        task_sleep_ms(5);
    }
}

int g_ptr_focus_root;

static uint32_t wl_now_ms(void) { return (uint32_t)timer_ms(); }

static uint32_t wl_fixed(int v) { return (uint32_t)(v * 256); }

static void wl_dump_tree(struct wl_client *c) {
    static unsigned char dumped[WL_MAXCLIENT];
    int ci = (int)(c - g_cl);
    if (ci < 0 || ci >= WL_MAXCLIENT || dumped[ci]) return;
    dumped[ci] = 1;
    kprintf("[wl] surface tree of the client with the toplevel (root=%u):\n", c->surface);
    for (int j = 0; j < c->nobj; j++) {
        struct wl_object *o = &c->obj[j];
        if (!o->id || o->kind != WLK_SURFACE) continue;
        kprintf("[wl]   surface %u parent %u at %d,%d size %ux%u %s role %d\n",
                o->id, o->parent, o->sub_x, o->sub_y, o->width, o->height,
                o->base ? "MAPPED" : "unmapped", (int)o->role);
    }
}

static uint32_t wl_surface_at(struct wl_client *c, int x, int y, int *ox, int *oy) {
    struct wl_object *root = 0;
    for (int j = 0; j < c->nobj; j++)
        if (c->obj[j].id == c->surface) { root = &c->obj[j]; break; }
    if (!root) return 0;
    uint32_t best = 0; int bx = 0, by = 0;
    if (root->base && root->width && root->height &&
        x >= 0 && y >= 0 && x < (int)root->width && y < (int)root->height) {
        best = root->id; bx = 0; by = 0;
    }
    struct { uint32_t id; int x, y; } gen[16], next[16];
    int ngen = 1; gen[0].id = root->id; gen[0].x = 0; gen[0].y = 0;
    for (int depth = 0; depth < 4 && ngen; depth++) {
        int nnext = 0;
        for (int j = 0; j < c->nobj; j++) {
            struct wl_object *o = &c->obj[j];
            if (!o->id || o->kind != WLK_SURFACE || !o->parent) continue;
            int px = 0, py = 0, isChild = 0;
            for (int g = 0; g < ngen; g++)
                if (o->parent == gen[g].id) { isChild = 1; px = gen[g].x; py = gen[g].y; break; }
            if (!isChild) continue;
            int ax = px + o->sub_x, ay = py + o->sub_y;
            if (nnext < 16) { next[nnext].id = o->id; next[nnext].x = ax; next[nnext].y = ay; nnext++; }
            if (!o->base || !o->width || !o->height) continue;
            if (x >= ax && y >= ay && x < ax + (int)o->width && y < ay + (int)o->height) {
                if (o->in_rgn_set && !o->in_any) continue;
                if (o->in_rgn_set && o->in_any &&
                    (x - ax < o->in_x || y - ay < o->in_y ||
                     x - ax >= o->in_x + o->in_w || y - ay >= o->in_y + o->in_h)) continue;
                best = o->id; bx = ax; by = ay;
            }
        }
        for (int k = 0; k < nnext; k++) gen[k] = next[k];
        ngen = nnext;
    }
    if (ox) *ox = bx;
    if (oy) *oy = by;
    return best;
}

static int g_focus_ci = -1;
void wl_set_focus_client(int ci) { g_focus_ci = ci; }
static int g_ptr_ci = -1;
void wl_set_pointer_client(int ci) { g_ptr_ci = ci; }
static int wl_pointer_client(void) {
    if (g_ptr_ci >= 0 && g_ptr_ci < WL_MAXCLIENT && g_cl[g_ptr_ci].used) return g_ptr_ci;
    return wl_focus_client();
}

static int wl_focus_client(void) {
    if (g_focus_ci >= 0 && g_focus_ci < WL_MAXCLIENT && g_cl[g_focus_ci].used)
        return g_focus_ci;
    int best = -1; uint64_t barea = 0;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        if (!g_cl[i].used) continue;
        uint32_t w = 0, h = 0; wl_client_extent(i, &w, &h);
        if ((uint64_t)w * h > barea) { barea = (uint64_t)w * h; best = i; }
    }
    return barea ? best : -1;
}

static void wl_ptr_bcast(struct wl_client *c, uint16_t opcode,
                         const uint8_t *body, int n) {
    for (int i = 0; i < c->nptr; i++) {
        wl_send(c, c->ptrs[i], opcode, body, n);
        if (c->ptrv[i] >= 5) wl_send(c, c->ptrs[i], WL_POINTER_EV_FRAME, 0, 0);
    }
}
static void wl_ptr_wheel(struct wl_client *c, int ticks_down, uint32_t t) {
    uint8_t sb[4], db[8], ab[12];
    wr32(sb, WL_AXIS_SOURCE_WHEEL);
    wr32(db, WL_AXIS_VERTICAL);      wr32(db + 4, (uint32_t)(int32_t)ticks_down);
    wr32(ab, t); wr32(ab + 4, WL_AXIS_VERTICAL);
    wr32(ab + 8, (uint32_t)(int32_t)(ticks_down * 2560));
    for (int i = 0; i < c->nptr; i++) {
        if (c->ptrv[i] >= 5) {
            wl_send(c, c->ptrs[i], WL_POINTER_EV_AXIS_SOURCE,   sb, 4);
            wl_send(c, c->ptrs[i], WL_POINTER_EV_AXIS_DISCRETE, db, 8);
        }
        wl_send(c, c->ptrs[i], WL_POINTER_EV_AXIS, ab, 12);
        if (c->ptrv[i] >= 5) wl_send(c, c->ptrs[i], WL_POINTER_EV_FRAME, 0, 0);
    }
}
static void wl_kbd_bcast(struct wl_client *c, uint16_t opcode,
                         const uint8_t *body, int n) {
    for (int i = 0; i < c->nkbd; i++) wl_send(c, c->kbds[i], opcode, body, n);
}

static void wl_ptr_enter(struct wl_client *c, int x, int y) {
    if (!c->surface || !c->nptr) return;
    int ox = 0, oy = 0;
    if (c->surface) wl_dump_tree(c);
    uint32_t want = wl_surface_at(c, x, y, &ox, &oy);
    if (g_ptr_focus_root) { want = 0; }
    if (!want) {
        struct wl_object *root = 0;
        for (int j = 0; j < c->nobj; j++)
            if (c->obj[j].id == c->surface) { root = &c->obj[j]; break; }
        if (!root || !root->base || !root->width || !root->height) return;
        want = c->surface; ox = oy = 0;
    }
    if (c->ptr_in && c->ptr_surface == want) return;
    if (c->ptr_in) {
        uint8_t lv[8]; int q = 0;
        wr32(lv + q, ++c->serial);   q += 4;
        wr32(lv + q, c->ptr_surface); q += 4;
        wl_ptr_bcast(c, WL_POINTER_EV_LEAVE, lv, q);
    }
    uint8_t b[16]; int p = 0;
    wr32(b + p, ++c->serial); p += 4;
    wr32(b + p, want);        p += 4;
    wr32(b + p, wl_fixed(x - ox)); p += 4;
    wr32(b + p, wl_fixed(y - oy)); p += 4;
    wl_ptr_bcast(c, WL_POINTER_EV_ENTER, b, p);
    c->ptr_in = 1; c->ptr_surface = want; c->ptr_ox = ox; c->ptr_oy = oy;
}

static void wl_kbd_enter(struct wl_client *c) {
    if (c->kbd_in || !c->surface || !c->nkbd) return;
    uint8_t b[16]; int p = 0;
    wr32(b + p, ++c->serial); p += 4;
    wr32(b + p, c->surface);  p += 4;
    wr32(b + p, 0);           p += 4;
    wl_kbd_bcast(c, WL_KEYBOARD_EV_ENTER, b, p);
    uint8_t m[20]; p = 0;
    wr32(m + p, ++c->serial); p += 4;
    wr32(m + p, 0); p += 4;
    wr32(m + p, 0); p += 4;
    wr32(m + p, 0); p += 4;
    wr32(m + p, 0); p += 4;
    wl_kbd_bcast(c, WL_KEYBOARD_EV_MODIFIERS, m, p);
    c->kbd_in = 1;
}

static inline uint64_t wl_tsc(void) {
    unsigned lo, hi; __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
static uint64_t g_inlat_t0, g_inlat_n, g_inlat_sum, g_inlat_min = ~0ull, g_inlat_max;
static uint64_t g_inlat_b[5];
static int      g_inlat_pending;

static void wl_inlat_start(void) {
    if (g_inlat_pending) return;
    g_inlat_t0 = wl_tsc();
    g_inlat_pending = 1;
}
static uint64_t g_inlat_wake, g_inlat_wsum, g_inlat_wmax;
static void wl_inlat_woke(int slot) {
    if (!g_inlat_pending || g_inlat_wake || slot != wl_focus_client()) return;
    g_inlat_wake = wl_tsc();
}
static void wl_inlat_stop_for(int slot) {
    if (!g_inlat_pending || slot != wl_focus_client()) return;
    if (g_inlat_wake) {
        uint64_t w = g_inlat_wake - g_inlat_t0;
        g_inlat_wsum += w;
        if (w > g_inlat_wmax) g_inlat_wmax = w;
    }
    g_inlat_wake = 0;
    uint64_t d = wl_tsc() - g_inlat_t0;
    g_inlat_pending = 0;
    g_inlat_n++; g_inlat_sum += d;
    {   int b = d < 5200000ull ? 0 : d < 52000000ull ? 1
              : d < 260000000ull ? 2 : d < 1040000000ull ? 3 : 4;
        g_inlat_b[b]++; }
    if (d < g_inlat_min) g_inlat_min = d;
    if (d > g_inlat_max) g_inlat_max = d;
    if (g_inlat_n <= 4 || (g_inlat_n % 10) == 0)
        kprintf("[inputlat] input -> commit: %lu samples, last %lu Kcyc, min %lu, "
                "mean %lu, max %lu Kcyc | OURS (input -> the client's first "
                "request): mean %lu, max %lu Kcyc\n",
                (unsigned long)g_inlat_n, (unsigned long)(d / 1000),
                (unsigned long)(g_inlat_min / 1000),
                (unsigned long)((g_inlat_sum / g_inlat_n) / 1000),
                (unsigned long)(g_inlat_max / 1000),
                (unsigned long)((g_inlat_wsum / g_inlat_n) / 1000),
                (unsigned long)(g_inlat_wmax / 1000));
    if (g_inlat_n <= 4 || (g_inlat_n % 10) == 0)
        kprintf("[inputlat]   spread: %lu under 1ms, %lu 1-10ms, %lu 10-50ms, "
                "%lu 50-200ms, %lu OVER 200ms\n",
                (unsigned long)g_inlat_b[0], (unsigned long)g_inlat_b[1],
                (unsigned long)g_inlat_b[2], (unsigned long)g_inlat_b[3],
                (unsigned long)g_inlat_b[4]);
}

void wl_post_pointer_leave(void) {
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (!c->used || !c->nptr || !c->ptr_in) continue;
        uint8_t b[8]; int p = 0;
        wr32(b + p, ++c->serial);  p += 4;
        wr32(b + p, c->ptr_surface ? c->ptr_surface : c->surface); p += 4;
        wl_ptr_bcast(c, WL_POINTER_EV_LEAVE, b, p);
        c->ptr_in = 0; c->ptr_surface = 0;
    }
}

void wl_post_motion(int x, int y) {
    int focus = wl_pointer_client();
    if (focus < 0) return;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (i != focus || !c->used || !c->nptr) continue;
        wl_ptr_enter(c, x, y);
        uint8_t b[12]; int p = 0;
        wr32(b + p, wl_now_ms()); p += 4;
        wr32(b + p, wl_fixed(x - c->ptr_ox)); p += 4;
        wr32(b + p, wl_fixed(y - c->ptr_oy)); p += 4;
        wl_ptr_bcast(c, WL_POINTER_EV_MOTION, b, p);
    }
}

void wl_post_button(int x, int y, unsigned button, int pressed) {
    if (pressed) wl_inlat_start();
    int focus = wl_pointer_client();
    if (focus < 0) return;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (i != focus || !c->used || !c->nptr) continue;
        wl_ptr_enter(c, x, y);
        uint8_t b[16]; int p = 0;
        wr32(b + p, ++c->serial);  p += 4;
        wr32(b + p, wl_now_ms());  p += 4;
        wr32(b + p, button);       p += 4;
        wr32(b + p, pressed ? 1u : 0u); p += 4;
        wl_ptr_bcast(c, WL_POINTER_EV_BUTTON, b, p);
    }
}

void wl_post_axis(int x, int y, int ticks_down) {
    wl_inlat_start();
    int focus = wl_pointer_client();
    if (focus < 0) return;
    if (!ticks_down) return;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (i != focus || !c->used || !c->nptr) continue;
        wl_ptr_enter(c, x, y);
        wl_ptr_wheel(c, ticks_down, wl_now_ms());
    }
}

#define WLM_SHIFT   (1u << 0)
#define WLM_CTRL    (1u << 2)
#define WLM_ALT     (1u << 3)
#define WLM_SUPER   (1u << 6)

static unsigned g_kbd_mods;

static unsigned wl_mod_bit(unsigned keycode) {
    switch (keycode) {
        case 42: case 54:  return WLM_SHIFT;
        case 29: case 97:  return WLM_CTRL;
        case 56: case 100: return WLM_ALT;
        case 125: case 126:return WLM_SUPER;
        default: return 0;
    }
}

static void wl_kbd_send_mods(struct wl_client *c) {
    uint8_t m[20]; int p = 0;
    wr32(m + p, ++c->serial); p += 4;
    wr32(m + p, g_kbd_mods);  p += 4;
    wr32(m + p, 0);           p += 4;
    wr32(m + p, 0);           p += 4;
    wr32(m + p, 0);           p += 4;
    wl_kbd_bcast(c, WL_KEYBOARD_EV_MODIFIERS, m, p);
}

void wl_post_key(unsigned keycode, int pressed) {
    if (pressed && !wl_mod_bit(keycode)) wl_inlat_start();
    int focus = wl_focus_client();
    unsigned bit = wl_mod_bit(keycode);
    if (bit) {
        if (pressed) g_kbd_mods |= bit; else g_kbd_mods &= ~bit;
    }
    if (focus < 0) return;
    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (i != focus || !c->used || !c->nkbd) continue;
        wl_kbd_enter(c);
        wl_kbd_send_mods(c);
        uint8_t b[16]; int p = 0;
        wr32(b + p, ++c->serial); p += 4;
        wr32(b + p, wl_now_ms()); p += 4;
        wr32(b + p, keycode);     p += 4;
        wr32(b + p, pressed ? 1u : 0u); p += 4;
        wl_kbd_bcast(c, WL_KEYBOARD_EV_KEY, b, p);
    }
}

int wl_compositor_poll(void) {
    if (g_listener < 0) return 0;
    int worked = 0;

    while (unix_pending(g_listener)) {
        int ep = unix_accept_nb(g_listener);
        if (ep < 0) break;
        int slot = -1;
        for (int i = 0; i < WL_MAXCLIENT; i++) if (!g_cl[i].used) { slot = i; break; }
        if (slot < 0) { unix_close(ep); kprintf("[wl] client table full\n"); break; }
        struct wl_client *c = &g_cl[slot];
        c->used = 1; c->ep = ep; c->inlen = 0; c->outlen = 0; c->registry = 0; c->nobj = 0;
        c->serial = 0; c->title[0] = 0;
        c->pointer = c->keyboard = c->surface = 0;
        c->nptr = c->nkbd = 0;
        c->ptr_in = c->kbd_in = 0;
        c->output = 0; c->surf_entered = 0; c->ptr_surface = 0; c->ptr_ox = c->ptr_oy = 0;
        c->sent = 0; c->nin = 0;
        c->seat_version = 0;
        for (unsigned t = 0; t < sizeof c->tl_title / sizeof c->tl_title[0]; t++)
            { c->tl_title[t].tl = 0; c->tl_title[t].s[0] = 0; }
        g_nconn++;
        kprintf("[wl] client connected (ep %d)\n", ep);
        worked++;
    }

    for (int i = 0; i < WL_MAXCLIENT; i++) {
        struct wl_client *c = &g_cl[i];
        if (!c->used) continue;
        if (c->outlen) { wl_flush(c); worked++; }
        if (!unix_readable(c->ep)) continue;
        int room = WL_INBUF - c->inlen;
        if (room <= 0) {
            kprintf("[wl] input buffer full (%d bytes) with no complete message: dropping client\n", c->inlen);
            wl_client_release(c);
            continue;
        }
        long n = unix_recv(c->ep, c->in + c->inlen, (unsigned long)room);
        if (n <= 0) {
            kprintf("[wl] client disconnected (ep %d, recv -> %ld, %d byte(s) still queued to send)\n",
                    c->ep, n, c->outlen);
            wl_client_release(c);
            continue;
        }
        c->inlen += (int)n;
        worked++;
        int off = 0;
        while (c->inlen - off >= 8) {
            uint32_t sz_op = rd32(c->in + off + 4);
            int msz = (int)(sz_op >> 16);
            if (msz < 8 || msz > WL_INBUF) { off = c->inlen; break; }
            if (c->inlen - off < msz) break;
            wl_dispatch(c, c->in + off, msz);
            off += msz;
        }
        if (off > 0) {
            int rem = c->inlen - off;
            for (int k = 0; k < rem; k++) c->in[k] = c->in[off + k];
            c->inlen = rem;
        }
    }
    return worked;
}
