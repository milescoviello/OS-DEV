#include "drm.h"
#include "virtio_gpu.h"
#include "console.h"
#include "string.h"
#include "vmm.h"
#include "pmm.h"
#include "kheap.h"
#include "app.h"
#include "task.h"

#define DRM_IOCTL_VERSION                    0xc0406400ul
#define DRM_IOCTL_GET_CAP                    0xc010640cul
#define DRM_IOCTL_GEM_CLOSE                  0x40086409ul
#define DRM_IOCTL_PRIME_HANDLE_TO_FD         0xc00c642dul
#define DRM_IOCTL_PRIME_FD_TO_HANDLE         0xc00c642eul
#define DRM_IOCTL_VIRTGPU_MAP                0xc0106441ul
#define DRM_IOCTL_VIRTGPU_EXECBUFFER         0xc0406442ul
#define DRM_IOCTL_VIRTGPU_GETPARAM           0xc0106443ul
#define DRM_IOCTL_VIRTGPU_RESOURCE_CREATE    0xc0386444ul
#define DRM_IOCTL_VIRTGPU_RESOURCE_INFO      0xc0106445ul
#define DRM_IOCTL_VIRTGPU_TRANSFER_FROM_HOST 0xc02c6446ul
#define DRM_IOCTL_VIRTGPU_TRANSFER_TO_HOST   0xc02c6447ul
#define DRM_IOCTL_VIRTGPU_WAIT               0xc0086448ul
#define DRM_IOCTL_VIRTGPU_GET_CAPS           0xc0186449ul
#define DRM_IOCTL_VIRTGPU_CONTEXT_INIT       0xc010644bul

struct drm_version {
    int version_major;
    int version_minor;
    int version_patchlevel;
    uint64_t name_len;
    uint64_t name;
    uint64_t date_len;
    uint64_t date;
    uint64_t desc_len;
    uint64_t desc;
};
struct drm_get_cap      { uint64_t capability; uint64_t value; };
struct drm_virtgpu_getparam { uint64_t param; uint64_t value; };
struct drm_virtgpu_get_caps { uint32_t cap_set_id; uint32_t cap_set_ver;
                              uint64_t addr; uint32_t size; uint32_t pad; };

struct drm_virtgpu_resource_create {
    uint32_t target, format, bind, width, height, depth, array_size;
    uint32_t last_level, nr_samples, flags, bo_handle, res_handle, size, stride;
};
struct drm_virtgpu_map { uint64_t offset; uint32_t handle; uint32_t pad; };
struct drm_virtgpu_execbuffer {
    uint32_t flags, size;
    uint64_t command;
    uint64_t bo_handles;
    uint32_t num_bo_handles;
    int32_t  fence_fd;
    uint32_t ring_idx, syncobj_stride, num_in_syncobjs, num_out_syncobjs;
    uint64_t in_syncobjs, out_syncobjs;
};
struct drm_virtgpu_3d_box { uint32_t x, y, z, w, h, d; };
struct drm_virtgpu_3d_transfer {
    uint32_t bo_handle;
    struct drm_virtgpu_3d_box box;
    uint32_t level, offset, stride, layer_stride;
};
struct drm_virtgpu_3d_wait { uint32_t handle, flags; };
struct drm_virtgpu_resource_info { uint32_t bo_handle, res_handle, size, blob_mem; };
struct drm_gem_close { uint32_t handle, pad; };
struct drm_prime_handle { uint32_t handle; uint32_t flags; int32_t fd; };

#define DRM_CAP_PRIME            0x5
#define DRM_PRIME_CAP_IMPORT     0x1
#define DRM_PRIME_CAP_EXPORT     0x2

#define VIRTGPU_PARAM_3D_FEATURES        1
#define VIRTGPU_PARAM_CAPSET_QUERY_FIX   2
#define VIRTGPU_PARAM_RESOURCE_BLOB      3
#define VIRTGPU_PARAM_HOST_VISIBLE       4
#define VIRTGPU_PARAM_CROSS_DEVICE       5
#define VIRTGPU_PARAM_CONTEXT_INIT       6
#define VIRTGPU_PARAM_SUPPORTED_CAPSET_IDs 7

#define E_INVAL  (-22)
#define E_NOTTY  (-25)
#define E_FAULT  (-14)
#define E_NODEV  (-19)
#define E_NOSPC  (-28)
#define E_MFILE  (-24)

#define DRM_NODES 16
static struct {
    int used;
    int ctx;
    int nv;
} g_node[DRM_NODES];

#define DRM_BO_N      512
#define DRM_BO_FRAMES 4096
static struct drm_bo {
    int      used;
    int      node;
    uint32_t res_id;
    uint32_t bytes;
    uint32_t nframes;
    uint64_t *frames;
} g_bo[DRM_BO_N];

static uint32_t g_next_res = 64;

#define DRM_MAP_STRIDE (16ull * 1024 * 1024)

static struct drm_bo *bo_of(uint32_t handle, int node) {
    if (!handle || handle > DRM_BO_N || node < 0) return 0;
    struct drm_bo *b = &g_bo[handle - 1];
    return (b->used && b->node == node) ? b : 0;
}

static volatile int g_drm_lk;
static void drm_lk_take(void) {
    uint32_t spins = 0;
    while (__atomic_exchange_n(&g_drm_lk, 1, __ATOMIC_ACQUIRE))
        if (++spins >= 1000) { spins = 0; task_yield(); }
}
static void drm_lk_give(void) { __atomic_store_n(&g_drm_lk, 0, __ATOMIC_RELEASE); }

static void bo_free(struct drm_bo *b) {
    if (!b || !b->used) return;
    if (b->res_id) virtio_gpu_res_unref(b->res_id);
    if (b->frames) {
        for (uint32_t i = 0; i < b->nframes; i++)
            if (b->frames[i]) pmm_free_frame(b->frames[i]);
        kfree(b->frames);
    }
    b->used = 0; b->frames = 0; b->nframes = 0; b->res_id = 0; b->bytes = 0;
}

static int bo_attach_backing(struct drm_bo *b, uint32_t bytes) {
    uint32_t nf = (bytes + PAGE_SIZE - 1) / PAGE_SIZE;
    if (!nf || nf > DRM_BO_FRAMES) return -1;
    b->frames = (uint64_t *)kmalloc(nf * sizeof(uint64_t));
    if (!b->frames) return -1;
    for (uint32_t i = 0; i < nf; i++) {
        b->frames[i] = pmm_alloc_frame();
        if (!b->frames[i]) { b->nframes = i; return -1; }
        memset(hhdm(b->frames[i]), 0, PAGE_SIZE);
    }
    b->nframes = nf;

    static uint64_t sg_addr[DRM_BO_FRAMES];
    static uint32_t sg_len[DRM_BO_FRAMES];
    uint32_t n = 0;
    for (uint32_t i = 0; i < nf; i++) {
        if (n && sg_addr[n - 1] + sg_len[n - 1] == b->frames[i]) {
            sg_len[n - 1] += PAGE_SIZE;
        } else {
            sg_addr[n] = b->frames[i]; sg_len[n] = PAGE_SIZE; n++;
        }
    }
    return virtio_gpu_attach_backing_sg(b->res_id, sg_addr, sg_len, n);
}

static uint32_t node_ctx(int node) {
    if (node < 0 || node >= DRM_NODES) return 0;
    uint32_t ctx = (uint32_t)node + 1;
    if (!g_node[node].ctx) {
        if (virtio_gpu_ctx_create(ctx, "osdev") != 0) return 0;
        g_node[node].ctx = 1;
    }
    return ctx;
}

uint64_t drm_map_frame_ref(int node, uint64_t off, uint64_t page) {
    drm_lk_take();
    struct drm_bo *b = bo_of((uint32_t)(off / DRM_MAP_STRIDE), node);
    uint64_t phys = (b && page < b->nframes) ? b->frames[page] : 0;
    if (phys && pmm_refcountable(phys)) pmm_addref(phys); else phys = 0;
    drm_lk_give();
    return phys;
}
uint64_t drm_map_size(int node, uint64_t off) {
    drm_lk_take();
    struct drm_bo *b = bo_of((uint32_t)(off / DRM_MAP_STRIDE), node);
    uint64_t n = b ? (uint64_t)b->nframes * PAGE_SIZE : 0;
    drm_lk_give();
    return n;
}

long nvdrm_ioctl(unsigned long req, void *uarg);
int  nvgpu_drm_ok(void);
int drm_open_node(void) {
    int nv = 0;
    if (!virtio_gpu_has_3d()) {
        if (!nvgpu_drm_ok()) return -1;
        nv = 1;
    }
    int got = -1;
    drm_lk_take();
    for (int i = 0; i < DRM_NODES; i++)
        if (!g_node[i].used) { g_node[i].used = 1; g_node[i].nv = nv; got = i; break; }
    drm_lk_give();
    return got;
}
void drm_close_node(int id) {
    if (id < 0 || id >= DRM_NODES || !g_node[id].used) return;
    drm_lk_take();
    for (int i = 0; i < DRM_BO_N; i++)
        if (g_bo[i].used && g_bo[i].node == id) bo_free(&g_bo[i]);
    if (g_node[id].ctx && !g_node[id].nv) { virtio_gpu_ctx_destroy((uint32_t)id + 1); g_node[id].ctx = 0; }
    g_node[id].used = 0; g_node[id].nv = 0;
    drm_lk_give();
}

int drm_is_node_path(const char *path) {
    if (!path) return 0;
    return strcmp(path, "/dev/dri/renderD128") == 0;
}

static void drm_seen(unsigned long req, const char *what, long rc) {
    static unsigned long seen[32]; static int nseen;
    for (int i = 0; i < nseen; i++) if (seen[i] == req) return;
    if (nseen < 32) seen[nseen++] = req;
    kprintf("[drm] %s (0x%lx) -> %ld\n", what, req, rc);
}

static int drm_node_of_fd(int fd) {
    int n = app_fd_obj(fd);
    return (n >= 0 && n < DRM_NODES && g_node[n].used) ? n : -1;
}

static long drm_ioctl_nl(int fd, int node, unsigned long req, void *uarg);
long drm_ioctl(int fd, unsigned long req, void *uarg) {
    int node = drm_node_of_fd(fd);
    if (node >= 0 && g_node[node].nv) return nvdrm_ioctl(req, uarg);
    if (!virtio_gpu_has_3d()) { drm_seen(req, "any ioctl with no 3D device", E_NODEV); return E_NODEV; }
    drm_lk_take();
    long r = drm_ioctl_nl(fd, node, req, uarg);
    drm_lk_give();
    return r;
}
static long drm_ioctl_nl(int fd, int node, unsigned long req, void *uarg) {
    (void)fd;
    switch (req) {

    case DRM_IOCTL_VERSION: {
        struct drm_version v;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof v)) return E_FAULT;
        memcpy(&v, uarg, sizeof v);
        v.version_major = 0; v.version_minor = 0; v.version_patchlevel = 0;
        static const char *nm = "virtio_gpu";
        static const char *dt = "0";
        static const char *ds = "virtio GPU (OS-DEV)";
        struct { uint64_t *len; uint64_t ptr; const char *src; } f[3] = {
            { &v.name_len, v.name, nm }, { &v.date_len, v.date, dt }, { &v.desc_len, v.desc, ds }
        };
        for (int i = 0; i < 3; i++) {
            uint64_t n = strlen(f[i].src);
            if (f[i].ptr && *f[i].len) {
                uint64_t cap = *f[i].len;
                uint64_t cp = n < cap ? n : cap;
                if (!vmm_user_ok(f[i].ptr, cp)) return E_FAULT;
                memcpy((void *)(uintptr_t)f[i].ptr, f[i].src, cp);
                *f[i].len = cp;
            } else {
                *f[i].len = n;
            }
        }
        memcpy(uarg, &v, sizeof v);
        drm_seen(req, "VERSION", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_GETPARAM: {
        struct drm_virtgpu_getparam gp;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof gp)) return E_FAULT;
        memcpy(&gp, uarg, sizeof gp);
        uint64_t out = 0;
        switch (gp.param) {
        case VIRTGPU_PARAM_3D_FEATURES:      out = 1; break;
        case VIRTGPU_PARAM_CAPSET_QUERY_FIX: out = 1; break;
        case VIRTGPU_PARAM_RESOURCE_BLOB:    out = 0; break;
        case VIRTGPU_PARAM_HOST_VISIBLE:     out = 0; break;
        case VIRTGPU_PARAM_CROSS_DEVICE:     out = 0; break;
        case VIRTGPU_PARAM_CONTEXT_INIT:     out = 0; break;
        case VIRTGPU_PARAM_SUPPORTED_CAPSET_IDs:
            out = (1ull << virtio_gpu_capset_id());
            break;
        default:
            drm_seen(req, "GETPARAM(unknown)", E_INVAL);
            return E_INVAL;
        }
        if (!gp.value || !vmm_user_ok(gp.value, sizeof out)) return E_FAULT;
        memcpy((void *)(uintptr_t)gp.value, &out, sizeof out);
        drm_seen(req, "GETPARAM", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_GET_CAPS: {
        struct drm_virtgpu_get_caps gc;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof gc)) return E_FAULT;
        memcpy(&gc, uarg, sizeof gc);
        if (!gc.addr || !gc.size) return E_INVAL;
        {   static unsigned char said[8];
            unsigned idx = gc.cap_set_id < 8 ? gc.cap_set_id : 7;
            if (!said[idx]) {
                said[idx] = 1;
                kprintf("[drm] GET_CAPS capset %u ver %u size %u -> %s\n",
                        gc.cap_set_id, gc.cap_set_ver, gc.size,
                        gc.cap_set_id == virtio_gpu_capset_id() ? "serving it"
                                                                : "REFUSED, not offered");
            }
        }
        if (gc.cap_set_id != virtio_gpu_capset_id()) return E_INVAL;
        if (gc.size > virtio_gpu_capset_size()) gc.size = virtio_gpu_capset_size();
        if (!vmm_user_ok(gc.addr, gc.size)) return E_FAULT;
        static uint8_t stage[4096];
        int n = virtio_gpu_get_capset(gc.cap_set_id, gc.cap_set_ver, stage,
                                      gc.size < sizeof stage ? gc.size : (uint32_t)sizeof stage);
        if (n <= 0) { drm_seen(req, "GET_CAPS(device refused)", E_INVAL); return E_INVAL; }
        memcpy((void *)(uintptr_t)gc.addr, stage, (uint64_t)n);
        drm_seen(req, "GET_CAPS", n);
        return 0;
    }

    case DRM_IOCTL_GET_CAP: {
        struct drm_get_cap gp;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof gp)) return E_FAULT;
        memcpy(&gp, uarg, sizeof gp);
        gp.value = 0;
        if (gp.capability == DRM_CAP_PRIME)
            gp.value = DRM_PRIME_CAP_IMPORT | DRM_PRIME_CAP_EXPORT;
        memcpy(uarg, &gp, sizeof gp);
        drm_seen(req, "GET_CAP", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_RESOURCE_CREATE: {
        struct drm_virtgpu_resource_create rc;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof rc)) return E_FAULT;
        memcpy(&rc, uarg, sizeof rc);
        uint32_t ctx = node_ctx(node);
        if (!ctx) { drm_seen(req, "RESOURCE_CREATE but no virgl context", E_NODEV); return E_NODEV; }

        int slot = -1;
        for (int i = 0; i < DRM_BO_N; i++) if (!g_bo[i].used) { slot = i; break; }
        if (slot < 0) { drm_seen(req, "RESOURCE_CREATE: object table full", E_NOSPC); return E_NOSPC; }
        struct drm_bo *b = &g_bo[slot];
        memset(b, 0, sizeof *b);
        b->used = 1; b->node = node;
        b->res_id = __atomic_fetch_add(&g_next_res, 1, __ATOMIC_RELAXED);

        if (virtio_gpu_res_create_3d(ctx, b->res_id, rc.target, rc.format, rc.bind,
                                     rc.width, rc.height, rc.depth, rc.array_size,
                                     rc.last_level, rc.nr_samples, rc.flags) != 0) {
            b->used = 0;
            drm_seen(req, "RESOURCE_CREATE: the device refused CREATE_3D", E_INVAL);
            return E_INVAL;
        }
        if (rc.size) {
            if (bo_attach_backing(b, rc.size) != 0) {
                bo_free(b);
                drm_seen(req, "RESOURCE_CREATE: backing could not be allocated/attached", E_NOSPC);
                return E_NOSPC;
            }
            b->bytes = rc.size;
        }
        if (virtio_gpu_ctx_attach(ctx, b->res_id, 1) != 0) {
            bo_free(b);
            drm_seen(req, "RESOURCE_CREATE: CTX_ATTACH_RESOURCE refused", E_INVAL);
            return E_INVAL;
        }
        rc.bo_handle  = (uint32_t)slot + 1;
        rc.res_handle = b->res_id;
        memcpy(uarg, &rc, sizeof rc);
        drm_seen(req, "RESOURCE_CREATE", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_RESOURCE_INFO: {
        struct drm_virtgpu_resource_info ri;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof ri)) return E_FAULT;
        memcpy(&ri, uarg, sizeof ri);
        struct drm_bo *b = bo_of(ri.bo_handle, node);
        if (!b) return E_INVAL;
        ri.res_handle = b->res_id;
        ri.size       = (uint32_t)b->nframes * PAGE_SIZE;
        ri.blob_mem   = 0;
        memcpy(uarg, &ri, sizeof ri);
        drm_seen(req, "RESOURCE_INFO", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_MAP: {
        struct drm_virtgpu_map mp;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof mp)) return E_FAULT;
        memcpy(&mp, uarg, sizeof mp);
        struct drm_bo *b = bo_of(mp.handle, node);
        if (!b) return E_INVAL;
        if (!b->nframes) {
            drm_seen(req, "MAP of a resource with no guest backing", E_INVAL);
            return E_INVAL;
        }
        mp.offset = (uint64_t)mp.handle * DRM_MAP_STRIDE;
        memcpy(uarg, &mp, sizeof mp);
        drm_seen(req, "MAP", 0);
        return 0;
    }

    case DRM_IOCTL_GEM_CLOSE: {
        struct drm_gem_close gc;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof gc)) return E_FAULT;
        memcpy(&gc, uarg, sizeof gc);
        struct drm_bo *b = bo_of(gc.handle, node);
        if (!b) return E_INVAL;
        bo_free(b);
        drm_seen(req, "GEM_CLOSE", 0);
        return 0;
    }

    case DRM_IOCTL_PRIME_HANDLE_TO_FD: {
        struct drm_prime_handle ph;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof ph)) return E_FAULT;
        memcpy(&ph, uarg, sizeof ph);
        struct drm_bo *b = bo_of(ph.handle, node);
        if (!b) { drm_seen(req, "PRIME_HANDLE_TO_FD on an unknown handle", E_INVAL); return E_INVAL; }
        int fd = app_drm_prime_fd(ph.handle);
        if (fd < 0) { drm_seen(req, "PRIME_HANDLE_TO_FD: no descriptor available", E_MFILE); return E_MFILE; }
        ph.fd = fd;
        memcpy(uarg, &ph, sizeof ph);
        drm_seen(req, "PRIME_HANDLE_TO_FD", fd);
        return 0;
    }

    case DRM_IOCTL_PRIME_FD_TO_HANDLE: {
        struct drm_prime_handle ph;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof ph)) return E_FAULT;
        memcpy(&ph, uarg, sizeof ph);
        int h = app_drm_prime_handle_of(ph.fd);
        if (h <= 0 || !bo_of((uint32_t)h, node)) {
            drm_seen(req, "PRIME_FD_TO_HANDLE: that descriptor names no object", E_INVAL);
            return E_INVAL;
        }
        ph.handle = (uint32_t)h;
        memcpy(uarg, &ph, sizeof ph);
        drm_seen(req, "PRIME_FD_TO_HANDLE", h);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_EXECBUFFER: {
        struct drm_virtgpu_execbuffer eb;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof eb)) return E_FAULT;
        memcpy(&eb, uarg, sizeof eb);
        uint32_t ctx = node_ctx(node);
        if (!ctx) return E_NODEV;
        if (!eb.command || !eb.size) return E_INVAL;
        if (!vmm_user_ok(eb.command, eb.size)) return E_FAULT;
        int rc = virtio_gpu_submit_3d(ctx, (const void *)(uintptr_t)eb.command, eb.size);
        if (rc != 0) { drm_seen(req, "EXECBUFFER: the device refused SUBMIT_3D", E_INVAL); return E_INVAL; }
        if (eb.fence_fd >= 0) { eb.fence_fd = -1; memcpy(uarg, &eb, sizeof eb); }
        drm_seen(req, "EXECBUFFER", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_TRANSFER_TO_HOST:
    case DRM_IOCTL_VIRTGPU_TRANSFER_FROM_HOST: {
        struct drm_virtgpu_3d_transfer tr;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof tr)) return E_FAULT;
        memcpy(&tr, uarg, sizeof tr);
        struct drm_bo *b = bo_of(tr.bo_handle, node);
        if (!b) return E_INVAL;
        uint32_t ctx = node_ctx(node);
        if (!ctx) return E_NODEV;
        int to_host = (req == DRM_IOCTL_VIRTGPU_TRANSFER_TO_HOST);
        int rc = virtio_gpu_transfer_3d(ctx, b->res_id, to_host,
                                        tr.box.x, tr.box.y, tr.box.z,
                                        tr.box.w, tr.box.h, tr.box.d,
                                        tr.offset, tr.level, tr.stride, tr.layer_stride);
        if (rc != 0) {
            drm_seen(req, to_host ? "TRANSFER_TO_HOST refused" : "TRANSFER_FROM_HOST refused", E_INVAL);
            return E_INVAL;
        }
        drm_seen(req, to_host ? "TRANSFER_TO_HOST" : "TRANSFER_FROM_HOST", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_WAIT: {
        struct drm_virtgpu_3d_wait wt;
        if (!uarg || !vmm_user_ok((uint64_t)(uintptr_t)uarg, sizeof wt)) return E_FAULT;
        memcpy(&wt, uarg, sizeof wt);
        if (!bo_of(wt.handle, node)) return E_INVAL;
        drm_seen(req, "WAIT (submission is synchronous: never busy)", 0);
        return 0;
    }

    case DRM_IOCTL_VIRTGPU_CONTEXT_INIT:
        drm_seen(req, "CONTEXT_INIT (we advertise it as unsupported)", E_INVAL);
        return E_INVAL;

    default:
        drm_seen(req, "an ioctl this node does not implement", E_NOTTY);
        return E_NOTTY;
    }
}
