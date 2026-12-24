#define _GNU_SOURCE
#include <stdio.h>
#include <time.h>
#include <string.h>
#include <stdlib.h>
#include <pthread.h>
#include <poll.h>
#include <wayland-client.h>
#include <wayland-cursor.h>
#include "xdg-shell-client-protocol.h"
#include <poll.h>
#include <stdint.h>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>

#define INPUT_SECONDS 600

static int n_globals;
static struct wl_subcompositor *subcomp;
static struct wl_compositor *comp;
static struct wl_shm *shm;
static struct xdg_wm_base *wm_base;
static struct wl_seat *seat;
static struct wl_keyboard *kbd;
static struct wl_pointer *ptr;
static int configured;
static int n_keys, n_motion, n_buttons;
static struct xkb_context *xkb_ctx;
static struct xkb_keymap  *xkb_km;
static struct xkb_state   *xkb_st;

static void kb_keymap(void *d, struct wl_keyboard *k, uint32_t f, int32_t fd, uint32_t sz) {
    (void)d;(void)k;
    printf("LXWL-INPUT: keymap format %u, fd %d, %u bytes\n", f, fd, sz); fflush(stdout);
    char *map = mmap(NULL, sz, PROT_READ, MAP_PRIVATE, fd, 0);
    if (map == MAP_FAILED) {
        printf("LXWL-XKB: mmap of the keymap fd FAILED\n"); fflush(stdout); close(fd); return;
    }
    xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    if (xkb_ctx)
        xkb_km = xkb_keymap_new_from_string(xkb_ctx, map, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
    munmap(map, sz); close(fd);
    if (!xkb_km) { printf("LXWL-XKB: the keymap did NOT compile\n"); fflush(stdout); return; }
    xkb_st = xkb_state_new(xkb_km);
    printf("LXWL-XKB: compiled the compositor's keymap (%u bytes, %u keycodes)\n",
           sz, (unsigned)(xkb_keymap_max_keycode(xkb_km) - xkb_keymap_min_keycode(xkb_km) + 1));
    fflush(stdout);
}
static void kb_enter(void *d, struct wl_keyboard *k, uint32_t s, struct wl_surface *su, struct wl_array *keys) {
    (void)d;(void)k;(void)s;(void)su;(void)keys;
    printf("LXWL-INPUT: keyboard entered the surface\n"); fflush(stdout);
}
static void kb_leave(void *d, struct wl_keyboard *k, uint32_t s, struct wl_surface *su) { (void)d;(void)k;(void)s;(void)su; }
static void kb_key(void *d, struct wl_keyboard *k, uint32_t s, uint32_t t, uint32_t key, uint32_t st) {
    (void)d;(void)k;(void)s;(void)t;
    if (st) {
        n_keys++;
        printf("LXWL-KEY: evdev keycode %u pressed\n", key); fflush(stdout);
        if (xkb_st) {
            char txt[32] = {0}, nm[64] = {0};
            xkb_keysym_t sym = xkb_state_key_get_one_sym(xkb_st, key + 8);
            xkb_keysym_get_name(sym, nm, sizeof nm);
            xkb_state_key_get_utf8(xkb_st, key + 8, txt, sizeof txt);
            printf("LXWL-XKB-KEY: evdev %u -> keysym %s, text \"%s\"\n", key, nm, txt);
            fflush(stdout);
        }
    }
}
static void kb_mods(void *d, struct wl_keyboard *k, uint32_t s, uint32_t dep, uint32_t lat, uint32_t lock, uint32_t grp) {
    (void)d;(void)k;(void)s;
    if (xkb_st) xkb_state_update_mask(xkb_st, dep, lat, lock, 0, 0, grp);
}
static void kb_repeat(void *d, struct wl_keyboard *k, int32_t rate, int32_t delay) { (void)d;(void)k;(void)rate;(void)delay; }
static const struct wl_keyboard_listener kbd_listener = {
    kb_keymap, kb_enter, kb_leave, kb_key, kb_mods, kb_repeat
};

static void pt_enter(void *d, struct wl_pointer *p, uint32_t s, struct wl_surface *su, wl_fixed_t x, wl_fixed_t y) {
    (void)d;(void)p;(void)s;(void)su;
    printf("LXWL-INPUT: pointer entered at %d,%d\n", wl_fixed_to_int(x), wl_fixed_to_int(y)); fflush(stdout);
}
static void pt_leave(void *d, struct wl_pointer *p, uint32_t s, struct wl_surface *su) {
    (void)d;(void)p;(void)s;(void)su;
    printf("LXWL-LEAVE: pointer left the surface\n"); fflush(stdout);
}
static void pt_motion(void *d, struct wl_pointer *p, uint32_t t, wl_fixed_t x, wl_fixed_t y) {
    (void)d;(void)p;(void)t;
    if (n_motion < 3) { printf("LXWL-MOTION: %d,%d\n", wl_fixed_to_int(x), wl_fixed_to_int(y)); fflush(stdout); }
    n_motion++;
}
static void pt_button(void *d, struct wl_pointer *p, uint32_t s, uint32_t t, uint32_t b, uint32_t st) {
    (void)d;(void)p;(void)s;(void)t;
    if (st) { n_buttons++; printf("LXWL-BUTTON: 0x%x pressed\n", b); fflush(stdout); }
}
static void pt_axis(void *d, struct wl_pointer *p, uint32_t t, uint32_t a, wl_fixed_t v) { (void)d;(void)p;(void)t;(void)a;(void)v; }
static void pt_frame(void *d, struct wl_pointer *p) { (void)d;(void)p; }
static void pt_axis_src(void *d, struct wl_pointer *p, uint32_t s) { (void)d;(void)p;(void)s; }
static void pt_axis_stop(void *d, struct wl_pointer *p, uint32_t t, uint32_t a) { (void)d;(void)p;(void)t;(void)a; }
static void pt_axis_disc(void *d, struct wl_pointer *p, uint32_t a, int32_t v) { (void)d;(void)p;(void)a;(void)v; }
static void pt_axis_v120(void *d, struct wl_pointer *p, uint32_t a, int32_t v) { (void)d;(void)p;(void)a;(void)v; }
static void pt_axis_dir(void *d, struct wl_pointer *p, uint32_t a, uint32_t dir) { (void)d;(void)p;(void)a;(void)dir; }
static const struct wl_pointer_listener ptr_listener = {
    pt_enter, pt_leave, pt_motion, pt_button, pt_axis, pt_frame,
    pt_axis_src, pt_axis_stop, pt_axis_disc, pt_axis_v120, pt_axis_dir
};

static void xs_configure(void *d, struct xdg_surface *xs, uint32_t serial) {
    (void)d;
    xdg_surface_ack_configure(xs, serial);
    configured = 1;
}
static const struct xdg_surface_listener xs_listener = { xs_configure };

static void on_global(void *data, struct wl_registry *reg, uint32_t name,
                      const char *iface, uint32_t version) {
    (void)data;
    n_globals++;
    printf("LXWL-GLOBAL: %s v%u (name %u)\n", iface, version, name);
    fflush(stdout);
    if (!strcmp(iface, "wl_compositor"))
        comp = wl_registry_bind(reg, name, &wl_compositor_interface, version < 4 ? version : 4);
    else if (!strcmp(iface, "wl_shm"))
        shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
    else if (!strcmp(iface, "wl_seat"))
        seat = wl_registry_bind(reg, name, &wl_seat_interface, version < 5 ? version : 5);
    else if (!strcmp(iface, "xdg_wm_base"))
        wm_base = wl_registry_bind(reg, name, &xdg_wm_base_interface, version < 3 ? version : 3);
    else if (!strcmp(iface, "wl_subcompositor"))
        subcomp = wl_registry_bind(reg, name, &wl_subcompositor_interface, 1);
}
static void on_global_remove(void *data, struct wl_registry *reg, uint32_t name) {
    (void)data; (void)reg; (void)name;
}
static const struct wl_registry_listener reg_listener = { on_global, on_global_remove };

#define STEP(msg) do { printf("LXWL-STEP: " msg "\n"); fflush(stdout); } while (0)

int mt_polls, mt_reads, mt_readfail, mt_cancels;
static void *mt_reader(void *arg) {
    struct wl_display *d = (struct wl_display *)arg;
    for (;;) {
        while (wl_display_prepare_read(d) != 0)
            wl_display_dispatch_pending(d);
        wl_display_flush(d);
        struct pollfd pfd = { .fd = wl_display_get_fd(d), .events = POLLIN };
        int pr = poll(&pfd, 1, 200);
        if (pr > 0) {
            mt_polls++;
            if (wl_display_read_events(d) == 0) mt_reads++; else mt_readfail++;
        } else {
            mt_cancels++;
            wl_display_cancel_read(d);
        }
    }
    return 0;
}

static int n_loops, n_disp;
int main(int argc, char **argv) {
    int mtread = 0;
    for (int i = 1; i < argc; i++)
        if (argv[i][0] == '-' && argv[i][1] == '-' && argv[i][2] == 'm') mtread = 1;
    STEP("start");
    struct wl_display *dpy = wl_display_connect(NULL);
    if (!dpy) { printf("LXWL: wl_display_connect failed\n"); fflush(stdout); return 1; }
    STEP("connected");

    struct wl_registry *reg = wl_display_get_registry(dpy);
    if (!reg) { printf("LXWL: get_registry failed\n"); fflush(stdout); return 2; }
    wl_registry_add_listener(reg, &reg_listener, NULL);
    STEP("registry requested, entering roundtrip");

    if (wl_display_roundtrip(dpy) < 0) {
        printf("LXWL: roundtrip failed (err %d)\n", wl_display_get_error(dpy));
        fflush(stdout); return 3;
    }
    STEP("first roundtrip returned");
    if (n_globals < 1) { printf("LXWL: no globals advertised\n"); fflush(stdout); return 4; }
    if (!comp) { printf("LXWL: wl_compositor was not advertised\n"); fflush(stdout); return 5; }

    STEP("bound, entering second roundtrip");
    if (wl_display_roundtrip(dpy) < 0) {
        printf("LXWL: post-bind roundtrip failed\n"); fflush(stdout); return 6;
    }

    printf("LXWL: connected, %d globals, wl_compositor bound, 2 roundtrips OK\n", n_globals);
    fflush(stdout);

    if (!shm) { printf("LXWL: wl_shm was not advertised\n"); fflush(stdout); return 7; }

    {
        struct wl_cursor_theme *th = wl_cursor_theme_load(NULL, 24, shm);
        if (!th) {
            printf("LXWL-CURSOR: wl_cursor_theme_load returned NULL -- the shm pool could not grow\n");
        } else {
            static const char *want[] = { "left_ptr", "xterm", "watch", "hand1", "sb_h_double_arrow" };
            int got = 0;
            for (unsigned i = 0; i < sizeof want / sizeof want[0]; i++)
                if (wl_cursor_theme_get_cursor(th, want[i])) got++;
            printf("LXWL-CURSOR: loaded %d cursors from the fallback theme\n", got);
            wl_cursor_theme_destroy(th);
        }
        fflush(stdout);
    }

    {
        int made = 0, failed_at = -1;
        for (int i = 0; i < 300; i++) {
            int cfd = memfd_create("lxwl-cycle", 0);
            if (cfd < 0 || ftruncate(cfd, 4096) != 0) { failed_at = i; if (cfd >= 0) close(cfd); break; }
            void *cm = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, cfd, 0);
            if (cm == MAP_FAILED) { failed_at = i; close(cfd); break; }
            struct wl_shm_pool *cp = wl_shm_create_pool(shm, cfd, 4096);
            if (!cp) { failed_at = i; munmap(cm, 4096); close(cfd); break; }
            struct wl_buffer *cb = wl_shm_pool_create_buffer(cp, 0, 8, 8, 32, WL_SHM_FORMAT_ARGB8888);
            munmap(cm, 4096);
            close(cfd);
            if (cb) wl_buffer_destroy(cb);
            wl_shm_pool_destroy(cp);
            if (wl_display_roundtrip(dpy) < 0) { failed_at = i; break; }
            made++;
        }
        if (failed_at >= 0)
            printf("LXWL-POOLCYCLE: FAILED at cycle %d of 300 (%d completed) -- "
                   "the shared-memory object table is exhausted\n", failed_at, made);
        else
            printf("LXWL-POOLCYCLE: 300 pools created and destroyed, none leaked\n");
        fflush(stdout);
    }

    const int W = 64, H = 32, STRIDE = W * 4;
    const int SZ = STRIDE * H;
    int fd = memfd_create("lxwl-pool", 0);
    if (fd < 0 || ftruncate(fd, SZ) != 0) { printf("LXWL: memfd setup failed\n"); fflush(stdout); return 8; }
    uint32_t *px = mmap(NULL, SZ, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (px == MAP_FAILED) { printf("LXWL: pool mmap failed\n"); fflush(stdout); return 9; }
    for (int i = 0; i < W * H; i++) px[i] = 0xFF3366CC;

    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, SZ);
    if (!pool) { printf("LXWL: create_pool failed\n"); fflush(stdout); return 10; }
    struct wl_buffer *buf = wl_shm_pool_create_buffer(pool, 0, W, H, STRIDE, WL_SHM_FORMAT_ARGB8888);
    if (!buf) { printf("LXWL: create_buffer failed\n"); fflush(stdout); return 11; }
    struct wl_surface *surf = wl_compositor_create_surface(comp);
    if (!surf) { printf("LXWL: create_surface failed\n"); fflush(stdout); return 12; }

    if (!wm_base) { printf("LXWL: xdg_wm_base was not advertised\n"); fflush(stdout); return 14; }
    struct xdg_surface *xs = xdg_wm_base_get_xdg_surface(wm_base, surf);
    struct xdg_toplevel *tl = xdg_surface_get_toplevel(xs);
    xdg_surface_add_listener(xs, &xs_listener, NULL);
    xdg_toplevel_set_title(tl, "OS-DEV Wayland demo");
    wl_surface_commit(surf);
    if (wl_display_roundtrip(dpy) < 0) { printf("LXWL: configure roundtrip failed\n"); fflush(stdout); return 15; }
    if (!configured) { printf("LXWL: never received xdg_surface.configure\n"); fflush(stdout); return 16; }
    printf("LXWL-XDG: toplevel configured and acknowledged\n"); fflush(stdout);

    wl_surface_attach(surf, buf, 0, 0);
    wl_surface_damage(surf, 0, 0, W, H);
    wl_surface_commit(surf);
    if (wl_display_roundtrip(dpy) < 0) {
        printf("LXWL: commit roundtrip failed (err %d)\n", wl_display_get_error(dpy));
        fflush(stdout); return 13;
    }

    printf("LXWL-SURFACE: committed %dx%d ARGB8888, %d KiB pool, pixel 0x%08X\n",
           W, H, SZ / 1024, px[0]);
    fflush(stdout);

    if (subcomp) {
        const int CW = 16, CH = 8, CSTRIDE = CW * 4, CSZ = CSTRIDE * CH;
        int cfd = memfd_create("lxwl-child", 0);
        if (cfd >= 0 && ftruncate(cfd, CSZ) == 0) {
            uint32_t *cpx = mmap(NULL, CSZ, PROT_READ | PROT_WRITE, MAP_SHARED, cfd, 0);
            if (cpx != MAP_FAILED) {
                for (int i = 0; i < CW * CH; i++) cpx[i] = 0xFF22DD55;
                struct wl_shm_pool *cpool = wl_shm_create_pool(shm, cfd, CSZ);
                struct wl_buffer *cbuf = cpool ? wl_shm_pool_create_buffer(
                        cpool, 0, CW, CH, CSTRIDE, WL_SHM_FORMAT_ARGB8888) : NULL;
                struct wl_surface *csurf = wl_compositor_create_surface(comp);
                if (cbuf && csurf) {
                    struct wl_subsurface *ss =
                        wl_subcompositor_get_subsurface(subcomp, csurf, surf);
                    if (ss) {
                        wl_subsurface_set_position(ss, 8, 4);
                        wl_subsurface_set_desync(ss);
                        wl_surface_attach(csurf, cbuf, 0, 0);
                        wl_surface_damage(csurf, 0, 0, CW, CH);
                        wl_surface_commit(csurf);
                        wl_surface_commit(surf);
                        wl_display_roundtrip(dpy);
                        printf("LXWL-SUB: a %dx%d subsurface committed at +8,+4 inside the toplevel\n",
                               CW, CH);
                        fflush(stdout);
                    } else printf("LXWL-SUB: get_subsurface returned NULL\n");
                } else printf("LXWL-SUB: could not make the child's buffer/surface\n");
            }
        }
    } else {
        printf("LXWL-SUB: wl_subcompositor was not advertised\n");
    }
    fflush(stdout);

    if (seat) {
        kbd = wl_seat_get_keyboard(seat);
        ptr = wl_seat_get_pointer(seat);
        if (kbd) wl_keyboard_add_listener(kbd, &kbd_listener, NULL);
        if (ptr) wl_pointer_add_listener(ptr, &ptr_listener, NULL);
        wl_display_roundtrip(dpy);
        printf("LXWL-INPUT: keyboard=%s pointer=%s, waiting for events\n",
               kbd ? "yes" : "no", ptr ? "yes" : "no");
        fflush(stdout);
        if (mtread) {
            pthread_t th;
            if (pthread_create(&th, 0, mt_reader, dpy) == 0) {
                pthread_detach(th);
                printf("LXWL-MT: a second thread is now doing prepare_read/read_events\n");
                fflush(stdout);
            }
        }
        {   struct timespec t0, now;
            clock_gettime(CLOCK_MONOTONIC, &t0);
            for (;;) {
                if (n_motion >= 1 && n_buttons >= 1 && n_keys >= 1) break;
                clock_gettime(CLOCK_MONOTONIC, &now);
                if (now.tv_sec - t0.tv_sec > INPUT_SECONDS) break;
                int d;
                if (mtread) { d = wl_display_dispatch_pending(dpy); n_loops++;
                              if (d > 0) n_disp += d;
                              usleep(20000); }
                else          d = wl_display_dispatch(dpy);
                if ((n_loops % 250) == 249) {
                    printf("LXWL-MT: main %d loops %d EVENTS %d motion | reader: %d polls-ready, "
                           "%d reads OK, %d read FAIL, %d timeouts\n",
                           n_loops, n_disp, n_motion, mt_polls, mt_reads, mt_readfail, mt_cancels);
                    fflush(stdout);
                }
                if (d < 0) {
                    printf("LXWL-INPUT: dispatch failed (err %d) after %d motion\n",
                           wl_display_get_error(dpy), n_motion);
                    fflush(stdout);
                    break;
                }
            }
        }
        printf("LXWL-INPUT-RESULT: %d key event(s), %d motion, %d button\n",
               n_keys, n_motion, n_buttons);
        fflush(stdout);
    }

    wl_display_disconnect(dpy);
    return 0;
}
