#include "ulib.h"
#include "image.h"


static uint8_t g_file[512 * 1024];
static char    g_report[8192];
static int     g_rlen;

static void rep(const char *s) { while (*s && g_rlen < (int)sizeof(g_report) - 1) g_report[g_rlen++] = *s++; g_report[g_rlen] = 0; }
static void rep_int(long v) { char b[24]; int i = 0; if (v < 0) { rep("-"); v = -v; } if (!v) b[i++] = '0'; while (v) { b[i++] = (char)('0' + v % 10); v /= 10; } while (i) { char c[2] = { b[--i], 0 }; rep(c); } }

static void decode_one(const char *name) {
    long n = sys_readfile(name, g_file, sizeof(g_file));
    if (n <= 0) return;
    const uint8_t *d = g_file;
    int len = (int)n, w = 0, h = 0;
    const char *fmt = "unknown";
    if (len >= 4 && d[0] == 0x89 && d[1] == 'P') fmt = "PNG";
    else if (len >= 4 && d[0] == 'G' && d[1] == 'I') fmt = "GIF";
    else if (len >= 3 && d[0] == 0xFF && d[1] == 0xD8) fmt = "JPEG";
    else if (len >= 2 && d[0] == 'B' && d[1] == 'M') fmt = "BMP";
    else if (d[0] == '<') fmt = "SVG";
    else if (len >= 12 && d[0] == 'R' && d[8] == 'W') fmt = "WEBP";
    uint8_t *rgba = d[0] == '<' ? decode_svg(d, len, &w, &h) : decode_image(d, len, &w, &h);
    rep(name); rep(": "); rep(fmt);
    if (rgba) {
        unsigned long sum = 0;
        for (long i = 0; i < (long)w * h * 4; i++) sum = sum * 31u + rgba[i];
        rep(" "); rep_int(w); rep("x"); rep_int(h); rep(" checksum="); rep_int((long)(sum & 0x7fffffff));
    } else {
        rep(" decode FAILED");
    }
    free(rgba);
    rep("\n");
}

int main(void) {
    sys_pledge("stdio rpath wpath");
    rep("from-scratch image decoders, now running in RING 3 (not the kernel):\n\n");
    static const char *files[] = { "TEST.PNG", "ICON.PNG", "PHOTO.JPG", "ANIM.GIF",
                                    "LOGO.SVG", "ICON.SVG", "GRAD.SVG", 0 };
    for (int i = 0; files[i]; i++) decode_one(files[i]);
    print(g_report);
    sys_writefile("IMGDEC.TXT", g_report, (unsigned long)g_rlen);
    return 0;
}
