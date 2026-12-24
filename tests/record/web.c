#include "record.h"
#include <htmlattr.c>
#include <cssprop.c>
#include <htmlentity.c>
#include <color.c>
#include <cssel.h>
#include <cssborder.h>
#include <cookiejar.h>
#include <wsframe.h>
#include <wsclient.h>
#define lc http_lc
#include <http.c>
#undef lc
#include <reader.c>

static char text[4096];
static int len;

static void pick(const char *const *words, int count, int most) {
    len = 0;
    for (int parts = rng_below(most); parts > 0; parts--) {
        const char *word = words[rng_below(count)];
        while (*word) text[len++] = *word++;
    }
    text[len] = 0;
}
#define PICK(words, most) pick(words, sizeof words / sizeof *words, most)

static void attributes(void) {
    static const char *const words[] = { "href", "HREF", "id", "data-href", " ", "\t", "\n", "\f", "=", "\"", "'", ">", "/", "x", "12", "9999", "class", "-" };
    static const char *const names[] = { "href", "id", "class", "x" };
    for (int i = 0; i < 40000; i++) {
        PICK(words, 14);
        for (int k = 0; k < 4; k++) {
            const char *value;
            int size;
            int found = find_attr(text, len, names[k], &value, &size);
            fold_number(found ? value - text : -1);
            if (found) fold(value, size);
            fold_number(has_attr(text, len, names[k]));
            fold_number(attr_int(text, len, names[k]));
        }
    }
    record_fold("attributes");
}

static void entities(void) {
    static const char *const words[] = { "&", "#", "x", "X", ";", "amp", "lt", "rArr", "larr", "Prime", "prime", "bdquo", "0", "65", "2026", "ffffff", "E9", "00000", "z" };
    for (uint32_t cp = 0; cp < 0x3000; cp++) fold_byte(uni_to_ascii(cp));
    for (int i = 0; i < 60000; i++) {
        PICK(words, 8);
        text[0] = '&';
        char out = 0;
        int size = i % 2 ? decode_entity(text, len, &out) : 0;
        fold_number(size);
        fold_number(size ? (uint8_t)out : 0);
        for (int k = 0; k < 5; k++) { uint8_t byte = (uint8_t)rng_next(); text[k] = (char)(rng_below(4) ? byte | 0x80 : byte); }
        unsigned cp;
        size = decode_utf8(text, rng_below(6), &cp);
        fold_number(size);
        fold_number(cp);
    }
    record_fold("entities");
}

static void styles(void) {
    static const char *const words[] = { "border", "border-top", "border-left", "BORDER-RIGHT", "border-bottom", "color", ":", ";", " ", "\t", "}", "!important", "1px", "0", "12", "3px", "none", "hidden", "solid", "red", "#f00", "#zz", "black", "\"", "rgb(1,2,3)", "99999999999px" };
    for (int i = 0; i < 60000; i++) {
        PICK(words, 14);
        int start, end;
        int found = style_prop(text, len, "color", 5, &start, &end);
        fold_number(found ? start : -1);
        if (found) fold(text + start, end - start);
        fold_number(parse_style_border(text, len));
    }
    record_fold("styles");
}

static void part(const char *s) { fold(s, strlen(s)); }

static void selectors(void) {
    static const char *const words[] = { "div", "P", "h1", ".", "#", "[", "]", "=", "~=", "^", "$=", "*", "\"", "'", ":", "::", "root", "not", "(", ")", " ", ">", "+", "~", "\t", "a-b", "_c", "href", "averyveryverylongname", ",", ".big", "#main", "x" };
    for (int i = 0; i < 200000; i++) {
        PICK(words, 10);
        sel_t s;
        memset(&s, 0, sizeof s);
        int ok = sel_parse(text, &s);
        fold_number(ok);
        if (!ok) continue;
        part(s.tag); part(s.cls); part(s.id); part(s.attr); part(s.aval); part(s.dtag); part(s.dcls);
        fold_number(s.aop);
        fold_number(class_has_all("big a-b  x_c\tx", 14, s.cls));
        fold_number(sel_class_count(s.cls));
    }
    record_fold("selectors");
}

static void responses(void) {
    static const char *const words[] = { "Transfer-Encoding:", "transfer-encoding: ", "chunked", "CHUNKED", "gzip, ", "\r\n", "\n", "Location: ", "location:", " ", "\t", "http://a/b", "x", "4\r\n", "a;q=1\r\n", "0\r\n", "wiki", "FFFFFFFFF", "\r\n\r\n" };
    for (int i = 0; i < 60000; i++) {
        PICK(words, 14);
        char out[40];
        fold_number(http_is_chunked(text, len));
        int found = http_find_loc(text, len, out, sizeof out);
        fold_number(found);
        if (found) part(out);
        int size = http_dechunk(text, len, 4096);
        fold(text, size);
    }
    record_fold("responses");
}

static void cookies(void) {
    static cj_jar jar;
    static const char *const words[] = { "a", "b", "Sid", "=", "=", "1", "long value", ";", "; ", "; Path=/x", "; Path=/", "; Domain=.ex.org", "; domain=org", "; Domain=a.ex.org", "; Secure", "; HttpOnly", "; Max-Age=5", "; max-age=-1", "; Max-Age=100000", "; Expires=x", "\t", " ", "\r\nSet-Cookie: ", "\r\nset-cookie:", "\r\n\r\n" };
    static const char *const hosts[] = { "a.ex.org", "ex.org", "EX.org", "b.a.ex.org", "org", "nex.org" };
    static const char *const paths[] = { "/", "/x", "/x/y", "/xy", "", "/x/" };
    for (int i = 0; i < 60000; i++) {
        PICK(words, 9);
        const char *host = hosts[rng_below(6)], *path = paths[rng_below(6)];
        uint64_t now = 1 + (uint64_t)i * 10;
        fold_number(i % 3 ? cj_set(&jar, host, path, text, now) : cj_harvest(&jar, host, path, text, len, now));
        char out[200];
        host = hosts[rng_below(6)], path = paths[rng_below(6)];
        int secure = rng_below(2), hidden = rng_below(2);
        int size = cj_header(&jar, host, path, secure, hidden, now, out, 1 + rng_below(sizeof out));
        fold(out, size);
        if (i % 5000 == 4999) cj_clear(&jar);
    }
    record_fold("cookies");
}

static void pages(void) {
    static const char *const words[] = { "<main>", "</main>", "<article>", "</article>", "<article-x>", "<div id=content>", "<div id='bodyContent' class=x>", "<DIV role=\"main\">", "</div>", "<div>", "<p>", "<!--", "-->", "<script>", "</script>", "<style>", "</style >", "<", ">", "\"", "Some words that a reader would like to see on this page. ", "Some more words that a reader would like to see on this page. ", "<section id=main>", "</section>", "<main-x a=1>", " \n" };
    for (int i = 0; i < 60000; i++) {
        PICK(words, 24);
        int from = 0, to = 0;
        int found = reader_main_region(text, len, &from, &to);
        fold_number(found ? from : -1);
        fold_number(found ? to : -1);
    }
    record_fold("pages");
}

static void sockets(void) {
    static uint8_t payload[70000], out[70100], back[70000];
    for (int i = 0; i < 3000; i++) {
        size_t n = rng_below(i % 50 ? 300 : 70000);
        for (size_t k = 0; k < n; k++) payload[k] = (uint8_t)rng_next();
        uint8_t mask[4];
        for (int k = 0; k < 4; k++) mask[k] = (uint8_t)rng_next();
        size_t room = rng_below(8) ? sizeof out : rng_below(320);
        int opcode = rng_below(16);
        long size = i % 2 ? ws_build_client_frame(opcode, payload, n, mask, out, room) : ws_build_server_frame(opcode, payload, n, out, room);
        fold_number(size);
        if (size < 0) continue;
        fold(out, size);
        size_t given = rng_below(4) ? (size_t)size : rng_below(size), used = 0;
        size_t most = rng_below(4) ? sizeof back : rng_below(300);
        int last = 0, op = 0;
        uint64_t length = 0;
        int got = ws_parse_frame(out, given, &last, &op, back, most, &length, &used);
        fold_number(got);
        if (got) { fold_number(last); fold_number(op); fold_number(length); }
        if (got == 1) { fold_number(used); fold(back, length); }
        char line[200];
        size_t some = rng_below(40);
        if (some < n) n = some;
        ws_base64(payload, n, line);
        part(line);
        static const char *const words[] = { "HTTP/1.", "1", "0", " ", " 101 ", "404", " 20x", "OK", "\r\n" };
        PICK(words, 7);
        fold_number(ws_handshake_status(text, len));
        size = ws_build_handshake("example.org:8080", "/chat", "a2V5", (char *)out, 100 + rng_below(100));
        fold_number(size);
        if (size > 0) fold(out, size);
    }
    record_fold("sockets");
}

int main(void) {
    rng_seed(0x3EB);
    attributes();
    entities();
    styles();
    selectors();
    responses();
    cookies();
    pages();
    sockets();
    return 0;
}
