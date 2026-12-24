#include "record.h"
#include <url.c>

static const char ALPHABET[] = "htps:/.com?#=&abcXY01//data:file:";

static void split(const char *url, int size) {
    char *host = calloc(1, size);
    const char *path = url_split(url, host, size);
    fold(host, strlen(host));
    fold(path, strlen(path));
    free(host);
}

static void host_port(const char *authority, int size, int fallback) {
    char *host = calloc(1, size);
    int port = url_host_port(authority, host, size, fallback);
    fold(host, strlen(host));
    fold_number(port);
    free(host);
}

static void request_path(const char *path, int size) {
    char *out = calloc(1, size);
    url_request_path(path, out, size);
    fold(out, strlen(out));
    free(out);
}

static void resolve(const char *base, const char *src, int len, int size) {
    char *out = calloc(1, size), *exact = malloc(len ? len : 1);
    memcpy(exact, src, len);
    int ok = resolve_img_url(base, exact, len, out, size);
    fold_number(ok);
    if (ok) fold(out, strlen(out));
    free(exact);
    free(out);
}

int main(void) {
    static const char *const URLS[] = {
        "http://example.com/path?q=1", "https://a.b.c/", "https://host", "nohostonly", "http://x.com", "https://",
        "http://", "///", "h", "", "https://very-long-host-name-that-exceeds-small-buffers.example.com/p", "://x", "/",
        "example.com:8080", "h:", "h:0", "h:65535", "h:65536", "h:80x", "h:8x0", "/page.html#section",
        "/search?q=x#top", "/p#a#b", "http://e.com/a/b/p.html", "http://e.com/login?next=/acct/settings",
        "https://e.com/a/b?old=1#x/y" };
    static const char *const SOURCES[] = {
        "img.png", "/root.png", "http://other.com/a.png", "HTTPS://Other.com/a/../b", "//cdn.com/a/./b/../c.png",
        "?page=2", "data:image/png;base64,AAAA", "FILE:///etc/passwd", "../up.png", "../../top.png", "./here.png",
        "../../../x.png", "..", ".", "a/..", "/..//../a", "http://o.com/a/../b.png?x=../y#../z", "" };
    enum { NURLS = sizeof URLS / sizeof *URLS, NSOURCES = sizeof SOURCES / sizeof *SOURCES };

    for (int i = 0; i < NURLS; i++)
        for (int size = 1; size <= 80; size++) {
            split(URLS[i], size);
            host_port(URLS[i], size, 443);
            request_path(URLS[i], size);
        }
    record_fold("urls");
    for (int i = 0; i < NURLS; i++)
        for (int k = 0; k < NSOURCES; k++)
            for (int size = 1; size <= 80; size++) resolve(URLS[i], SOURCES[k], strlen(SOURCES[k]), size);
    record_fold("sources");

    rng_seed(0x1234);
    for (int batch = 0; batch < 40; batch++) {
        for (int i = 0; i < 10000; i++) {
            char text[49], base[33];
            int len = rng_below(48), base_len = rng_below(32), plain = rng_below(2);
            for (int k = 0; k < len; k++)
                text[k] = plain ? ALPHABET[rng_below(sizeof ALPHABET - 1)] : (char)rng_below(256);
            for (int k = 0; k < base_len; k++) base[k] = ALPHABET[rng_below(sizeof ALPHABET - 1)];
            text[len] = base[base_len] = 0;
            split(text, 1 + rng_below(32));
            host_port(text, 1 + rng_below(16), 80);
            request_path(text, 1 + rng_below(24));
            resolve(base, text, len, 1 + rng_below(40));
        }
        char name[32];
        snprintf(name, sizeof name, "random %d", batch);
        record_fold(name);
    }
    return 0;
}
