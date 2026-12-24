#include "font.h"
#include "browser.h"
#include "net.h"
#include "fb.h"
#include "png.h"
#include "gif.h"
#include "jpeg.h"
#include "layout.h"
#include "svg.h"
#include "bmp.h"
#include "webp.h"
#include "image.h"
#include "tls.h"
#include "js.h"
#include "console.h"
#include "kheap.h"
#include "string.h"
#include "task.h"
#include "timer.h"
#include "vfs.h"
#include "http.h"
#include "htmlentity.h"
#include "htmlattr.h"
#include "url.h"
#include "cssel.h"
#include "color.h"
#include "cssprop.h"
#include "cssborder.h"
#include "reader.h"
#include <stdint.h>
#include <stddef.h>

#define RAW_MAX   1048576
#define TEXT_MAX  196608
#define TOK_MAX   22000
#define SCRIPT_MAX 16384
#define HREF_MAX  32768
#define LINK_MAX  2000
#define LREC_MAX  1024
#define URL_MAX   160
#define ADDR_H    30
#define GW        8
#define NO_LINK   0xFFFF
#define IMG_SLOTS 6
#define IMG_READ_MAX 131072
#define LOCAL_IMG_MAX (1024*1024)
#define DATA_URI_B64_MAX 262144
#define IMG_MAX_H 360
#define REMOTE_IMG_MAX 6
#define IN_MAX    16
#define IN_VLEN   256

enum { STY_NORMAL, STY_H1, STY_H2, STY_LINK, STY_BOLD, STY_EM, STY_CODE, STY_STRIKE, STY_MARK, STY_SUB, STY_SUP };
enum { TK_WORD, TK_BREAK, TK_PARA, TK_HR, TK_IMG,
       TK_BORDER_OPEN, TK_BORDER_CLOSE,
       TK_FLEX_OPEN, TK_FLEX_CLOSE,
       TK_MAXW_OPEN, TK_MAXW_CLOSE,
       TK_BG_OPEN, TK_BG_CLOSE };
#define BORDER_PAD 6

typedef struct { uint32_t off; uint16_t len, link; uint8_t style, type; } tok_t;
typedef struct { uint16_t off, len; } href_t;
typedef struct { int16_t x, y, w, h; uint16_t link; } lrec_t;

#define CSS_MAX 160
#define SC_MAX  16

struct browser {
    char    url[URL_MAX];
    int     editing;
    int     edit_fresh;
    int     url_cur;
    int     viewsource;
    char   *raw;  int rawlen;
    char   *text; int textlen;
    tok_t  *toks; int ntok;
    char   *hrefs; int hreflen;
    href_t *links; int nlink;
    lrec_t *lrec;  int nlrec;
    lrec_t *wrec;  int nwrec;
    int     tsel0, tsel1;
    int     sel;
    int     linky[LINK_MAX];
    int     scroll, content_h, view_h;
    uint16_t pending_vmargin;
    char    status[40];
    char    title[64];
    char    title_js[64]; int title_js_set;
    volatile int loading;
    volatile int need_parse;
    volatile int closed;
    volatile int http_n;
    int     cert_status;
    int     chain_ok;
    int     host_match;
    char    cert_cn[48], cert_expiry[16];
    int     zoom;
    int     reader;
    volatile int want;
    char    cur[URL_MAX];
    char    hist[16][URL_MAX]; int histn;
    char    fwd[16][URL_MAX];  int fwdn;
    int     is_back;
    int     redirects;
    int     listdepth;
    char    listtype[8];
    int     listnum[8];
    char    listfmt[8];
    char    listmark[8];
    int     tdcount;
    int     finding;
    char    findq[40];
    int     find_tok;
    int     help_on;
    int     toky[TOK_MAX];
    char    anc_id[32][32]; uint16_t anc_tok[32]; int anc_n;
    uint8_t det_open[16];
    uint8_t *img; int imgw, imgh;
    uint8_t *framebuf; int nframes, curframe;
    int      framedelay[64];
    uint64_t frametick;
    uint8_t *imgs[IMG_SLOTS]; int imgsw[IMG_SLOTS], imgsh[IMG_SLOTS]; int nimg;
    char canv_id[IMG_SLOTS][32]; int canv_slot[IMG_SLOTS]; int n_canv;
    char     rimg_src[REMOTE_IMG_MAX][96];
    uint8_t *rimg_data[REMOTE_IMG_MAX];
    int      rimg_len[REMOTE_IMG_MAX];
    int      n_rimg;
    uint32_t curcolor;
    uint32_t tokcolor[TOK_MAX];
    int      curul;
    uint8_t  tokul[TOK_MAX];
    int      curtransform;
    uint32_t curbg;
    uint32_t tokbg[TOK_MAX];
    int      curalign;
    uint8_t  tokalign[TOK_MAX];
    int      curscale;
    uint8_t  tokscale[TOK_MAX];
    int      curlh_css;
    uint8_t  toklh[TOK_MAX];
    int      curindent;
    int      curprews;
    uint8_t  tokindent[TOK_MAX];
    char    *scripts; int scriptlen;
    int     bodyoff, bodylen;
    char    ls_keys[16][32]; char ls_vals[16][160]; int ls_n;
    char    oc_tag[16]; int oc_depth, oc_link, oc_style;
    struct { char tag[16]; char cls[32]; int depth; uint32_t savecolor, savebg; int savestyle, setstyle, saveul, savetransform, savealign, savescale, savelh, hidden, saveindent, saveprews; uint8_t hasborder; uint8_t hasflex; uint8_t hasmaxw; uint8_t hasbg; uint8_t padb; uint8_t margb; uint16_t boxh; uint16_t boxminh; uint16_t boxmaxh; uint8_t bordbox; uint8_t ovhidden; } sc[SC_MAX];
    int     sc_sp;
    int     n_hidden;
    sel_t   css_sel[CSS_MAX]; uint32_t css_color[CSS_MAX]; int16_t css_style[CSS_MAX]; uint8_t css_ul[CSS_MAX]; uint8_t css_transform[CSS_MAX]; uint32_t css_bg[CSS_MAX]; uint8_t css_align[CSS_MAX]; uint8_t css_size[CSS_MAX]; uint8_t css_disp[CSS_MAX]; uint8_t css_margin[CSS_MAX]; uint8_t css_indent[CSS_MAX]; uint32_t css_border[CSS_MAX]; uint8_t css_list[CSS_MAX]; uint8_t css_lineheight[CSS_MAX]; uint8_t css_ws[CSS_MAX]; uint16_t css_spec[CSS_MAX]; uint16_t css_imp[CSS_MAX];
    uint16_t css_w[CSS_MAX]; uint8_t css_mauto[CSS_MAX];
    uint8_t css_padl[CSS_MAX], css_padr[CSS_MAX], css_padt[CSS_MAX], css_padb[CSS_MAX];
    uint16_t css_h[CSS_MAX];
    int n_css;
    char    in_id[IN_MAX][32]; char in_val[IN_MAX][IN_VLEN]; int in_n;
    char    in_name[IN_MAX][32];
    char    ta_ids[8][32]; int ta_n;
    char    sel_ids[8][32]; char sel_vals[8][512]; int sel_n;
    char    focus_id[32];
    int     field_cur;
    char    form_action[URL_MAX];
};

static void drop_image(browser_t *b);
static void drop_image_slots(browser_t *b);
static void drop_remote_imgs(browser_t *b);
static int  decode_local_to_slot(browser_t *b, const char *path);
static int  decode_bytes_to_slot(browser_t *b, const uint8_t *data, int len);
static int  b64_decode(const char *in, int inlen, uint8_t *out, int cap);

static int tageq(const char *t, const char *lit) {
    int i = 0; while (t[i] && lit[i]) { if (t[i] != lit[i]) return 0; i++; }
    return t[i] == lit[i];
}
static int startsw(const char *s, const char *p) {
    while (*p) { if (*s != *p) return 0; s++; p++; } return 1;
}
static int streqs(const char *a, const char *b) {
    while (*a && *b) { if (*a != *b) return 0; a++; b++; } return *a == *b;
}
static void copy_url(char *dst, const char *src) {
    int i = 0; while (src[i] && i < URL_MAX - 1) { dst[i] = src[i]; i++; } dst[i] = 0;
}
static uint32_t color_for(int style) {
    switch (style) {
    case STY_H1:   return 0x10306E;
    case STY_H2:   return 0x243B70;
    case STY_LINK: return 0x1560C0;
    case STY_BOLD: return 0x101015;
    case STY_EM:   return 0x6A4A1A;
    case STY_CODE: return 0xA83254;
    case STY_STRIKE: return 0x808890;
    case STY_MARK: return 0x101015;
    default:       return 0x202024;
    }
}
static int lineh_for(int style) { return style == STY_H1 ? 34 : style == STY_H2 ? 24 : 18; }
static int scale_for(int style) { return style == STY_H1 ? 2 : 1; }

static void emit_word(browser_t *b, int start, int style, int link) {
    int len = b->textlen - start;
    if (len <= 0 || b->ntok >= TOK_MAX || b->n_hidden > 0) return;
    b->tokcolor[b->ntok] = b->curcolor;
    b->tokul[b->ntok] = (uint8_t)b->curul;
    b->tokbg[b->ntok] = b->curbg;
    b->tokalign[b->ntok] = (uint8_t)b->curalign;
    b->tokscale[b->ntok] = (uint8_t)b->curscale;
    b->toklh[b->ntok]    = (uint8_t)(b->curlh_css > 255 ? 255 : b->curlh_css);
    b->tokindent[b->ntok] = (uint8_t)(b->curindent > 255 ? 255 : b->curindent);
    b->toks[b->ntok++] = (tok_t){ (uint32_t)start, (uint16_t)len,
                                  (uint16_t)link, (uint8_t)style, TK_WORD };
}
static void emit_break(browser_t *b, int type) {
    uint16_t m = b->pending_vmargin; b->pending_vmargin = 0;
    if (b->ntok == 0 || b->n_hidden > 0) return;
    tok_t *last = &b->toks[b->ntok - 1];
    if (last->type == TK_WORD || last->type == TK_BORDER_CLOSE || last->type == TK_BG_CLOSE) {
        if (b->ntok >= TOK_MAX) return;
        b->toks[b->ntok++] = (tok_t){ m, 0, NO_LINK, STY_NORMAL, (uint8_t)type };
    } else {
        if (last->type == TK_BREAK && type == TK_PARA) last->type = TK_PARA;
        if (m > last->off) last->off = m;
    }
}
static void emit_literal(browser_t *b, const char *s, int style) {
    int start = b->textlen;
    for (int i = 0; s[i] && b->textlen < TEXT_MAX - 1; i++) b->text[b->textlen++] = s[i];
    emit_word(b, start, style, NO_LINK);
}
static void emit_literal_link(browser_t *b, const char *s, int link) {
    int start = b->textlen;
    for (int i = 0; s[i] && b->textlen < TEXT_MAX - 1; i++) b->text[b->textlen++] = s[i];
    emit_word(b, start, STY_LINK, link);
}
static const char *in_get(browser_t *b, const char *id);
static void in_set(browser_t *b, const char *id, const char *val);
static void in_name_set(browser_t *b, const char *id, const char *name);
static int dom_attr_region_at(browser_t *b, int off, int *as, int *ae);
static int browser_dom_get(const char *id, char *out, int max, int html);
static int canvas_new_slot(browser_t *b, int cw, int ch);
static void browser_canvas_op(const char *id, int op, int a, int by, int c, int d, const char *color, const char *text, int lw);
static void browser_dom_set(const char *id, const char *value, int html);

static int copy_decoded(char *dst, int dstmax, const char *src, int srclen) {
    int p = 0;
    for (int i = 0; i < srclen && p < dstmax; i++) {
        char c = src[i];
        if (c == '&') {
            char dec; int adv = decode_entity(src + i, srclen - i, &dec);
            if (adv) { c = dec; i += adv - 1; }
        }
        dst[p++] = c;
    }
    return p;
}

static void fmt_li_num(int n, char fmt, char *out, int max) {
    int p = 0; if (n < 1) n = 1; if (max < 2) { if (max > 0) out[0] = 0; return; }
    if (fmt == 'a' || fmt == 'A') {
        char base = (fmt == 'A') ? 'A' : 'a'; char tmp[8]; int k = 0;
        while (n > 0 && k < 7) { n--; tmp[k++] = (char)(base + n % 26); n /= 26; }
        while (k && p < max - 1) out[p++] = tmp[--k];
    } else if (fmt == 'i' || fmt == 'I') {
        static const int vals[] = {1000,900,500,400,100,90,50,40,10,9,5,4,1};
        static const char *syms[] = {"m","cm","d","cd","c","xc","l","xl","x","ix","v","iv","i"};
        if (n > 3999) n = 3999;
        for (int i = 0; i < 13 && p < max - 1; i++)
            while (n >= vals[i] && p < max - 1) { for (const char *s = syms[i]; *s && p < max - 1; s++) out[p++] = (fmt == 'I') ? (char)(*s - 32) : *s; n -= vals[i]; }
    } else {
        char tmp[12]; int k = 0; int t = n; while (t && k < 11) { tmp[k++] = (char)('0' + t % 10); t /= 10; }
        while (k && p < max - 1) out[p++] = tmp[--k];
    }
    out[p] = 0;
}

static int add_href(browser_t *b, const char *v, int vlen) {
    if (vlen <= 0 || b->nlink >= LINK_MAX || b->hreflen + vlen >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < vlen; i++) b->hrefs[b->hreflen++] = v[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)vlen };
    return b->nlink++;
}
static int add_input_link(browser_t *b, const char *id) {
    const char *pfx = "input:"; int pl = 6; int il = 0; while (id[il]) il++;
    if (il <= 0 || b->nlink >= LINK_MAX || b->hreflen + pl + il >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < il; i++) b->hrefs[b->hreflen++] = id[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + il) };
    return b->nlink++;
}
static int add_check_link(browser_t *b, const char *id) {
    const char *pfx = "check:"; int pl = 6; int il = 0; while (id[il]) il++;
    if (il <= 0 || b->nlink >= LINK_MAX || b->hreflen + pl + il >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < il; i++) b->hrefs[b->hreflen++] = id[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + il) };
    return b->nlink++;
}
static int add_select_link(browser_t *b, const char *id) {
    const char *pfx = "selcyc:"; int pl = 7; int il = 0; while (id[il]) il++;
    if (il <= 0 || b->nlink >= LINK_MAX || b->hreflen + pl + il >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < il; i++) b->hrefs[b->hreflen++] = id[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + il) };
    return b->nlink++;
}
static int add_det_link(browser_t *b, int idx) {
    char buf[8]; int p = 0; const char *pfx = "det:"; while (pfx[p]) { buf[p] = pfx[p]; p++; }
    if (idx >= 10) buf[p++] = (char)('0' + idx / 10);
    buf[p++] = (char)('0' + idx % 10); buf[p] = 0;
    if (b->nlink >= LINK_MAX || b->hreflen + p >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < p; i++) b->hrefs[b->hreflen++] = buf[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)p };
    return b->nlink++;
}
static int add_onclick(browser_t *b, const char *code, int codelen) {
    const char *pfx = "javascript:"; int pl = 11;
    if (codelen <= 0 || b->nlink >= LINK_MAX || b->hreflen + pl + codelen >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < codelen; i++) b->hrefs[b->hreflen++] = code[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + codelen) };
    return b->nlink++;
}
static int enclosing_form_start(browser_t *b, int pos) {
    const char *r = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    if (pos < lo) pos = lo; if (pos > hi) pos = hi;
    int form_at = -1;
    for (int i = lo; i < pos; i++) {
        if (r[i] != '<') continue;
        if (i + 5 < hi && lc(r[i+1])=='f' && lc(r[i+2])=='o' && lc(r[i+3])=='r' && lc(r[i+4])=='m'
            && (r[i+5]==' '||r[i+5]=='>'||r[i+5]=='\t'||r[i+5]=='\n'||r[i+5]=='\r')) form_at = i;
        else if (i + 5 < hi && r[i+1]=='/' && lc(r[i+2])=='f' && lc(r[i+3])=='o' && lc(r[i+4])=='r' && lc(r[i+5])=='m') form_at = -1;
    }
    return form_at;
}
static int fmt_int(char *out, int v) {
    int n = 0; unsigned int u; if (v < 0) { out[n++] = '-'; u = (unsigned int)(-v); } else u = (unsigned int)v;
    char rev[12]; int rn = 0; if (u == 0) rev[rn++] = '0'; else while (u) { rev[rn++] = (char)('0' + u % 10); u /= 10; }
    while (rn > 0) out[n++] = rev[--rn];
    return n;
}
static int submit_link_form(const char *hp, int len, int *skip) {
    int k = 7, neg = 0; if (k < len && hp[k] == '-') { neg = 1; k++; }
    int v = 0; while (k < len && hp[k] >= '0' && hp[k] <= '9') { v = v * 10 + (hp[k] - '0'); k++; }
    if (k < len && hp[k] == ':') k++;
    if (skip) *skip = k;
    return neg ? -v : v;
}
static int add_submit_link(browser_t *b, const char *action, int pos) {
    char pfx[24]; int pl = 0; const char *p0 = "submit:"; while (p0[pl]) { pfx[pl] = p0[pl]; pl++; }
    pl += fmt_int(pfx + pl, enclosing_form_start(b, pos)); pfx[pl++] = ':';
    int al = 0; while (action[al]) al++;
    if (b->nlink >= LINK_MAX || b->hreflen + pl + al >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < al; i++) b->hrefs[b->hreflen++] = action[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + al) };
    return b->nlink++;
}
static int add_event_link(browser_t *b, const char *id, int idlen) {
    const char *pfx = "event:"; int pl = 6;
    if (idlen <= 0 || b->nlink >= LINK_MAX || b->hreflen + pl + idlen >= HREF_MAX) return NO_LINK;
    int off = b->hreflen;
    for (int i = 0; i < pl; i++) b->hrefs[b->hreflen++] = pfx[i];
    for (int i = 0; i < idlen; i++) b->hrefs[b->hreflen++] = id[i];
    b->links[b->nlink] = (href_t){ (uint16_t)off, (uint16_t)(pl + idlen) };
    return b->nlink++;
}
static int url_encode(char *out, int cap, const char *s) {
    int o = 0;
    for (int i = 0; s[i] && o < cap - 3; i++) {
        char c = s[i];
        if ((c>='A'&&c<='Z')||(c>='a'&&c<='z')||(c>='0'&&c<='9')||c=='-'||c=='_'||c=='.'||c=='~') out[o++] = c;
        else if (c == ' ') out[o++] = '+';
        else { const char *h = "0123456789ABCDEF"; out[o++]='%'; out[o++]=h[(c>>4)&0xF]; out[o++]=h[c&0xF]; }
    }
    return o;
}
static int attr_eq(const char *v, int vl, const char *lit) {
    int i = 0; for (; i < vl; i++) { if (!lit[i] || lc(v[i]) != lc(lit[i])) return 0; } return lit[i] == 0;
}

static uint32_t parse_style_color(const char *s, int n) {
    for (int i = 0; i + 6 <= n; i++) {
        if (lc(s[i])=='c' && lc(s[i+1])=='o' && lc(s[i+2])=='l' && lc(s[i+3])=='o' && lc(s[i+4])=='r' && s[i+5]==':') {
            char before = (i > 0) ? s[i-1] : ' ';
            if (before==' ' || before==';' || before=='\t' || before=='\n' || before=='"' || before=='\'') {
                int k = i + 6; while (k < n && (s[k]==' '||s[k]=='\t')) k++;
                int vs = k; while (k < n && s[k] != ';' && s[k] != '}') k++;
                int ve = k; while (ve > vs && (s[ve-1]==' '||s[ve-1]=='\t')) ve--;
                return parse_color(s + vs, ve - vs);
            }
        }
    }
    return 0;
}
static int parse_style_textstyle(const char *s, int n) {
    int vs, ve;
    if (style_prop(s, n, "font-weight", 11, &vs, &ve)) {
        const char *v = s + vs; int vl = ve - vs;
        if (attr_eq(v, vl, "bold") || attr_eq(v, vl, "bolder") ||
            (vl >= 3 && v[0] >= '6' && v[0] <= '9'))
            return STY_BOLD;
    }
    if (style_prop(s, n, "font-style", 10, &vs, &ve)) {
        const char *v = s + vs; int vl = ve - vs;
        if (attr_eq(v, vl, "italic") || attr_eq(v, vl, "oblique")) return STY_EM;
    }
    if (style_prop(s, n, "font", 4, &vs, &ve)) {
        const char *v = s + vs; int vl = ve - vs;
        for (int i = 0; i + 4 <= vl; i++)
            if ((v[i]|32)=='b'&&(v[i+1]|32)=='o'&&(v[i+2]|32)=='l'&&(v[i+3]|32)=='d') return STY_BOLD;
        for (int i = 0; i + 6 <= vl; i++)
            if ((v[i]|32)=='i'&&(v[i+1]|32)=='t'&&(v[i+2]|32)=='a'&&(v[i+3]|32)=='l'&&(v[i+4]|32)=='i'&&(v[i+5]|32)=='c') return STY_EM;
    }
    if (style_prop(s, n, "text-decoration", 15, &vs, &ve) ||
        style_prop(s, n, "text-decoration-line", 20, &vs, &ve)) {
        const char *v = s + vs; int vl = ve - vs;
        for (int i = 0; i + 12 <= vl; i++)
            if (lc(v[i])=='l'&&lc(v[i+1])=='i'&&lc(v[i+2])=='n'&&lc(v[i+3])=='e'&&v[i+4]=='-'&&
                lc(v[i+5])=='t'&&lc(v[i+6])=='h'&&lc(v[i+7])=='r'&&lc(v[i+8])=='o'&&lc(v[i+9])=='u'&&lc(v[i+10])=='g'&&lc(v[i+11])=='h')
                return STY_STRIKE;
    }
    return -1;
}
static int parse_style_underline(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "text-decoration", 15, &vs, &ve) &&
        !style_prop(s, n, "text-decoration-line", 20, &vs, &ve)) return 0;
    for (int i = vs; i + 9 <= ve; i++)
        if (lc(s[i])=='u'&&lc(s[i+1])=='n'&&lc(s[i+2])=='d'&&lc(s[i+3])=='e'&&lc(s[i+4])=='r'&&
            lc(s[i+5])=='l'&&lc(s[i+6])=='i'&&lc(s[i+7])=='n'&&lc(s[i+8])=='e') return 1;
    for (int i = vs; i + 4 <= ve; i++)
        if (lc(s[i])=='n'&&lc(s[i+1])=='o'&&lc(s[i+2])=='n'&&lc(s[i+3])=='e') return 2;
    return 0;
}
static int parse_style_transform(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "text-transform", 14, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    if (attr_eq(v, vl, "uppercase")) return 1;
    if (attr_eq(v, vl, "lowercase")) return 2;
    return 0;
}
static uint32_t parse_style_bg(const char *s, int n) {
    int vs, ve;
    if (style_prop(s, n, "background-color", 16, &vs, &ve) ||
        style_prop(s, n, "background", 10, &vs, &ve))
        return parse_color(s + vs, ve - vs);
    return 0;
}
static int parse_style_align(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "text-align", 10, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    if (attr_eq(v, vl, "center")) return 1;
    if (attr_eq(v, vl, "right"))  return 2;
    return 0;
}
static int parse_style_whitespace(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "white-space", 11, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    if (attr_eq(v, vl, "pre") || attr_eq(v, vl, "pre-wrap") || attr_eq(v, vl, "pre-line")) return 1;
    if (attr_eq(v, vl, "normal") || attr_eq(v, vl, "nowrap")) return 2;
    return 0;
}
static int size_bucket(const char *v, int vl) {
    int i = 0, num = 0, seen = 0;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; seen = 1; }
    if (!seen) {
        if (attr_eq(v, vl, "large") || attr_eq(v, vl, "larger")) return 2;
        if (attr_eq(v, vl, "x-large") || attr_eq(v, vl, "xx-large")) return 3;
        return 0;
    }
    if (i < vl && v[i] == '.') { i++; while (i < vl && v[i] >= '0' && v[i] <= '9') i++; }
    const char *u = v + i; int ul = vl - i;
    if (ul >= 1 && u[0] == '%')                                          return num >= 175 ? 3 : num >= 119 ? 2 : 0;
    if (ul >= 2 && (u[0]|32)=='e' && (u[1]|32)=='m')                     return num >= 2 ? 3 : num >= 1 ? 2 : 0;
    if (ul >= 3 && (u[0]|32)=='r' && (u[1]|32)=='e' && (u[2]|32)=='m')   return num >= 2 ? 3 : num >= 1 ? 2 : 0;
    return num >= 28 ? 3 : num >= 19 ? 2 : 0;
}
static int font_size_off(const char *v, int vl) {
    for (int i = 0; i < vl; i++) {
        if (v[i] < '0' || v[i] > '9') continue;
        if (i > 0 && v[i-1] >= '0' && v[i-1] <= '9') continue;
        int j = i; while (j < vl && v[j] >= '0' && v[j] <= '9') j++;
        if (j < vl && v[j] == '.') { j++; while (j < vl && v[j] >= '0' && v[j] <= '9') j++; }
        char c = (j < vl) ? v[j] : 0;
        if (c == '%' || ((c|32) >= 'a' && (c|32) <= 'z')) return i;
    }
    return -1;
}
static int parse_style_fontsize(const char *s, int n) {
    int vs, ve;
    if (style_prop(s, n, "font-size", 9, &vs, &ve)) return size_bucket(s + vs, ve - vs);
    if (style_prop(s, n, "font", 4, &vs, &ve)) {
        int off = font_size_off(s + vs, ve - vs);
        if (off >= 0) return size_bucket(s + vs + off, ve - vs - off);
    }
    return 0;
}
static int parse_style_lineheight(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "line-height", 11, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    int i = 0; while (i < vl && (v[i]==' '||v[i]=='\t')) i++;
    if (vl - i >= 6 && (v[i]|32)=='n' && (v[i+1]|32)=='o' && (v[i+2]|32)=='r' && (v[i+3]|32)=='m' && (v[i+4]|32)=='a' && (v[i+5]|32)=='l') return 0;
    int num = 0, seen = 0;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; seen = 1; }
    if (!seen) return 0;
    int frac = 0;
    if (i < vl && v[i] == '.') {
        i++;
        if (i < vl && v[i] >= '0' && v[i] <= '9') { frac = v[i] - '0'; i++; }
        while (i < vl && v[i] >= '0' && v[i] <= '9') i++;
    }
    const char *u = v + i; int ul = vl - i;
    while (ul > 0 && (u[ul-1]==' '||u[ul-1]=='\t')) ul--;
    int px;
    int is_px  = (ul >= 2 && (u[0]|32)=='p' && (u[1]|32)=='x');
    int is_em  = (ul >= 2 && (u[0]|32)=='e' && (u[1]|32)=='m');
    int is_rem = (ul >= 3 && (u[0]|32)=='r' && (u[1]|32)=='e' && (u[2]|32)=='m');
    int is_pct = (ul >= 1 && u[0] == '%');
    if (is_px) {
        px = num;
    } else if (is_em || is_rem || ul == 0) {
        px = num * 16 + (frac * 16 + 5) / 10;
    } else if (is_pct) {
        px = (num * 16 + 50) / 100;
    } else {
        px = num;
    }
    if (px < 8)  return 8;
    if (px > 120) return 120;
    return px;
}
static int g_vp_w = 980, g_vp_h = 700;

static int css_unit_px(int num, const char *u, int ul) {
    if (ul >= 2 && (u[0]|32)=='v' && (u[1]|32)=='w') return num * g_vp_w / 100;
    if (ul >= 2 && (u[0]|32)=='v' && (u[1]|32)=='h') return num * g_vp_h / 100;
    if (ul >= 3 && (u[0]|32)=='r' && (u[1]|32)=='e' && (u[2]|32)=='m') return num * 16;
    if (ul >= 2 && (u[0]|32)=='e' && (u[1]|32)=='m') return num * 16;
    return num;
}

static int parse_px_val(const char *v, int vl) {
    int i = 0, num = 0, seen = 0;
    while (i < vl && (v[i] == ' ' || v[i] == '\t')) i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; seen = 1; }
    if (!seen) return 0;
    if (i < vl && v[i] == '.') { i++; while (i < vl && v[i] >= '0' && v[i] <= '9') i++; }
    const char *u = v + i; int ul = vl - i;
    num = css_unit_px(num, u, ul);
    return num > 120 ? 120 : num;
}
static int parse_style_vspace(const char *s, int n) {
    int m = 0, vs, ve;
    if (style_prop(s, n, "margin-top", 10, &vs, &ve))  m += parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "margin", 6, &vs, &ve))  m += parse_px_val(s + vs, ve - vs);
    return m > 200 ? 200 : m;
}

static int parse_style_margin_bottom(const char *s, int n) {
    int vs, ve, m = 0;
    if (style_prop(s, n, "margin-bottom", 13, &vs, &ve)) m = parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "margin", 6, &vs, &ve))    m = parse_px_val(s + vs, ve - vs);
    return m > 200 ? 200 : m;
}

static int parse_style_border_box(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "box-sizing", 10, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0;
    while (i < vl && v[i] == ' ') i++;
    return (vl - i >= 6 && (v[i]|32) == 'b' && (v[i+1]|32) == 'o' && (v[i+2]|32) == 'r');
}

static void parse_style_padding_tb(const char *s, int n, int *outt, int *outb) {
    int vs, ve, t = 0, bb = 0;
    if (style_prop(s, n, "padding-top", 11, &vs, &ve))    t = parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "padding", 7, &vs, &ve))    t = parse_px_val(s + vs, ve - vs);
    if (style_prop(s, n, "padding-bottom", 14, &vs, &ve)) bb = parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "padding", 7, &vs, &ve))    bb = parse_px_val(s + vs, ve - vs);
    *outt = t > 255 ? 255 : t; *outb = bb > 255 ? 255 : bb;
}

static inline int box_pad_top(const tok_t *tk)    { return (int)((tk->off >> 16) & 0xFF); }
static inline int box_pad_bottom(const tok_t *tk) { return (int)((tk->off >> 24) & 0xFF); }
static int shorthand_left(const char *v, int vl) {
    int st[4], n = 0, i = 0;
    while (i < vl && n < 4) {
        while (i < vl && (v[i] == ' ' || v[i] == '\t')) i++;
        if (i >= vl) break;
        st[n++] = i;
        while (i < vl && v[i] != ' ' && v[i] != '\t') i++;
    }
    if (n < 1) return 0;
    int li = (n >= 4) ? 3 : (n >= 2) ? 1 : 0;
    return parse_px_val(v + st[li], vl - st[li]);
}
static int parse_style_hspace(const char *s, int n) {
    int m = 0, vs, ve;
    if (style_prop(s, n, "margin-left", 11, &vs, &ve))  m += parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "margin", 6, &vs, &ve))   m += shorthand_left(s + vs, ve - vs);
    return m > 200 ? 200 : m;
}

static void parse_style_padding_lr(const char *s, int n, int *outl, int *outr) {
    int vs, ve, l = 0, r = 0;
    if (style_prop(s, n, "padding-left", 12, &vs, &ve))  l = parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "padding", 7, &vs, &ve))   l = shorthand_left(s + vs, ve - vs);
    if (style_prop(s, n, "padding-right", 13, &vs, &ve)) r = parse_px_val(s + vs, ve - vs);
    else if (style_prop(s, n, "padding", 7, &vs, &ve))   r = shorthand_left(s + vs, ve - vs);
    *outl = l > 255 ? 255 : l; *outr = r > 255 ? 255 : r;
}
static int parse_style_display(const char *s, int n) {
    int vs, ve;
    if (style_prop(s, n, "display", 7, &vs, &ve) && attr_eq(s + vs, ve - vs, "none")) return 1;
    if (style_prop(s, n, "visibility", 10, &vs, &ve) && attr_eq(s + vs, ve - vs, "hidden")) return 1;
    return 0;
}
static int parse_style_flex(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "display", 7, &vs, &ve)) return 0;
    if (!(attr_eq(s + vs, ve - vs, "flex") || attr_eq(s + vs, ve - vs, "inline-flex"))) return 0;
    if (style_prop(s, n, "flex-direction", 14, &vs, &ve) && attr_eq(s + vs, ve - vs, "column")) return 0;
    return 1;
}
static int parse_style_gap(const char *s, int n) {
    int vs, ve;
    if (style_prop(s, n, "gap", 3, &vs, &ve)) return parse_px_val(s + vs, ve - vs);
    if (style_prop(s, n, "column-gap", 10, &vs, &ve)) return parse_px_val(s + vs, ve - vs);
    return 0;
}
static int parse_style_justify(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "justify-content", 15, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    if (attr_eq(v, vl, "center")) return 1;
    if (attr_eq(v, vl, "flex-end") || attr_eq(v, vl, "end") || attr_eq(v, vl, "right")) return 2;
    if (attr_eq(v, vl, "space-between") || attr_eq(v, vl, "space-around") || attr_eq(v, vl, "space-evenly")) return 3;
    return 0;
}
static int parse_style_maxwidth(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "max-width", 9, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0, num = 0;
    while (i < vl && v[i] == ' ') i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; }
    num = css_unit_px(num, v + i, vl - i);
    return num > 4000 ? 4000 : num;
}

static int parse_style_width_px(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "width", 5, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0, num = 0, digits = 0;
    while (i < vl && v[i] == ' ') i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; digits++; }
    if (!digits) return 0;
    if (i < vl && v[i] == '%') return 0;
    num = css_unit_px(num, v + i, vl - i);
    return num > 4000 ? 4000 : num;
}

static int parse_style_height_px(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "height", 6, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0, num = 0, digits = 0;
    while (i < vl && v[i] == ' ') i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; digits++; }
    if (!digits) return 0;
    if (i < vl && v[i] == '%') return 0;
    num = css_unit_px(num, v + i, vl - i);
    return num > 4000 ? 4000 : num;
}

static int parse_style_minheight_px(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "min-height", 10, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0, num = 0, digits = 0;
    while (i < vl && v[i] == ' ') i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; digits++; }
    if (!digits) return 0;
    if (i < vl && v[i] == '%') return 0;
    num = css_unit_px(num, v + i, vl - i);
    return num > 4000 ? 4000 : num;
}

static int parse_style_float(const char *st, int n) {
    int vs, ve;
    if (!style_prop(st, n, "float", 5, &vs, &ve)) return 0;
    const char *v = st + vs; int vl = ve - vs, i = 0;
    while (i < vl && v[i] == ' ') i++;
    if (i + 4 <= vl && (v[i]|32)=='l' && (v[i+1]|32)=='e' && (v[i+2]|32)=='f' && (v[i+3]|32)=='t') return 1;
    if (i + 5 <= vl && (v[i]|32)=='r' && (v[i+1]|32)=='i' && (v[i+2]|32)=='g' && (v[i+3]|32)=='h' && (v[i+4]|32)=='t') return 2;
    return 0;
}

static int parse_style_clear(const char *st, int n) {
    int vs, ve;
    if (!style_prop(st, n, "clear", 5, &vs, &ve)) return 0;
    const char *v = st + vs; int vl = ve - vs, i = 0;
    while (i < vl && v[i] == ' ') i++;
    if (i + 4 <= vl && (v[i]|32)=='l' && (v[i+1]|32)=='e' && (v[i+2]|32)=='f' && (v[i+3]|32)=='t') return 1;
    if (i + 5 <= vl && (v[i]|32)=='r' && (v[i+1]|32)=='i' && (v[i+2]|32)=='g' && (v[i+3]|32)=='h' && (v[i+4]|32)=='t') return 2;
    if (i + 4 <= vl && (v[i]|32)=='b' && (v[i+1]|32)=='o' && (v[i+2]|32)=='t' && (v[i+3]|32)=='h') return 3;
    return 0;
}

static int parse_style_overflow_hidden(const char *st, int n) {
    int vs, ve;
    if (!style_prop(st, n, "overflow", 8, &vs, &ve) &&
        !style_prop(st, n, "overflow-y", 10, &vs, &ve)) return 0;
    const char *v = st + vs; int vl = ve - vs, i = 0;
    while (i < vl && v[i] == ' ') i++;
    if (i + 6 <= vl && (v[i]|32)=='h' && (v[i+1]|32)=='i' && (v[i+2]|32)=='d'
        && (v[i+3]|32)=='d' && (v[i+4]|32)=='e' && (v[i+5]|32)=='n') return 1;
    if (i + 4 <= vl && (v[i]|32)=='c' && (v[i+1]|32)=='l' && (v[i+2]|32)=='i'
        && (v[i+3]|32)=='p') return 1;
    return 0;
}

static int parse_style_maxheight_px(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "max-height", 10, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs, i = 0, num = 0, digits = 0;
    while (i < vl && v[i] == ' ') i++;
    while (i < vl && v[i] >= '0' && v[i] <= '9') { num = num*10 + (v[i]-'0'); i++; digits++; }
    if (!digits) return 0;
    if (i < vl && v[i] == '%') return 0;
    num = css_unit_px(num, v + i, vl - i);
    return num > 4000 ? 4000 : num;
}

static int parse_style_auto_margins(const char *s, int n) {
    int vs, ve, bits = 0;
    if (style_prop(s, n, "margin-left", 11, &vs, &ve)) {
        if (ve - vs >= 4 && (s[vs]|32)=='a') bits |= 1;
    }
    if (style_prop(s, n, "margin-right", 12, &vs, &ve)) {
        if (ve - vs >= 4 && (s[vs]|32)=='a') bits |= 2;
    }
    if (!bits && style_prop(s, n, "margin", 6, &vs, &ve)) {
        const char *v = s + vs; int vl = ve - vs, i = 0;
        while (i < vl) {
            while (i < vl && v[i] == ' ') i++;
            int st2 = i;
            while (i < vl && v[i] != ' ') i++;
            if (i - st2 == 4 && (v[st2]|32)=='a' && (v[st2+1]|32)=='u'
                             && (v[st2+2]|32)=='t' && (v[st2+3]|32)=='o') { bits |= 3; break; }
        }
    }
    return bits;
}

static void box_solve_column(const tok_t *tk, int *cl, int *cr, int *pbl, int *pbr) {
    int avail = *cr - *cl;
    if (pbl) *pbl = *cl;
    if (pbr) *pbr = *cr;
    if (avail <= 0) return;

    int spec_w = (int)tk->len;
    int maxw   = (int)(tk->off & 0xFFFF);
    int autob  = (int)tk->style & 3;
    int padl   = (int)(tk->link & 0xFF);
    int padr   = (int)((tk->link >> 8) & 0xFF);

    lay_box lb;
    for (unsigned i = 0; i < sizeof lb; i++) ((unsigned char *)&lb)[i] = 0;
    lb.display = LAY_BLOCK;
    lb.height = LAY_AUTO;
    lb.first_child = lb.next_sibling = -1;

    if (spec_w > 0 && (tk->style & 4)) {
        spec_w -= padl + padr;
        if (spec_w < 0) spec_w = 0;
    }
    lb.width = spec_w > 0 ? spec_w : LAY_AUTO;
    if (maxw > 0) {
        int base = (lb.width == LAY_AUTO) ? avail : lb.width;
        if (base > maxw) lb.width = maxw;
    }
    if (!autob && maxw > 0 && spec_w == 0) autob = 3;

    lb.margin.left  = (autob & 1) ? LAY_AUTO : 0;
    lb.margin.right = (autob & 2) ? LAY_AUTO : 0;

    lb.padding.left  = padl;
    lb.padding.right = padr;

    int ml, mr, w;
    lay_solve_width(&lb, avail, &ml, &mr, &w);
    (void)mr;
    int left = *cl + ml;
    if (pbl) *pbl = left;
    if (pbr) *pbr = left + padl + w + padr;
    *cl = left + padl;
    *cr = *cl + w;
}
static int parse_style_listtype(const char *s, int n) {
    int vs, ve;
    if (!style_prop(s, n, "list-style-type", 15, &vs, &ve) &&
        !style_prop(s, n, "list-style", 10, &vs, &ve)) return 0;
    const char *v = s + vs; int vl = ve - vs;
    for (int i = 0; i < vl; ) {
        while (i < vl && (v[i]==' '||v[i]=='\t')) i++;
        int w = i; while (i < vl && v[i]!=' ' && v[i]!='\t') i++;
        int wl = i - w; const char *p = v + w;
        if      (attr_eq(p, wl, "none"))    return 'N';
        else if (attr_eq(p, wl, "disc"))    return '-';
        else if (attr_eq(p, wl, "circle"))  return '*';
        else if (attr_eq(p, wl, "square"))  return '+';
        else if (attr_eq(p, wl, "decimal")) return '1';
    }
    return 0;
}

static int is_void_tag(const char *t) {
    return tageq(t,"input")||tageq(t,"img")||tageq(t,"br")||tageq(t,"hr")||tageq(t,"meta")||
           tageq(t,"link")||tageq(t,"area")||tageq(t,"col")||tageq(t,"base")||tageq(t,"wbr")||
           tageq(t,"embed")||tageq(t,"source");
}
static int is_block_tag(const char *t) {
    return tageq(t,"div")||tageq(t,"p")||tageq(t,"section")||tageq(t,"article")||
           tageq(t,"header")||tageq(t,"footer")||tageq(t,"nav")||tageq(t,"main")||
           tageq(t,"aside")||tageq(t,"blockquote")||tageq(t,"ul")||tageq(t,"ol")||
           tageq(t,"li")||tageq(t,"dl")||tageq(t,"dd")||tageq(t,"dt")||tageq(t,"table")||
           tageq(t,"tr")||tageq(t,"td")||tageq(t,"th")||tageq(t,"figure")||tageq(t,"form")||
           tageq(t,"fieldset")||tageq(t,"pre")||tageq(t,"address")||tageq(t,"details")||
           tageq(t,"summary")||tageq(t,"figcaption")||
           (t[0]=='h' && t[1]>='1' && t[1]<='6' && t[2]==0);
}
static void capture_css(browser_t *b, const char *s, int n);
static int  css_match(browser_t *b, const char *tag, const char *attrs, int attrlen,
                      uint32_t *color, int *textstyle, int *underline, int *transform, uint32_t *bg,
                      int *align, int *size, int *hidden, int *margin, int *indent, uint32_t *border, int *flex,
                      int *lineheight, int *ws, int *cwidth, int *cmauto,
                      int *cpl, int *cpr, int *cpt, int *cpb, int *cheight);
static int  css_match_list(browser_t *b, const char *tag, const char *attrs, int attrlen);

static int img_src_attr(const char *attrs, int attrlen,
                        const char **v, int *vl) {
    if (find_attr(attrs, attrlen, "src", v, vl) && *vl > 0) return 1;
    { const char *sv; int sl;
      if (find_attr(attrs, attrlen, "srcset", &sv, &sl) && sl > 0) {
          int s = 0; while (s < sl && (sv[s]==' '||sv[s]=='\t'||sv[s]=='\n'||sv[s]=='\r')) s++;
          int e = s;
          while (e < sl && sv[e]!=' ' && sv[e]!='\t' && sv[e]!=',' &&
                 sv[e]!='\n' && sv[e]!='\r') e++;
          if (e > s) { *v = sv + s; *vl = e - s; return 1; }
      } }
    { static const char * const lazy[] = { "data-src", "data-original", "data-lazy-src", 0 };
      for (int i = 0; lazy[i]; i++) {
          if (find_attr(attrs, attrlen, lazy[i], v, vl) && *vl > 0) return 1;
      } }
    return 0;
}

static void handle_tag(browser_t *b, const char *tag, int closing,
                       const char *attrs, int attrlen,
                       int *style, int *linkdepth, int *curlink) {
    b->pending_vmargin = 0;
    if (b->oc_depth > 0 && tageq(tag, b->oc_tag)) {
        if (closing) { if (--b->oc_depth == 0) { *curlink = b->oc_link; if (*style == STY_LINK) *style = b->oc_style; } }
        else b->oc_depth++;
    }
    if (closing) {
        if (b->sc_sp > 0 && tageq(tag, b->sc[b->sc_sp-1].tag)) {
            if (--b->sc[b->sc_sp-1].depth == 0) {
                int sp = --b->sc_sp;
                b->curcolor = b->sc[sp].savecolor;
                b->curbg = b->sc[sp].savebg;
                b->curul = b->sc[sp].saveul;
                b->curtransform = b->sc[sp].savetransform;
                b->curalign = b->sc[sp].savealign;
                b->curscale = b->sc[sp].savescale;
                b->curlh_css = b->sc[sp].savelh;
                b->curindent = b->sc[sp].saveindent;
                b->curprews = b->sc[sp].saveprews;
                if (b->sc[sp].hidden && b->n_hidden > 0) b->n_hidden--;
                if (b->sc[sp].setstyle >= 0 && *style == b->sc[sp].setstyle) *style = b->sc[sp].savestyle;
                if (b->sc[sp].hasborder && b->ntok < TOK_MAX) b->toks[b->ntok++] = (tok_t){ (uint32_t)(b->sc[sp].padb & 0xFF), 0, NO_LINK, STY_NORMAL, TK_BORDER_CLOSE };
                if (b->sc[sp].hasflex && b->ntok < TOK_MAX) b->toks[b->ntok++] = (tok_t){ 0, 0, NO_LINK, STY_NORMAL, TK_FLEX_CLOSE };
                if (b->sc[sp].hasmaxw && b->ntok < TOK_MAX)
                    b->toks[b->ntok++] = (tok_t){ (uint32_t)(b->sc[sp].padb & 0xFF)
                                                    | (b->sc[sp].bordbox ? 0x100u : 0u)
                                                    | ((uint32_t)(b->sc[sp].boxmaxh & 0xFFF) << 12)
                                                    | (b->sc[sp].ovhidden ? (1u << 24) : 0u),
                                                  b->sc[sp].boxh, b->sc[sp].boxminh, STY_NORMAL, TK_MAXW_CLOSE };
                if (b->sc[sp].hasbg && b->ntok < TOK_MAX) b->toks[b->ntok++] = (tok_t){ 0, 0, NO_LINK, STY_NORMAL, TK_BG_CLOSE };
                if (b->sc[sp].margb > b->pending_vmargin)
                    b->pending_vmargin = b->sc[sp].margb;
            }
        }
    } else if (!is_void_tag(tag)) {
        uint32_t c = 0; int ts = -1, ul = 0, tr = 0; uint32_t bg = 0; int al = 0, fs = 0, hide = 0, mv = 0, ml = 0; uint32_t bd = 0; int flex = 0, fgap = 0, fjust = 0, mw = 0; int lh_css = 0; int prews = 0; int bwpx = 0, bmauto = 0, bpadl = 0, bpadr = 0, bpadt = 0, bpadb = 0, bmargb = 0, bbordbox = 0, bhpx = 0, bminh = 0, bmaxh = 0, bovh = 0, bclear = 0;
        int csw = 0, csma = 0, cspl = 0, cspr = 0, cspt = 0, cspb = 0, csh = 0;
        if (b->n_css > 0) css_match(b, tag, attrs, attrlen, &c, &ts, &ul, &tr, &bg, &al, &fs, &hide, &mv, &ml, &bd, &flex, &lh_css, &prews, &csw, &csma, &cspl, &cspr, &cspt, &cspb, &csh);
        bwpx = csw; bmauto = csma;
        bpadl = cspl; bpadr = cspr; bpadt = cspt; bpadb = cspb; bhpx = csh;
        if (mv) b->pending_vmargin = (uint16_t)mv;
        const char *st; int stl;
        if (find_attr(attrs, attrlen, "style", &st, &stl)) {
            uint32_t ic = parse_style_color(st, stl);  if (ic) c = ic;
            int its = parse_style_textstyle(st, stl);  if (its >= 0) ts = its;
            { int iv = parse_style_underline(st, stl); if (iv) ul = iv; }
            int itr = parse_style_transform(st, stl);  if (itr) tr = itr;
            uint32_t ibg = parse_style_bg(st, stl);    if (ibg) bg = ibg;
            uint32_t ibd = parse_style_border(st, stl); if (ibd) bd = ibd;
            if (parse_style_flex(st, stl)) flex = 1;
            fgap = parse_style_gap(st, stl);
            fjust = parse_style_justify(st, stl);
            mw = parse_style_maxwidth(st, stl);
            { int iw = parse_style_width_px(st, stl);      if (iw) bwpx = iw; }
            { int ima = parse_style_auto_margins(st, stl); if (ima) bmauto = ima; }
            { int ipl = 0, ipr = 0; parse_style_padding_lr(st, stl, &ipl, &ipr);
              if (ipl) bpadl = ipl; if (ipr) bpadr = ipr; }
            { int ipt = 0, ipb = 0; parse_style_padding_tb(st, stl, &ipt, &ipb);
              if (ipt) bpadt = ipt; if (ipb) bpadb = ipb; }
            bmargb   = parse_style_margin_bottom(st, stl);
            bbordbox = parse_style_border_box(st, stl);
            { int ih = parse_style_height_px(st, stl); if (ih) bhpx = ih; }
            bminh    = parse_style_minheight_px(st, stl);
            bmaxh    = parse_style_maxheight_px(st, stl);
            bovh     = parse_style_overflow_hidden(st, stl);
            bclear   = parse_style_clear(st, stl);

            int ial = parse_style_align(st, stl);      if (ial) al = ial;
            int ifs = parse_style_fontsize(st, stl);   if (ifs) fs = ifs;
            if (parse_style_display(st, stl)) hide = 1;
            int imv = parse_style_vspace(st, stl); if (imv) b->pending_vmargin = (uint16_t)imv;
            int iml = parse_style_hspace(st, stl); if (iml) ml = iml;
            int ilh = parse_style_lineheight(st, stl); if (ilh) lh_css = ilh;
            { int iws = parse_style_whitespace(st, stl); if (iws) prews = iws; }
        }
        if (has_attr(attrs, attrlen, "hidden")) hide = 1;
        if (tageq(tag, "big")) { if (!fs) fs = 2; }
        if (tageq(tag, "font")) {
            const char *sv; int svl;
            if (find_attr(attrs, attrlen, "size", &sv, &svl) && svl > 0) {
                int neg = (sv[0]=='+'||sv[0]=='-'), d = (svl>neg) ? sv[neg]-'0' : 0;
                if (sv[0] != '-' && d >= 6) fs = 3; else if (sv[0] != '-' && d >= 4) fs = 2;
            }
        }
        if (tageq(tag, "center")) al = 1;
        { const char *av; int avl;
          if (find_attr(attrs, attrlen, "align", &av, &avl)) {
              if (attr_eq(av, avl, "center")) al = 1; else if (attr_eq(av, avl, "right")) al = 2; } }
        if (tageq(tag, "u") || tageq(tag, "ins")) ul = 1;
        int apply_ts = (ts >= 0 && *style == STY_NORMAL);
        if (c || apply_ts || ul || tr || bg || al || fs || hide || ml || bd || flex || mw || lh_css || prews
            || bwpx || bmauto || bpadl || bpadr || bpadt || bpadb || bhpx || bminh || bmaxh
            || bbordbox || bclear || bovh) {
            if (b->sc_sp < SC_MAX) {
                int sp = b->sc_sp;
                b->sc[sp].hidden = hide; if (hide) b->n_hidden++;
                b->sc[sp].savecolor = b->curcolor; if (c) b->curcolor = c;
                b->sc[sp].savebg = b->curbg; if (bg) b->curbg = is_block_tag(tag) ? (bg | 0x02000000u) : bg;
                b->sc[sp].saveul = b->curul; if (ul) b->curul = ul;
                b->sc[sp].savetransform = b->curtransform; if (tr) b->curtransform = tr;
                b->sc[sp].savealign = b->curalign; if (al) b->curalign = al;
                b->sc[sp].savescale = b->curscale; if (fs) b->curscale = fs;
                b->sc[sp].savelh = b->curlh_css; if (lh_css) b->curlh_css = lh_css;
                b->sc[sp].saveindent = b->curindent; if (ml) b->curindent += ml;
                b->sc[sp].saveprews = b->curprews;
                if (prews == 1) b->curprews = 1; else if (prews == 2) b->curprews = 0;
                b->sc[sp].savestyle = *style; b->sc[sp].setstyle = -1;
                if (apply_ts) { *style = ts; b->sc[sp].setstyle = ts; }
                int i = 0; while (tag[i] && i < 15) { b->sc[sp].tag[i] = tag[i]; i++; } b->sc[sp].tag[i] = 0;
                b->sc[sp].cls[0] = 0;
                { const char *cv; int cvl; if (find_attr(attrs, attrlen, "class", &cv, &cvl)) { int w = 0; for (int z = 0; z < cvl && w < 31; z++) b->sc[sp].cls[w++] = cv[z]; b->sc[sp].cls[w] = 0; } }
                b->sc[sp].depth = 1;
                int box_owner = (mw > 0 || bwpx > 0 || bmauto || bpadl > 0 || bpadr > 0
                                 || bpadt > 0 || bpadb > 0 || bbordbox || bhpx > 0
                                 || bminh > 0 || bmaxh > 0 || bclear > 0);
                b->sc[sp].hasborder = 0;
                if (bd && is_block_tag(tag) && b->ntok < TOK_MAX && b->n_hidden == 0) {
                    b->toks[b->ntok++] = (tok_t){ (uint32_t)(bd & 0xFFFFFFu) | (box_owner ? (1u << 24) : 0u),
                                                  (uint16_t)((bd >> 24) & 0xF), (uint16_t)b->curindent,
                                                  (uint8_t)((bd >> 28) & 0xF), TK_BORDER_OPEN };
                    b->sc[sp].hasborder = 1;
                    if (((bd >> 24) & 0xF) == 15) b->curindent += BORDER_PAD;
                }
                b->sc[sp].hasflex = 0;
                if (flex && is_block_tag(tag) && b->ntok < TOK_MAX && b->n_hidden == 0) {
                    b->toks[b->ntok++] = (tok_t){ (uint32_t)fgap, 0, NO_LINK, (uint8_t)fjust, TK_FLEX_OPEN };
                    b->sc[sp].hasflex = 1;
                }
                b->sc[sp].hasmaxw = 0; b->sc[sp].padb = 0;
                b->sc[sp].margb = (uint8_t)(bmargb > 255 ? 255 : bmargb);
                b->sc[sp].boxh    = (uint16_t)bhpx;
                b->sc[sp].boxminh = (uint16_t)bminh;
                b->sc[sp].boxmaxh = (uint16_t)bmaxh;
                b->sc[sp].ovhidden = (uint8_t)(bovh ? 1 : 0);
                b->sc[sp].bordbox = (uint8_t)(bbordbox ? 1 : 0);
                if (box_owner && is_block_tag(tag) && b->ntok < TOK_MAX && b->n_hidden == 0) {
                    uint16_t pk = (uint16_t)((bpadl & 0xFF) | ((bpadr & 0xFF) << 8));
                    uint32_t ow = ((uint32_t)mw & 0xFFFFu)
                                | ((uint32_t)(bpadt & 0xFF) << 16)
                                | ((uint32_t)(bpadb & 0xFF) << 24);
                    b->toks[b->ntok++] = (tok_t){ ow, (uint16_t)bwpx, pk,
                                                  (uint8_t)(bmauto | (bbordbox ? 4 : 0)
                                                            | ((bclear & 3) << 3)), TK_MAXW_OPEN };
                    b->sc[sp].hasmaxw = 1;
                    b->sc[sp].padb    = (uint8_t)(bpadb & 0xFF);
                }
                b->sc[sp].hasbg = 0;
                if (bg && is_block_tag(tag) && b->ntok < TOK_MAX && b->n_hidden == 0) {
                    uint32_t bgoff = (uint32_t)(bg & 0xFFFFFFu)
                                   | (b->sc[sp].hasmaxw ? (1u << 24) : 0u);
                    b->toks[b->ntok++] = (tok_t){ bgoff, 0, NO_LINK, 0, TK_BG_OPEN };
                    b->sc[sp].hasbg = 1;
                }
                b->sc_sp++;
            }
        } else if (b->sc_sp > 0 && tageq(tag, b->sc[b->sc_sp-1].tag)) {
            b->sc[b->sc_sp-1].depth++;
        }
    }
    if (!closing && b->oc_depth == 0 && !is_void_tag(tag)) {
        const char *oc; int ocl;
        int lk = NO_LINK;
        if (find_attr(attrs, attrlen, "onclick", &oc, &ocl)) {
            lk = add_onclick(b, oc, ocl);
        } else if (find_attr(attrs, attrlen, "data-jsh", &oc, &ocl)) {
            const char *idv; int idl;
            if (find_attr(attrs, attrlen, "id", &idv, &idl) && idl > 0) lk = add_event_link(b, idv, idl);
        } else if (tageq(tag, "button")) {
            const char *tp; int tpl;
            int suppress = find_attr(attrs, attrlen, "type", &tp, &tpl) && (attr_eq(tp, tpl, "button") || attr_eq(tp, tpl, "reset"));
            if (!suppress) lk = add_submit_link(b, b->form_action, (int)(attrs - b->raw));
        }
        if (lk != NO_LINK) {
            b->oc_link = *curlink; b->oc_style = *style;
            *curlink = lk; if (*style == STY_NORMAL) *style = STY_LINK;
            int i = 0; while (tag[i] && i < 15) { b->oc_tag[i] = tag[i]; i++; } b->oc_tag[i] = 0;
            b->oc_depth = 1;
        }
    }
    if (!closing && b->anc_n < 32) {
        const char *idv; int idl;
        if ((find_attr(attrs, attrlen, "id", &idv, &idl) ||
             (tageq(tag, "a") && find_attr(attrs, attrlen, "name", &idv, &idl)))
            && idl > 0 && idl < 32) {
            int k = 0; for (; k < idl; k++) b->anc_id[b->anc_n][k] = idv[k]; b->anc_id[b->anc_n][k] = 0;
            b->anc_tok[b->anc_n] = (uint16_t)(b->ntok < TOK_MAX ? b->ntok : TOK_MAX - 1);
            b->anc_n++;
        }
    }
    if (tageq(tag, "br")) { emit_break(b, TK_BREAK); return; }
    if (tag[0] == 'h' && tag[1] >= '1' && tag[1] <= '6' && tag[2] == 0) {
        if (!closing) { emit_break(b, TK_PARA); *style = (tag[1] <= '2') ? STY_H1 : STY_H2; }
        else          { *style = STY_NORMAL; emit_break(b, TK_PARA); }
        return;
    }
    if (tageq(tag, "a")) {
        if (!closing) {
            const char *v; int vl;
            *curlink = find_href(attrs, attrlen, &v, &vl) ? add_href(b, v, vl) : NO_LINK;
            if (*style == STY_NORMAL) *style = STY_LINK;
            (*linkdepth)++;
        } else {
            if (*linkdepth > 0) (*linkdepth)--;
            if (*linkdepth == 0) { if (*style == STY_LINK) *style = STY_NORMAL; *curlink = NO_LINK; }
        }
        return;
    }
    if (tageq(tag, "b") || tageq(tag, "strong")) {
        if (!closing) { if (*style == STY_NORMAL) *style = STY_BOLD; }
        else if (*style == STY_BOLD) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "i") || tageq(tag, "em") || tageq(tag, "cite") ||
        tageq(tag, "var") || tageq(tag, "dfn") || tageq(tag, "address")) {
        if (!closing) { if (*style == STY_NORMAL) *style = STY_EM; }
        else if (*style == STY_EM) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "code") || tageq(tag, "tt") || tageq(tag, "kbd") || tageq(tag, "samp")) {
        if (!closing) { if (*style == STY_NORMAL) *style = STY_CODE; }
        else if (*style == STY_CODE) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "s") || tageq(tag, "del") || tageq(tag, "strike")) {
        if (!closing) { if (*style == STY_NORMAL) *style = STY_STRIKE; }
        else if (*style == STY_STRIKE) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "mark")) {
        if (!closing) { if (*style == STY_NORMAL) *style = STY_MARK; }
        else if (*style == STY_MARK) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "sub") || tageq(tag, "sup")) {
        int st = tageq(tag, "sub") ? STY_SUB : STY_SUP;
        if (!closing) { if (*style == STY_NORMAL) *style = st; }
        else if (*style == st) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "font")) {
        if (!closing) {
            const char *v; int vl;
            if (find_attr(attrs, attrlen, "color", &v, &vl)) { uint32_t c = parse_color(v, vl); if (c) b->curcolor = c; }
        } else b->curcolor = 0;
        return;
    }
    if (tageq(tag, "hr")) { if (b->ntok < TOK_MAX && b->n_hidden == 0) b->toks[b->ntok++] = (tok_t){0,0,NO_LINK,STY_NORMAL,TK_HR}; return; }
    if (tageq(tag, "canvas")) {
        if (!closing && b->n_hidden == 0 && b->ntok + 2 < TOK_MAX) {
            int cw = attr_int(attrs, attrlen, "width"), ch = attr_int(attrs, attrlen, "height");
            if (cw <= 0) cw = 300; if (ch <= 0) ch = 150;
            if (cw > 800) cw = 800; if (ch > 600) ch = 600;
            int slot = canvas_new_slot(b, cw, ch);
            if (slot >= 0) {
                const char *idv; int idl;
                if (b->n_canv < IMG_SLOTS && find_attr(attrs, attrlen, "id", &idv, &idl) && idl > 0) {
                    int m = idl > 31 ? 31 : idl; for (int i = 0; i < m; i++) b->canv_id[b->n_canv][i] = idv[i];
                    b->canv_id[b->n_canv][m] = 0; b->canv_slot[b->n_canv] = slot; b->n_canv++;
                }
                emit_break(b, TK_BREAK);
                b->tokalign[b->ntok] = (uint8_t)b->curalign;
                b->toks[b->ntok++] = (tok_t){ (uint16_t)cw, (uint16_t)ch, (uint16_t)slot, STY_NORMAL, TK_IMG };
                emit_break(b, TK_BREAK);
            }
        }
        return;
    }
    if (tageq(tag, "input")) {
        if (!closing) {
            const char *v; int vl, idl;
            const char *idp;
            char idbuf[32]; idbuf[0] = 0;
            if (find_attr(attrs, attrlen, "id", &idp, &idl) && idl < 32) { int k=0; for(;k<idl;k++) idbuf[k]=idp[k]; idbuf[k]=0; }
            if (!idbuf[0] && find_attr(attrs, attrlen, "name", &idp, &idl) && idl > 0 && idl < 32) { int k=0; for(;k<idl;k++) idbuf[k]=idp[k]; idbuf[k]=0; }
            const char *tp; int tpl; int has_type = find_attr(attrs, attrlen, "type", &tp, &tpl);
            int is_submit = has_type && (attr_eq(tp, tpl, "submit") || attr_eq(tp, tpl, "image"));
            int is_hidden = has_type && attr_eq(tp, tpl, "hidden");
            int is_pw = has_type && attr_eq(tp, tpl, "password");
            int is_radio = has_type && attr_eq(tp, tpl, "radio");
            int is_check = is_radio || (has_type && attr_eq(tp, tpl, "checkbox"));
            if (is_check) {
                if (idbuf[0] && !in_get(b, idbuf) && has_attr(attrs, attrlen, "checked")) in_set(b, idbuf, "on");
                const char *cur = idbuf[0] ? in_get(b, idbuf) : 0;
                int checked = cur && streqs(cur, "on");
                if (idbuf[0] && find_attr(attrs, attrlen, "name", &v, &vl) && vl > 0) {
                    if (checked) { char nb[32]; int n=vl; if(n>31)n=31; for(int i=0;i<n;i++) nb[i]=v[i]; nb[n]=0; in_name_set(b, idbuf, nb); }
                    else in_name_set(b, idbuf, "");
                }
                char s[4]; s[0]= is_radio?'(':'['; s[1]= checked?(is_radio?'o':'x'):' '; s[2]= is_radio?')':']'; s[3]=0;
                if (idbuf[0]) { int lk = add_check_link(b, idbuf); if (lk != NO_LINK) emit_literal_link(b, s, lk); else emit_literal(b, s, STY_EM); }
                else emit_literal(b, s, STY_EM);
                return;
            }
            if (is_submit) {
                char s[64]; int p = 0; s[p++] = '[';
                if (find_attr(attrs, attrlen, "value", &v, &vl) && vl > 0) { for (int i=0;i<vl&&p<60;i++) s[p++]=v[i]; }
                else { const char *d = "Submit"; for (int i=0; d[i] && p<60; i++) s[p++]=d[i]; }
                s[p++] = ']'; s[p] = 0;
                int lk = add_submit_link(b, b->form_action, (int)(attrs - b->raw));
                if (lk != NO_LINK) emit_literal_link(b, s, lk); else emit_literal(b, s, STY_EM);
                return;
            }
            if (idbuf[0] && !in_get(b, idbuf) && find_attr(attrs, attrlen, "value", &v, &vl) && vl > 0) {
                char vb[IN_VLEN]; int n = vl; if (n > IN_VLEN-1) n = IN_VLEN-1; for (int i=0;i<n;i++) vb[i]=v[i]; vb[n]=0;
                in_set(b, idbuf, vb);
            }
            if (idbuf[0]) {
                const char *nm; int nml;
                if (find_attr(attrs, attrlen, "name", &nm, &nml) && nml > 0) {
                    char nb[32]; int n = nml; if (n > 31) n = 31; for (int i=0;i<n;i++) nb[i]=nm[i]; nb[n]=0;
                    in_name_set(b, idbuf, nb);
                }
            }
            if (is_hidden) return;
            const char *stored = idbuf[0] ? in_get(b, idbuf) : 0;
            int focused = idbuf[0] && streqs(b->focus_id, idbuf);
            char s[100]; int p = 0; s[p++] = '['; int cursored = 0;
            if (stored)                                                                 { int sl=(int)strlen(stored), fc=b->field_cur; if(fc<0)fc=0; if(fc>sl)fc=sl;
                                                                                          for (int i=0; i<sl && p<92; i++) { if(focused&&i==fc){s[p++]='|';cursored=1;} if(p<92) s[p++]= is_pw ? '*' : stored[i]; }
                                                                                          if (focused && !cursored && p<92) { s[p++]='|'; cursored=1; } }
            else if (find_attr(attrs, attrlen, "value", &v, &vl) && vl > 0)             { for (int i=0; i<vl && p<92; i++) s[p++]= is_pw ? '*' : v[i]; }
            else if (find_attr(attrs, attrlen, "placeholder", &v, &vl) && vl > 0)       { for (int i=0; i<vl && p<92; i++) s[p++]=v[i]; }
            else                                                                        { s[p++]='_'; s[p++]='_'; s[p++]='_'; s[p++]='_'; }
            if (focused && !cursored) s[p++] = '|';
            s[p++] = ']'; s[p] = 0;
            if (idbuf[0]) { int lk = add_input_link(b, idbuf);
                if (lk != NO_LINK) emit_literal_link(b, s, lk); else emit_literal(b, s, STY_EM); }
            else emit_literal(b, s, STY_EM);
        }
        return;
    }
    if (tageq(tag, "img")) {
        if (!closing) {
            { const char *st; int stl; int ih = has_attr(attrs, attrlen, "hidden");
              if (find_attr(attrs, attrlen, "style", &st, &stl) && parse_style_display(st, stl)) ih = 1;
              if (ih) return; }
            int imgflt = 0;
            { const char *st; int stl;
              if (find_attr(attrs, attrlen, "style", &st, &stl)) imgflt = parse_style_float(st, stl); }
            const char *v; int vl;
            char label[40]; int p = 0; label[p++] = '[';
            if (find_attr(attrs, attrlen, "alt", &v, &vl) && vl > 0)
                p += copy_decoded(label + p, 37 - p, v, vl);
            else { const char *im = "img"; while (*im && p < 37) label[p++] = *im++; }
            label[p++] = ']'; label[p] = 0;
            const char *src; int srcl;
            if (img_src_attr(attrs, attrlen, &src, &srcl) && srcl > 0) {
                int shown = 0;
                if (srcl > 5 && src[0]=='f'&&src[1]=='i'&&src[2]=='l'&&src[3]=='e'&&src[4]==':') {
                    char path[96]; int pn = 0;
                    for (int i = 5; i < srcl && pn < 95; i++) path[pn++] = src[i];
                    path[pn] = 0;
                    int slot = b->n_hidden ? -1 : decode_local_to_slot(b, path);
                    if (slot >= 0 && b->ntok + 2 < TOK_MAX) {
                        int aw = attr_int(attrs, attrlen, "width");
                        int ah = attr_int(attrs, attrlen, "height");
                        if (!imgflt) emit_break(b, TK_BREAK);
                        b->tokalign[b->ntok] = (uint8_t)b->curalign;
                        b->toks[b->ntok++] = (tok_t){ (uint16_t)aw, (uint16_t)ah, (uint16_t)slot, (uint8_t)imgflt, TK_IMG };
                        if (!imgflt) emit_break(b, TK_BREAK);
                        shown = 1;
                    }
                }
                if (!shown && srcl > 7 && src[0]=='d'&&src[1]=='a'&&src[2]=='t'&&src[3]=='a'&&src[4]==':') {
                    int comma = -1;
                    for (int i = 5; i < srcl; i++) if (src[i] == ',') { comma = i; break; }
                    int isb64 = 0;
                    for (int i = 5; comma >= 0 && i + 7 <= comma; i++)
                        if (src[i]==';'&&src[i+1]=='b'&&src[i+2]=='a'&&src[i+3]=='s'&&
                            src[i+4]=='e'&&src[i+5]=='6'&&src[i+6]=='4') { isb64 = 1; break; }
                    int enclen = comma >= 0 ? srcl - (comma + 1) : 0;
                    if (isb64 && !b->n_hidden && enclen > 0 && enclen <= DATA_URI_B64_MAX) {
                        int cap = enclen / 4 * 3 + 4;
                        uint8_t *bin = kmalloc((unsigned long)cap);
                        if (bin) {
                            int blen = b64_decode(src + comma + 1, enclen, bin, cap);
                            int slot = blen > 0 ? decode_bytes_to_slot(b, bin, blen) : -1;
                            kfree(bin);
                            if (slot >= 0 && b->ntok + 2 < TOK_MAX) {
                                int aw = attr_int(attrs, attrlen, "width");
                                int ah = attr_int(attrs, attrlen, "height");
                                if (!imgflt) emit_break(b, TK_BREAK);
                                b->tokalign[b->ntok] = (uint8_t)b->curalign;
                                b->toks[b->ntok++] = (tok_t){ (uint16_t)aw, (uint16_t)ah, (uint16_t)slot, (uint8_t)imgflt, TK_IMG };
                                if (!imgflt) emit_break(b, TK_BREAK);
                                shown = 1;
                            }
                        }
                    }
                }
                if (!shown && !b->loading) {
                    for (int k = 0; k < b->n_rimg && !shown; k++) {
                        if (!b->rimg_data[k]) continue;
                        int m = 1;
                        for (int i = 0; i < srcl; i++) { if (b->rimg_src[k][i] != src[i]) { m = 0; break; } }
                        if (!m || b->rimg_src[k][srcl] != 0) continue;
                        int slot = b->n_hidden ? -1 : decode_bytes_to_slot(b, b->rimg_data[k], b->rimg_len[k]);
                        if (slot >= 0 && b->ntok + 2 < TOK_MAX) {
                            int aw = attr_int(attrs, attrlen, "width");
                            int ah = attr_int(attrs, attrlen, "height");
                            if (!imgflt) emit_break(b, TK_BREAK);
                            b->tokalign[b->ntok] = (uint8_t)b->curalign;
                            b->toks[b->ntok++] = (tok_t){ (uint16_t)aw, (uint16_t)ah, (uint16_t)slot, (uint8_t)imgflt, TK_IMG };
                            if (!imgflt) emit_break(b, TK_BREAK);
                            shown = 1;
                        }
                    }
                }
                if (!shown) {
                    int link = add_href(b, src, srcl);
                    int start = b->textlen;
                    for (int i = 0; label[i] && b->textlen < TEXT_MAX - 1; i++) b->text[b->textlen++] = label[i];
                    emit_word(b, start, STY_LINK, link);
                }
            } else emit_literal(b, label, STY_EM);
        }
        return;
    }
    if (tageq(tag, "ul") || tageq(tag, "ol")) {
        if (!closing) {
            if (b->listdepth < 8) {
                b->listtype[b->listdepth] = tag[0];
                char fmt = '1'; const char *tv; int tvl;
                if (tag[0] == 'o' && find_attr(attrs, attrlen, "type", &tv, &tvl) && tvl >= 1
                    && (tv[0]=='a'||tv[0]=='A'||tv[0]=='i'||tv[0]=='I'||tv[0]=='1')) fmt = tv[0];
                b->listfmt[b->listdepth] = fmt;
                int st = (tag[0] == 'o') ? attr_int(attrs, attrlen, "start") : 0;
                b->listnum[b->listdepth] = st > 0 ? st - 1 : 0;
                int lm = (b->n_css > 0) ? css_match_list(b, tag, attrs, attrlen) : 0;
                const char *lsst; int lsstl;
                if (find_attr(attrs, attrlen, "style", &lsst, &lsstl)) { int il = parse_style_listtype(lsst, lsstl); if (il) lm = il; }
                b->listmark[b->listdepth] = (char)lm;
                b->listdepth++;
            }
        } else if (b->listdepth > 0) b->listdepth--;
        emit_break(b, TK_BREAK);
        return;
    }
    if (tageq(tag, "li")) {
        if (!closing) {
            emit_break(b, TK_BREAK);
            char marker[24]; int p = 0;
            int depth = b->listdepth > 0 ? b->listdepth : 1;
            for (int i = 0; i < depth && p < 18; i++) { marker[p++] = ' '; marker[p++] = ' '; }
            int lvl = b->listdepth - 1;
            int mark = (lvl >= 0) ? b->listmark[lvl] : 0;
            int numbered = (lvl >= 0 && b->listtype[lvl] == 'o' && mark != 'N'
                            && mark != '-' && mark != '*' && mark != '+')
                           || mark == '1';
            int liflex = 0;
            { const char *lst; int lstl;
              if (find_attr(attrs, attrlen, "style", &lst, &lstl) && parse_style_flex(lst, lstl))
                  liflex = 1;
              if (!liflex && b->n_css > 0) {
                  uint32_t c2 = 0, bg2 = 0, bd2 = 0;
                  int ts2 = -1, ul2 = 0, tr2 = 0, al2 = 0, fs2 = 0, hd2 = 0, mv2 = 0, ml2 = 0,
                      fx2 = 0, lh2 = 0, pw2 = 0, w2 = 0, ma2 = 0, pl2 = 0, pr2 = 0, pt2 = 0,
                      pb2 = 0, h2 = 0;
                  css_match(b, tag, attrs, attrlen, &c2, &ts2, &ul2, &tr2, &bg2, &al2, &fs2,
                            &hd2, &mv2, &ml2, &bd2, &fx2, &lh2, &pw2, &w2, &ma2,
                            &pl2, &pr2, &pt2, &pb2, &h2);
                  liflex = fx2;
              } }
            if (mark == 'N' || liflex) {
            } else if (numbered) {
                int n = ++b->listnum[lvl];
                char num[16]; fmt_li_num(n, b->listfmt[lvl], num, sizeof(num));
                for (int k = 0; num[k] && p < 22; k++) marker[p++] = num[k];
                if (p < 23) marker[p++] = '.';
            } else if (p < 23) {
                char bullet;
                if (mark == '-' || mark == '*' || mark == '+') bullet = (char)mark;
                else bullet = (depth <= 1) ? '-' : (depth == 2) ? '*' : '+';
                marker[p++] = bullet;
            }
            marker[p] = 0;
            emit_literal(b, marker, STY_NORMAL);
        }
        return;
    }
    if (tageq(tag, "dd")) { if (!closing) { emit_break(b, TK_BREAK); emit_literal(b, "  ", STY_NORMAL); } return; }
    if (tageq(tag, "tr")) { if (!closing) { emit_break(b, TK_BREAK); b->tdcount = 0; } return; }
    if (tageq(tag, "td") || tageq(tag, "th")) {
        if (!closing) {
            if (b->tdcount++ > 0) emit_literal(b, "|", STY_NORMAL);
            if (tag[0] == 't' && tag[1] == 'h' && *style == STY_NORMAL) *style = STY_BOLD;
        } else if (tag[0] == 't' && tag[1] == 'h' && *style == STY_BOLD) *style = STY_NORMAL;
        return;
    }
    if (tageq(tag, "form")) {
        if (!closing) {
            const char *v; int vl; b->form_action[0] = 0;
            if (find_attr(attrs, attrlen, "action", &v, &vl) && vl > 0) {
                int n = vl; if (n > URL_MAX - 1) n = URL_MAX - 1;
                for (int i = 0; i < n; i++) b->form_action[i] = v[i];
                b->form_action[n] = 0;
            }
        } else b->form_action[0] = 0;
        emit_break(b, TK_BREAK);
        return;
    }
    if (tageq(tag, "p") || tageq(tag, "dt")) { emit_break(b, TK_PARA); return; }
    if (tageq(tag, "table")) { emit_break(b, TK_PARA); b->tdcount = 0; return; }
    if (tageq(tag, "blockquote")) {
        emit_break(b, TK_PARA);
        if (!closing) {
            if (b->curindent < 200) b->curindent += 24;
            if (b->ntok < TOK_MAX && b->n_hidden == 0)
                b->toks[b->ntok++] = (tok_t){ 0xC8CED8u, 8, (uint16_t)(b->curindent > 12 ? b->curindent - 12 : 0), 3, TK_BORDER_OPEN };
        } else {
            if (b->ntok < TOK_MAX && b->n_hidden == 0)
                b->toks[b->ntok++] = (tok_t){ 0, 0, NO_LINK, STY_NORMAL, TK_BORDER_CLOSE };
            b->curindent -= 24; if (b->curindent < 0) b->curindent = 0;
        }
        return;
    }
    if (tageq(tag, "div") || tageq(tag, "section") ||
        tageq(tag, "article") || tageq(tag, "header") || tageq(tag, "footer") ||
        tageq(tag, "nav") || tageq(tag, "pre") || tageq(tag, "dl") ||
        tageq(tag, "main"))
        emit_break(b, TK_BREAK);
}

static void capture_script(browser_t *b, const char *s, int len) {
    if (!b->scripts) return;
    if (b->scriptlen > 0 && b->scriptlen < SCRIPT_MAX - 2) { b->scripts[b->scriptlen++] = '\n'; b->scripts[b->scriptlen++] = ';'; }
    for (int k = 0; k < len && b->scriptlen < SCRIPT_MAX - 1; k++) b->scripts[b->scriptlen++] = s[k];
    b->scripts[b->scriptlen] = 0;
}

#define TBL_COLS     16
#define TBL_CELL_MAX 64
static int tbl_classify(const char *p, const char *e, const char **after) {
    const char *q = p + 1; int cl = 0;
    if (q < e && *q == '/') { cl = 1; q++; }
    char nm[8]; int nl = 0;
    while (q < e && nl < 7) { int ch = lc((unsigned char)*q); if (ch < 'a' || ch > 'z') break; nm[nl++] = (char)ch; q++; }
    const char *r = q; while (r < e && *r != '>') r++;
    *after = (r < e) ? r + 1 : e;
    if (nl == 2 && nm[0]=='t' && nm[1]=='r') return cl ? 3 : 1;
    if (nl == 2 && nm[0]=='t' && nm[1]=='d') return cl ? 5 : 2;
    if (nl == 2 && nm[0]=='t' && nm[1]=='h') return cl ? 5 : 6;
    if (nl == 5 && nm[0]=='t'&&nm[1]=='a'&&nm[2]=='b'&&nm[3]=='l'&&nm[4]=='e') return cl ? 4 : 0;
    return 0;
}
static int cell_extract(const char *s, const char *e, char *out, int cap) {
    int n = 0, sp = 0;
    const char *p = s;
    while (p < e && n < cap - 1) {
        if (*p == '<') {
            const char *q = p + 1; const char *rn = 0; int rl = 0;
            if (q + 6 <= e && lc(q[0])=='s'&&lc(q[1])=='c'&&lc(q[2])=='r'&&lc(q[3])=='i'&&lc(q[4])=='p'&&lc(q[5])=='t') { rn = "script"; rl = 6; }
            else if (q + 5 <= e && lc(q[0])=='s'&&lc(q[1])=='t'&&lc(q[2])=='y'&&lc(q[3])=='l'&&lc(q[4])=='e') { rn = "style"; rl = 5; }
            while (p < e && *p != '>') p++; if (p < e) p++;
            if (rn) {
                while (p < e) {
                    if (*p == '<' && p + 1 < e && p[1] == '/') {
                        int ok = 1; for (int z = 0; z < rl; z++) if (p + 2 + z >= e || lc(p[2+z]) != rn[z]) { ok = 0; break; }
                        if (ok) { while (p < e && *p != '>') p++; if (p < e) p++; break; }
                    }
                    p++;
                }
            }
            continue;
        }
        char c;
        if (*p == '&') { char d; int adv = decode_entity(p, (int)(e - p), &d); if (adv) { c = d; p += adv; } else { c = *p; p++; } }
        else if ((unsigned char)*p >= 0x80) { unsigned cp; int adv = decode_utf8(p, (int)(e - p), &cp); c = uni_to_ascii(cp); p += (adv > 0 ? adv : 1); }
        else { c = *p; p++; }
        if (c==' '||c=='\t'||c=='\n'||c=='\r') { sp = 1; continue; }
        if (sp && n > 0 && n < cap - 1) out[n++] = ' ';
        sp = 0;
        if (n < cap - 1) out[n++] = c;
    }
    out[n] = 0;
    return n;
}
static int table_has_field(const char *s, const char *e) {
    int depth = 1;
    for (const char *p = s; p < e && depth > 0; p++) {
        if (*p != '<') continue;
        if (p+1 < e && p[1] == '/') { if (p+7 <= e && lc(p[2])=='t'&&lc(p[3])=='a'&&lc(p[4])=='b'&&lc(p[5])=='l'&&lc(p[6])=='e') depth--; continue; }
        if (p+6 <= e && lc(p[1])=='t'&&lc(p[2])=='a'&&lc(p[3])=='b'&&lc(p[4])=='l'&&lc(p[5])=='e') { depth++; continue; }
        if (p+6 <= e && lc(p[1])=='i'&&lc(p[2])=='n'&&lc(p[3])=='p'&&lc(p[4])=='u'&&lc(p[5])=='t') return 1;
        if (p+7 <= e && lc(p[1])=='b'&&lc(p[2])=='u'&&lc(p[3])=='t'&&lc(p[4])=='t'&&lc(p[5])=='o'&&lc(p[6])=='n') return 1;
        if (p+7 <= e && lc(p[1])=='s'&&lc(p[2])=='e'&&lc(p[3])=='l'&&lc(p[4])=='e'&&lc(p[5])=='c'&&lc(p[6])=='t') return 1;
        if (p+9 <= e && lc(p[1])=='t'&&lc(p[2])=='e'&&lc(p[3])=='x'&&lc(p[4])=='t'&&lc(p[5])=='a'&&lc(p[6])=='r'&&lc(p[7])=='e'&&lc(p[8])=='a') return 1;
    }
    return 0;
}
static int cell_colspan(const char *tag, const char *tagend) {
    const char *attrs = tag + 3; int attrlen = (int)(tagend - attrs);
    if (attrlen <= 0) return 1;
    const char *v; int vl;
    if (!find_attr(attrs, attrlen, "colspan", &v, &vl)) return 1;
    int n = 0; for (int i = 0; i < vl && v[i] >= '0' && v[i] <= '9'; i++) n = n*10 + (v[i]-'0');
    if (n < 1) n = 1; if (n > TBL_COLS) n = TBL_COLS;
    return n;
}
static int render_table(browser_t *b, const char *s, int len) {
    if (len <= 0) return 0;
    const char *e = s + len, *tend = e;
    int col_w[TBL_COLS]; for (int i = 0; i < TBL_COLS; i++) col_w[i] = 0;
    char out[TBL_CELL_MAX];

    { const char *p = s; int col = 0, guard = 0, depth = 1;
      while (p < e && guard++ < 200000) {
        if (*p != '<') { p++; continue; }
        if (p+6 <= e && lc(p[1])=='t'&&lc(p[2])=='a'&&lc(p[3])=='b'&&lc(p[4])=='l'&&lc(p[5])=='e') { depth++; p += 6; continue; }
        const char *after; int k = tbl_classify(p, e, &after);
        if (k == 4) { if (--depth == 0) { tend = after; break; } p = after; continue; }
        if (k == 1) { col = 0; p = after; continue; }
        if (k == 2 || k == 6) {
            const char *cs = after, *cend = cs;
            while (cend < e) { if (*cend == '<') { const char *aa; if (tbl_classify(cend, e, &aa)) break; } cend++; }
            int n = cell_extract(cs, cend, out, TBL_CELL_MAX);
            int span = cell_colspan(p, after - 1);
            if (span == 1) { if (col < TBL_COLS && n > col_w[col]) col_w[col] = n; }
            col += span; p = cend; continue;
        }
        p = after;
      }
    }
    emit_break(b, TK_PARA);
    { const char *p = s; int col = 0, guard = 0, depth = 1;
      while (p < e && guard++ < 200000) {
        if (*p != '<') { p++; continue; }
        if (p+6 <= e && lc(p[1])=='t'&&lc(p[2])=='a'&&lc(p[3])=='b'&&lc(p[4])=='l'&&lc(p[5])=='e') { depth++; p += 6; continue; }
        const char *after; int k = tbl_classify(p, e, &after);
        if (k == 4) { if (--depth == 0) break; p = after; continue; }
        if (k == 1) { emit_break(b, TK_BREAK); col = 0; p = after; continue; }
        if (k == 2 || k == 6) {
            const char *cs = after, *cend = cs;
            while (cend < e) { if (*cend == '<') { const char *aa; if (tbl_classify(cend, e, &aa)) break; } cend++; }
            int n = cell_extract(cs, cend, out, TBL_CELL_MAX);
            int span = cell_colspan(p, after - 1);
            int w = 0; for (int c = col; c < col + span && c < TBL_COLS; c++) w += col_w[c];
            if (w == 0) w = n;
            char padded[TBL_CELL_MAX + 2]; int m = 0;
            for (int i = 0; i < n && m < TBL_CELL_MAX; i++) padded[m++] = out[i];
            while (m < w && m < TBL_CELL_MAX) padded[m++] = ' ';
            padded[m] = 0;
            emit_literal(b, padded, (k == 6) ? STY_BOLD : STY_NORMAL);
            col += span; p = cend; continue;
        }
        p = after;
      }
    }
    emit_break(b, TK_PARA);
    return (tend < e) ? (int)(tend - s) : len;
}

static int is_textarea(browser_t *b, const char *id) {
    for (int i = 0; i < b->ta_n; i++) if (streqs(b->ta_ids[i], id)) return 1;
    return 0;
}
static void emit_textarea(browser_t *b, const char *id) {
    const char *val = in_get(b, id);
    int focused = streqs(b->focus_id, id);
    int vlen = val ? (int)strlen(val) : 0;
    int fc = b->field_cur; if (fc < 0) fc = 0; if (fc > vlen) fc = vlen;
    int lk = add_input_link(b, id);
    emit_break(b, TK_PARA);
    if (vlen == 0) {
        emit_literal_link(b, focused ? "[|         ]" : "[ ......... ]", lk);
        emit_break(b, TK_PARA);
        return;
    }
    int ls = 0;
    for (;;) {
        int le = ls; while (le < vlen && val[le] != '\n') le++;
        char s[128]; int p = 0;
        for (int k = ls; k <= le && p < 124; k++) {
            if (focused && k == fc) s[p++] = '|';
            if (k < le) s[p++] = val[k];
        }
        s[p] = 0;
        emit_literal_link(b, s, lk);
        if (le >= vlen) break;
        ls = le + 1;
        emit_break(b, TK_BREAK);
    }
    emit_break(b, TK_PARA);
}

static void parse_select(const char *html, int len, char vals[][32], char labs[][48], int max, int *nopt, int *defsel) {
    int n = 0; *defsel = -1;
    for (int i = 0; i + 7 <= len && n < max; ) {
        if (!(html[i]=='<' && lc(html[i+1])=='o' && lc(html[i+2])=='p' && lc(html[i+3])=='t' &&
              lc(html[i+4])=='i' && lc(html[i+5])=='o' && lc(html[i+6])=='n')) { i++; continue; }
        int as = i + 7, j = as; char q = 0;
        while (j < len) { char c = html[j]; if (q) { if (c==q) q=0; } else if (c=='"'||c=='\'') q=c; else if (c=='>') break; j++; }
        const char *vp; int vl; char vbuf[32]; vbuf[0]=0;
        if (find_attr(html+as, j-as, "value", &vp, &vl)) { int m=vl>31?31:vl; for(int k=0;k<m;k++) vbuf[k]=vp[k]; vbuf[m]=0; }
        int sel = has_attr(html+as, j-as, "selected");
        int ls = (j<len) ? j+1 : len, le = ls; while (le < len && html[le] != '<') le++;
        while (ls < le && (html[ls]==' '||html[ls]=='\n'||html[ls]=='\t')) ls++;
        while (le > ls && (html[le-1]==' '||html[le-1]=='\n'||html[le-1]=='\t')) le--;
        int lm = le-ls; if (lm>47) lm=47; if (lm<0) lm=0;
        for (int k=0;k<lm;k++){ labs[n][k]=html[ls+k]; } labs[n][lm]=0;
        if (vbuf[0]) { int k=0; while(vbuf[k]){vals[n][k]=vbuf[k];k++;} vals[n][k]=0; }
        else { int k=0; while(labs[n][k] && k<31){vals[n][k]=labs[n][k];k++;} vals[n][k]=0; }
        if (sel) *defsel = n;
        n++; i = le;
    }
    *nopt = n;
}

static void parse_html(browser_t *b, const char *body, int len) {
    drop_image(b);
    drop_image_slots(b);
    b->textlen = b->ntok = b->hreflen = b->nlink = 0;
    b->scriptlen = 0;
    b->ta_n = 0;
    b->sel_n = 0;
    b->oc_depth = 0;
    b->sc_sp = 0;
    b->n_hidden = 0;
    b->n_css = 0;
    b->form_action[0] = 0;
    b->anc_n = 0;
    b->sel = NO_LINK;
    b->tsel0 = b->tsel1 = -1;
    b->find_tok = -1;
    b->curcolor = 0;
    b->curbg = 0;
    b->curalign = 0;
    b->curscale = 0;
    b->curlh_css = 0;
    b->curindent = 0;
    b->curprews = 0;
    b->curul = 0;
    b->curtransform = 0;
    b->viewsource = 0;
    b->listdepth = 0;
    b->tdcount = 0;
    memset(b->linky, 0xFF, sizeof(b->linky));
    b->title[0] = 0;
    int titlelen = 0, titlesp = 0;
    int style = STY_NORMAL, linkdepth = 0, curlink = NO_LINK;
    int inscript = 0, instyle = 0, intitle = 0, inhead = 0, inpre = 0, insvg = 0, wstart = -1;
    int sc_start = -1;
    int st_start = -1;
    int intextarea = 0, ta_start = -1; char ta_id[32] = {0}, ta_name[32] = {0};
    int inselect = 0, sel_start = -1; char sel_id[32] = {0}, sel_name[32] = {0};
    int det_n = 0, det_depth = 0, det_hide = 0, in_summary = 0, det_cur = 0;
    int sum_link = NO_LINK, sum_style = STY_NORMAL;

    int rlo = 0, rhi = len, ron = 0;
    if (b->reader) { int a, z; if (reader_main_region(body, len, &a, &z)) { rlo = a; rhi = z; ron = 1; } }

    for (int i = 0; i < len; i++) {
        char c = body[i];
        int rgate = ron && (i < rlo || i >= rhi);
        if (c == '<') {
            if (inscript || instyle || intextarea || inselect) {
                const char *ct = inscript ? "/script" : instyle ? "/style" : intextarea ? "/textarea" : "/select";
                int ctlen = 0; while (ct[ctlen]) ctlen++;
                int match = (i+1 < len && body[i+1] == '/');
                if (match) for (int z = 0; z < ctlen; z++) { if (i+1+z >= len || lc(body[i+1+z]) != ct[z]) { match = 0; break; } }
                if (match) {
                    char e = (i+1+ctlen < len) ? body[i+1+ctlen] : '>';
                    if (!(e=='>' || e==' ' || e=='\t' || e=='\n' || e=='\r' || e=='/')) match = 0;
                }
                if (!match) continue;
            }
            if (wstart >= 0) { emit_word(b, wstart, style, curlink); wstart = -1; }
            if (i + 3 < len && body[i+1] == '!' && body[i+2] == '-' && body[i+3] == '-') {
                int k = i + 4;
                while (k + 2 < len && !(body[k]=='-' && body[k+1]=='-' && body[k+2]=='>')) k++;
                i = (k + 2 < len) ? k + 2 : len;
                continue;
            }
            int j = i + 1, closing = 0;
            if (j < len && body[j] == '/') { closing = 1; j++; }
            char tag[12]; int tl = 0;
            while (j < len && tl < 11) {
                char tc = body[j];
                if (tc=='>'||tc==' '||tc=='/'||tc=='\t'||tc=='\n') break;
                tag[tl++] = (char)lc(tc); j++;
            }
            tag[tl] = 0;
            int astart = j;
            { char q = 0;
              while (j < len) { char ac = body[j];
                  if (q) { if (ac == q) q = 0; }
                  else if (ac=='"' || ac=='\'') q = ac;
                  else if (ac=='>') break;
                  j++; } }

            if (tageq(tag, "script")) {
                if (!closing) { inscript = 1; sc_start = j + 1; }
                else { if (inscript && sc_start >= 0 && i > sc_start) capture_script(b, body + sc_start, i - sc_start);
                       inscript = 0; sc_start = -1; }
            }
            else if (tageq(tag, "style")) {
                if (!closing) { instyle = 1; st_start = j + 1; }
                else { if (instyle && st_start >= 0 && i > st_start) capture_css(b, body + st_start, i - st_start);
                       instyle = 0; st_start = -1; }
            }
            else if (tageq(tag, "textarea")) {
                if (!closing) {
                    intextarea = 1; ta_start = j + 1;
                    ta_id[0] = 0; ta_name[0] = 0;
                    const char *av; int al;
                    if (find_attr(body + astart, j - astart, "id",   &av, &al) && al > 0) { int n = al > 31 ? 31 : al; for (int k=0;k<n;k++){ ta_id[k]=av[k]; }   ta_id[n]=0; }
                    if (find_attr(body + astart, j - astart, "name", &av, &al) && al > 0) { int n = al > 31 ? 31 : al; for (int k=0;k<n;k++){ ta_name[k]=av[k]; } ta_name[n]=0; }
                    if (ta_id[0] && b->ta_n < 8) { int k=0; while (ta_id[k] && k<31) { b->ta_ids[b->ta_n][k]=ta_id[k]; k++; } b->ta_ids[b->ta_n][k]=0; b->ta_n++; }
                } else {
                    if (intextarea && ta_start >= 0 && ta_id[0]) {
                        if (!in_get(b, ta_id)) {
                            int ss = ta_start; if (ss < i && body[ss] == '\n') ss++;
                            char vb[IN_VLEN]; int n = i - ss; if (n > IN_VLEN-1) n = IN_VLEN-1; if (n < 0) n = 0;
                            for (int k = 0; k < n; k++){ vb[k] = body[ss + k]; } vb[n] = 0;
                            in_set(b, ta_id, vb);
                        }
                        if (ta_name[0]) in_name_set(b, ta_id, ta_name);
                        emit_textarea(b, ta_id);
                    }
                    intextarea = 0; ta_start = -1; ta_id[0] = 0;
                }
            }
            else if (tageq(tag, "select")) {
                if (!closing) {
                    inselect = 1; sel_start = j + 1;
                    sel_id[0] = 0; sel_name[0] = 0;
                    const char *av; int al;
                    if (find_attr(body + astart, j - astart, "id",   &av, &al) && al > 0) { int n = al > 31 ? 31 : al; for (int k=0;k<n;k++){ sel_id[k]=av[k]; }   sel_id[n]=0; }
                    if (find_attr(body + astart, j - astart, "name", &av, &al) && al > 0) { int n = al > 31 ? 31 : al; for (int k=0;k<n;k++){ sel_name[k]=av[k]; } sel_name[n]=0; }
                } else {
                    if (inselect && sel_start >= 0 && sel_id[0]) {
                        char vals[16][32], labs[16][48]; int nopt = 0, defsel = -1;
                        parse_select(body + sel_start, i - sel_start, vals, labs, 16, &nopt, &defsel);
                        if (nopt > 0) {
                            const char *cur = in_get(b, sel_id);
                            int selidx = -1;
                            if (cur) for (int k = 0; k < nopt; k++) if (streqs(vals[k], cur)) { selidx = k; break; }
                            if (selidx < 0) selidx = (defsel >= 0) ? defsel : 0;
                            if (!cur) in_set(b, sel_id, vals[selidx]);
                            if (sel_name[0]) in_name_set(b, sel_id, sel_name);
                            if (b->sel_n < 8) {
                                int k=0; while (sel_id[k] && k<31) { b->sel_ids[b->sel_n][k]=sel_id[k]; k++; } b->sel_ids[b->sel_n][k]=0;
                                int o=0; for (int v=0; v<nopt; v++) { if (v && o<511) b->sel_vals[b->sel_n][o++]='\n'; for (int c=0; vals[v][c] && o<511; c++) b->sel_vals[b->sel_n][o++]=vals[v][c]; }
                                b->sel_vals[b->sel_n][o]=0; b->sel_n++;
                            }
                            char disp[56]; int p=0; disp[p++]='['; disp[p++]=' ';
                            for (int c=0; labs[selidx][c] && p<50; c++) disp[p++]=labs[selidx][c];
                            disp[p++]=' '; disp[p++]='v'; disp[p++]=']'; disp[p]=0;
                            int lk = add_select_link(b, sel_id);
                            if (lk != NO_LINK) emit_literal_link(b, disp, lk); else emit_literal(b, disp, STY_EM);
                        }
                    }
                    inselect = 0; sel_start = -1; sel_id[0] = 0;
                }
            }
            else if (tageq(tag, "svg")) insvg = !closing;
            else if (tageq(tag, "title") && !insvg) intitle = !closing;
            else if (tageq(tag, "head")) inhead = !closing;
            else if (tageq(tag, "body")) inhead = intitle = 0;
            else if (tageq(tag, "pre") && !rgate) {
                inpre = !closing;
                emit_break(b, TK_PARA);
            }
            else if (tageq(tag, "details") && !rgate) {
                if (!closing) {
                    int idx = det_n < 16 ? det_n : 15; if (det_n < 16) det_n++;
                    if (b->det_open[idx] == 0xFF) b->det_open[idx] = has_attr(body + astart, j - astart, "open") ? 1 : 0;
                    det_depth++; det_cur = idx;
                    if (!b->det_open[idx] && !det_hide) det_hide = det_depth;
                } else { if (det_depth == det_hide) det_hide = 0; if (det_depth > 0) det_depth--; }
                emit_break(b, TK_PARA);
            }
            else if (tageq(tag, "summary") && !rgate) {
                if (!closing && det_depth > 0) {
                    in_summary = 1; sum_link = curlink; sum_style = style;
                    int lk = add_det_link(b, det_cur);
                    if (lk != NO_LINK) { curlink = lk; if (style == STY_NORMAL) style = STY_LINK;
                        emit_literal_link(b, b->det_open[det_cur] ? "[-] " : "[+] ", lk); }
                } else if (closing && in_summary) { in_summary = 0; curlink = sum_link; style = sum_style; }
            }
            else if (tageq(tag, "table") && !closing && !rgate &&
                     !inscript && !instyle && !intitle && !inhead && !insvg && !(det_hide && !in_summary) &&
                     !table_has_field(body + j + 1, body + len)) {
                int consumed = render_table(b, body + j + 1, len - (j + 1));
                i = j + consumed;
                continue;
            }
            else if (!rgate && !inscript && !instyle && !intitle && !inhead && !insvg && !(det_hide && !in_summary))
                handle_tag(b, tag, closing, body + astart, j - astart,
                           &style, &linkdepth, &curlink);

            i = j;
            continue;
        }
        if (inscript || instyle || insvg || intextarea || inselect) continue;
        if (det_hide && !in_summary) continue;
        if (b->n_hidden > 0) continue;

        if (c == '&') {
            char dec; int adv = decode_entity(body + i, len - i, &dec);
            if (adv) { c = dec; i += adv - 1; }
        } else if ((unsigned char)c >= 0x80) {
            unsigned cp; int adv = decode_utf8(body + i, len - i, &cp);
            c = uni_to_ascii(cp); i += adv - 1;
        }
        if (intitle) {
            if (c==' '||c=='\t'||c=='\n'||c=='\r') { if (titlelen > 0) titlesp = 1; }
            else { if (titlesp && titlelen < 63) b->title[titlelen++] = ' ';
                   titlesp = 0; if (titlelen < 63) b->title[titlelen++] = c; }
            continue;
        }
        if (inhead) continue;
        if (rgate) continue;
        if (b->curtransform) {
            if (b->curtransform == 1 && c >= 'a' && c <= 'z') c -= 32;
            else if (b->curtransform == 2 && c >= 'A' && c <= 'Z') c += 32;
        }
        if (inpre || b->curprews) {
            if (c == '\r') continue;
            if (c == '\n') {
                if (wstart >= 0) { emit_word(b, wstart, style, curlink); wstart = -1; }
                if (b->ntok > 0 && b->ntok < TOK_MAX)
                    b->toks[b->ntok++] = (tok_t){0,0,NO_LINK,STY_NORMAL,TK_BREAK};
                continue;
            }
            if (c == '\t') c = ' ';
            if (b->textlen < TEXT_MAX - 1) {
                if (wstart < 0) wstart = b->textlen;
                b->text[b->textlen++] = c;
            }
            continue;
        }
        if (c==' '||c=='\t'||c=='\n'||c=='\r') {
            if (wstart >= 0) { emit_word(b, wstart, style, curlink); wstart = -1; }
            continue;
        }
        if (b->textlen < TEXT_MAX - 1) {
            if (wstart < 0) wstart = b->textlen;
            b->text[b->textlen++] = c;
        }
    }
    if (wstart >= 0) emit_word(b, wstart, style, curlink);
    b->title[titlelen] = 0;
}

static char *g_sw_raw; static int g_sw_pos, g_sw_max;
static int  g_sw_base;
static void script_write_cb(const char *s) {
    if (!g_sw_raw) return;
    while (*s && g_sw_pos < g_sw_max - 1) g_sw_raw[g_sw_pos++] = *s++;
    g_sw_raw[g_sw_pos] = 0;
}

static browser_t *g_ls_b;
static const char *browser_ls_get(const char *key) {
    if (!g_ls_b) return 0;
    for (int i = 0; i < g_ls_b->ls_n; i++) if (streqs(g_ls_b->ls_keys[i], key)) return g_ls_b->ls_vals[i];
    return 0;
}
static void browser_ls_set(const char *key, const char *val) {
    if (!g_ls_b) return;
    int i; for (i = 0; i < g_ls_b->ls_n; i++) if (streqs(g_ls_b->ls_keys[i], key)) break;
    if (i == g_ls_b->ls_n) { if (g_ls_b->ls_n >= 16) return; int j=0; while(key[j]&&j<31){g_ls_b->ls_keys[i][j]=key[j];j++;} g_ls_b->ls_keys[i][j]=0; g_ls_b->ls_n++; }
    int j=0; while(val[j]&&j<159){g_ls_b->ls_vals[i][j]=val[j];j++;} g_ls_b->ls_vals[i][j]=0;
}
static void browser_ls_remove(const char *key) {
    if (!g_ls_b) return;
    int i; for (i = 0; i < g_ls_b->ls_n; i++) if (streqs(g_ls_b->ls_keys[i], key)) break;
    if (i == g_ls_b->ls_n) return;
    for (int k = i; k < g_ls_b->ls_n - 1; k++) {
        int j = 0; while (g_ls_b->ls_keys[k+1][j]) { g_ls_b->ls_keys[k][j] = g_ls_b->ls_keys[k+1][j]; j++; } g_ls_b->ls_keys[k][j] = 0;
        j = 0; while (g_ls_b->ls_vals[k+1][j]) { g_ls_b->ls_vals[k][j] = g_ls_b->ls_vals[k+1][j]; j++; } g_ls_b->ls_vals[k][j] = 0;
    }
    g_ls_b->ls_n--;
}
static void browser_ls_clear(void) { if (g_ls_b) g_ls_b->ls_n = 0; }
static int dom_alnum(int c){ return (c>='a'&&c<='z')||(c>='A'&&c<='Z')||(c>='0'&&c<='9'); }
static int dom_find(browser_t *b, const char *id, int *is, int *ie) {
    const char *r = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    int idlen = 0; while (id[idlen]) idlen++;
    if (idlen == 0) return 0;
    for (int i = lo; i + 4 < hi; i++) {
        if (!(r[i]=='i' && r[i+1]=='d' && r[i+2]=='=' && (r[i+3]=='"' || r[i+3]=='\''))) continue;
        char q = r[i+3]; int vs = i + 4, k = 0;
        while (k < idlen && vs + k < hi && r[vs+k] == id[k]) k++;
        if (!(k == idlen && vs + k < hi && r[vs+k] == q)) continue;
        int ts = i; while (ts > lo && r[ts] != '<') ts--;
        if (r[ts] != '<') continue;
        char tag[16]; int tn = 0, ne = ts + 1;
        while (ne < hi && dom_alnum(r[ne]) && tn < 15) tag[tn++] = r[ne++];
        if (tn == 0) continue;
        int gt = i; while (gt < hi && r[gt] != '>') gt++;
        if (gt >= hi) return 0;
        int istart = gt + 1, depth = 1, p = istart;
        while (p < hi) {
            if (r[p] == '<') {
                if (p+2+tn <= hi && r[p+1]=='/' && memcmp(r+p+2, tag, tn)==0) { if(--depth==0){ *is=istart; *ie=p; return 1; } }
                else if (p+1+tn < hi && memcmp(r+p+1, tag, tn)==0 && (r[p+1+tn]==' '||r[p+1+tn]=='>'||r[p+1+tn]=='/')) depth++;
            }
            p++;
        }
        return 0;
    }
    return 0;
}
#define QSA_MAX 256
#define CSS_REWRITE_MAX 49152
#define CSS_VARS_MAX    256
#define CSS_VNAME       40
#define CSS_VVAL        96
static char g_css_rw[CSS_REWRITE_MAX];
static struct { char name[CSS_VNAME]; char val[CSS_VVAL]; } g_css_var[CSS_VARS_MAX];
static int  g_css_nvar;

static int css_var_find(const char *nm, int nl) {
    for (int i = 0; i < g_css_nvar; i++) {
        int k = 0; while (k < nl && g_css_var[i].name[k] && g_css_var[i].name[k] == nm[k]) k++;
        if (k == nl && g_css_var[i].name[k] == 0) return i;
    }
    return -1;
}
static int css_subst_once(const char *src, int n, char *dst, int cap, int *subst) {
    int op = 0; *subst = 0;
    for (int i = 0; i < n; ) {
        if (i + 4 <= n && src[i]=='v' && src[i+1]=='a' && src[i+2]=='r' && src[i+3]=='(') {
            int depth = 1, m = i + 4, comma = -1;
            while (m < n && depth > 0) {
                char c = src[m];
                if (c == '(') depth++;
                else if (c == ')') { depth--; if (depth == 0) break; }
                else if (c == ',' && depth == 1 && comma < 0) comma = m;
                m++;
            }
            if (m >= n) { if (op >= cap-1) return -1; dst[op++] = src[i++]; continue; }
            int close = m, ns = i + 4, ne = (comma >= 0) ? comma : close;
            while (ns < ne && (src[ns]==' '||src[ns]=='\t')) ns++;
            while (ne > ns && (src[ne-1]==' '||src[ne-1]=='\t')) ne--;
            int vi = css_var_find(src + ns, ne - ns);
            if (vi >= 0) { const char *v = g_css_var[vi].val; for (int z = 0; v[z]; z++) { if (op >= cap-1) return -1; dst[op++] = v[z]; } }
            else if (comma >= 0) {
                int fs = comma + 1, fe = close;
                while (fs < fe && (src[fs]==' '||src[fs]=='\t')) fs++;
                while (fe > fs && (src[fe-1]==' '||src[fe-1]=='\t')) fe--;
                for (int z = fs; z < fe; z++) { if (op >= cap-1) return -1; dst[op++] = src[z]; }
            }
            *subst = 1; i = close + 1;
        } else { if (op >= cap-1) return -1; dst[op++] = src[i++]; }
    }
    dst[op] = 0; return op;
}
static void css_collect_vars(const char *s, int n) {
    g_css_nvar = 0;
    for (int i = 0; i < n; ) {
        if (s[i] == '-' && i+1 < n && s[i+1] == '-') {
            int ns = i, j = i + 2;
            while (j < n && ((s[j]>='a'&&s[j]<='z')||(s[j]>='A'&&s[j]<='Z')||(s[j]>='0'&&s[j]<='9')||s[j]=='-'||s[j]=='_')) j++;
            int ne = j, k = j;
            while (k < n && (s[k]==' '||s[k]=='\t'||s[k]=='\n'||s[k]=='\r')) k++;
            if (k < n && s[k] == ':') {
                int vs = k + 1; while (vs < n && (s[vs]==' '||s[vs]=='\t')) vs++;
                int ve = vs, depth = 0;
                while (ve < n) { char c = s[ve]; if (c=='(') depth++; else if (c==')') { if (depth>0) depth--; } else if ((c==';'||c=='}') && depth==0) break; ve++; }
                int vend = ve; while (vend > vs && (s[vend-1]==' '||s[vend-1]=='\t'||s[vend-1]=='\n'||s[vend-1]=='\r')) vend--;
                if (g_css_nvar < CSS_VARS_MAX) {
                    int nl = ne - ns; if (nl > CSS_VNAME-1) nl = CSS_VNAME-1;
                    for (int z = 0; z < nl; z++) g_css_var[g_css_nvar].name[z] = s[ns+z];
                    g_css_var[g_css_nvar].name[nl] = 0;
                    int vl = vend - vs; if (vl > CSS_VVAL-1) vl = CSS_VVAL-1;
                    for (int z = 0; z < vl; z++) g_css_var[g_css_nvar].val[z] = s[vs+z];
                    g_css_var[g_css_nvar].val[vl] = 0;
                    g_css_nvar++;
                }
                i = ve;
            } else i = j;
        } else i++;
    }
    for (int round = 0; round < 6; round++) {
        int changed = 0;
        for (int vi = 0; vi < g_css_nvar; vi++) {
            int len = 0; while (g_css_var[vi].val[len]) len++;
            int sub = 0; char tmp[CSS_VVAL];
            int r = css_subst_once(g_css_var[vi].val, len, tmp, CSS_VVAL, &sub);
            if (r >= 0 && sub) { for (int z = 0; z <= r; z++) g_css_var[vi].val[z] = tmp[z]; changed = 1; }
        }
        if (!changed) break;
    }
}
static const char *css_resolve_vars(const char *s, int *np) {
    int n = *np;
    css_collect_vars(s, n);
    if (g_css_nvar == 0) return s;
    int sub = 0, r = css_subst_once(s, n, g_css_rw, CSS_REWRITE_MAX, &sub);
    if (r < 0 || !sub) return s;
    *np = r; return g_css_rw;
}

static int prop_imp(const char *s, int n, const char *name) {
    int nl = 0; while (name[nl]) nl++;
    for (int i = 0; i + nl < n; i++) {
        char before = i ? s[i-1] : ' ';
        if (!(before==' '||before==';'||before=='\t'||before=='\n'||before=='\r'||before=='{'||before=='"'||before=='\'')) continue;
        int m = 1; for (int k = 0; k < nl; k++) if (lc(s[i+k]) != lc(name[k])) { m = 0; break; }
        if (!m) continue;
        int k = i + nl; while (k < n && (s[k]==' '||s[k]=='\t')) k++;
        if (k >= n || s[k] != ':') continue;
        k++;
        for (; k < n && s[k] != ';' && s[k] != '}'; k++) {
            if (s[k] == '!') {
                int j = k + 1; while (j < n && (s[j]==' '||s[j]=='\t')) j++;
                if (j + 9 <= n && lc(s[j])=='i'&&lc(s[j+1])=='m'&&lc(s[j+2])=='p'&&lc(s[j+3])=='o'&&
                    lc(s[j+4])=='r'&&lc(s[j+5])=='t'&&lc(s[j+6])=='a'&&lc(s[j+7])=='n'&&lc(s[j+8])=='t') return 1;
            }
        }
        return 0;
    }
    return 0;
}
static void capture_css(browser_t *b, const char *s, int n) {
    { int rn = n; s = css_resolve_vars(s, &rn); n = rn; }
    int i = 0;
    while (i < n && b->n_css < CSS_MAX) {
        while (i < n && (s[i]==' '||s[i]=='\t'||s[i]=='\n'||s[i]=='\r'||s[i]==';'||s[i]=='}')) i++;
        if (i >= n) break;
        int ss = i; while (i < n && s[i] != '{' && s[i] != '}') i++;
        if (i >= n || s[i] != '{') continue;
        int se = i; i++;
        int ds = i; while (i < n && s[i] != '}') i++;
        int de = i; if (i < n) i++;
        uint32_t col = parse_style_color(s + ds, de - ds);
        int tsv = parse_style_textstyle(s + ds, de - ds);
        int ulv = parse_style_underline(s + ds, de - ds);
        int trv = parse_style_transform(s + ds, de - ds);
        uint32_t bgv = parse_style_bg(s + ds, de - ds);
        int alv = parse_style_align(s + ds, de - ds);
        int szv = parse_style_fontsize(s + ds, de - ds);
        int dnv = parse_style_display(s + ds, de - ds);
        if (parse_style_flex(s + ds, de - ds)) dnv = 2;
        int mgv = parse_style_vspace(s + ds, de - ds);
        int hsv = parse_style_hspace(s + ds, de - ds);
        uint32_t bdv = parse_style_border(s + ds, de - ds);
        int lsv = parse_style_listtype(s + ds, de - ds);
        int lhv = parse_style_lineheight(s + ds, de - ds);
        int wsv = parse_style_whitespace(s + ds, de - ds);
        int wv  = parse_style_width_px(s + ds, de - ds);
        int mav = parse_style_auto_margins(s + ds, de - ds);
        int pl = 0, pr = 0, pt = 0, pb = 0;
        parse_style_padding_lr(s + ds, de - ds, &pl, &pr);
        parse_style_padding_tb(s + ds, de - ds, &pt, &pb);
        int hv  = parse_style_height_px(s + ds, de - ds);
        if (!(col || tsv >= 0 || ulv || trv || bgv || alv || szv || dnv || mgv || hsv || bdv || lsv || lhv || wsv || wv || mav || pl || pr || pt || pb || hv)) continue;
        const char *D = s + ds; int dn = de - ds;
        uint16_t imp = 0;
        if (prop_imp(D,dn,"color"))                                  imp |= 1u<<0;
        if (prop_imp(D,dn,"font-weight")||prop_imp(D,dn,"font-style")||prop_imp(D,dn,"font")||prop_imp(D,dn,"text-decoration")||prop_imp(D,dn,"text-decoration-line")) imp |= 1u<<1;
        if (prop_imp(D,dn,"text-decoration")||prop_imp(D,dn,"text-decoration-line")) imp |= 1u<<2;
        if (prop_imp(D,dn,"text-transform"))                        imp |= 1u<<3;
        if (prop_imp(D,dn,"background")||prop_imp(D,dn,"background-color")) imp |= 1u<<4;
        if (prop_imp(D,dn,"text-align"))                            imp |= 1u<<5;
        if (prop_imp(D,dn,"font-size")||prop_imp(D,dn,"font"))       imp |= 1u<<6;
        if (prop_imp(D,dn,"display")||prop_imp(D,dn,"visibility"))   imp |= 1u<<7;
        if (prop_imp(D,dn,"margin")||prop_imp(D,dn,"margin-top")||prop_imp(D,dn,"padding")||prop_imp(D,dn,"padding-top")) imp |= 1u<<8;
        if (prop_imp(D,dn,"margin-left")||prop_imp(D,dn,"padding-left")) imp |= 1u<<9;
        if (prop_imp(D,dn,"border")||prop_imp(D,dn,"border-top")||prop_imp(D,dn,"border-right")||prop_imp(D,dn,"border-bottom")||prop_imp(D,dn,"border-left")) imp |= 1u<<10;
        if (prop_imp(D,dn,"list-style-type")||prop_imp(D,dn,"list-style")) imp |= 1u<<11;
        if (prop_imp(D,dn,"line-height"))                           imp |= 1u<<12;
        if (prop_imp(D,dn,"white-space"))                           imp |= 1u<<13;
        if (prop_imp(D,dn,"width"))                                 imp |= 1u<<14;
        if (prop_imp(D,dn,"height"))                                imp |= 1u<<15;
        int p = ss;
        while (p < se && b->n_css < CSS_MAX) {
            int cs2 = p; while (p < se && s[p] != ',') p++;
            int ce2 = p; if (p < se) p++;
            while (cs2 < ce2 && (s[cs2]==' '||s[cs2]=='\t'||s[cs2]=='\n'||s[cs2]=='\r')) cs2++;
            while (ce2 > cs2 && (s[ce2-1]==' '||s[ce2-1]=='\t'||s[ce2-1]=='\n'||s[ce2-1]=='\r')) ce2--;
            int sl = ce2 - cs2; if (sl <= 0 || sl >= 96) continue;
            char selbuf[96]; for (int k = 0; k < sl; k++) selbuf[k] = s[cs2+k]; selbuf[sl] = 0;
            sel_t sel; if (!sel_parse(selbuf, &sel)) continue;
            int sp = (sel.id[0] ? 100 : 0)
                   + 10 * (sel_class_count(sel.cls) + (sel.attr[0] ? 1 : 0) + sel_class_count(sel.dcls))
                   + (sel.tag[0] ? 1 : 0) + (sel.dtag[0] ? 1 : 0);
            b->css_spec[b->n_css] = (uint16_t)sp;
            b->css_imp[b->n_css] = imp;
            b->css_sel[b->n_css] = sel;
            b->css_color[b->n_css] = col;
            b->css_style[b->n_css] = (int16_t)tsv;
            b->css_ul[b->n_css] = (uint8_t)ulv;
            b->css_transform[b->n_css] = (uint8_t)trv;
            b->css_bg[b->n_css] = bgv;
            b->css_align[b->n_css] = (uint8_t)alv;
            b->css_size[b->n_css] = (uint8_t)szv;
            b->css_disp[b->n_css] = (uint8_t)dnv;
            b->css_margin[b->n_css] = (uint8_t)mgv;
            b->css_indent[b->n_css] = (uint8_t)hsv;
            b->css_border[b->n_css] = bdv;
            b->css_list[b->n_css] = (uint8_t)lsv;
            b->css_lineheight[b->n_css] = (uint8_t)(lhv > 255 ? 255 : lhv);
            b->css_ws[b->n_css] = (uint8_t)wsv;
            b->css_w[b->n_css] = (uint16_t)(wv > 65535 ? 65535 : wv);
            b->css_mauto[b->n_css] = (uint8_t)mav;
            b->css_padl[b->n_css] = (uint8_t)(pl > 255 ? 255 : pl);
            b->css_padr[b->n_css] = (uint8_t)(pr > 255 ? 255 : pr);
            b->css_padt[b->n_css] = (uint8_t)(pt > 255 ? 255 : pt);
            b->css_padb[b->n_css] = (uint8_t)(pb > 255 ? 255 : pb);
            b->css_h[b->n_css] = (uint16_t)(hv > 65535 ? 65535 : hv);
            b->n_css++;
        }
    }
}
static int attr_val_match(const char *v, int vl, const char *aval, char op) {
    int al = 0; while (aval[al]) al++;
    switch (op) {
        case '=': return al == vl && (vl == 0 || memcmp(v, aval, (size_t)vl) == 0);
        case '^': return al > 0 && al <= vl && memcmp(v, aval, (size_t)al) == 0;
        case '$': return al > 0 && al <= vl && memcmp(v + vl - al, aval, (size_t)al) == 0;
        case '*': if (al == 0) return 0; for (int i = 0; i + al <= vl; i++) if (memcmp(v + i, aval, (size_t)al) == 0) return 1; return 0;
        case '~': { if (al == 0) return 0; int i = 0; while (i < vl) {
                        while (i < vl && (v[i]==' '||v[i]=='\t'||v[i]=='\n'||v[i]=='\r'||v[i]=='\f')) i++;
                        int st = i; while (i < vl && !(v[i]==' '||v[i]=='\t'||v[i]=='\n'||v[i]=='\r'||v[i]=='\f')) i++;
                        if (i - st == al && memcmp(v + st, aval, (size_t)al) == 0) return 1;
                    } return 0; }
        default:  return 1;
    }
}
static int css_rule_matches(browser_t *b, int r, const char *tag, const char *attrs, int attrlen) {
    const sel_t *s = &b->css_sel[r];
    if (s->tag[0] && !tageq(tag, s->tag)) return 0;
    if (s->cls[0]) { const char *v; int vl; if (!find_attr(attrs, attrlen, "class", &v, &vl) || !class_has_all(v, vl, s->cls)) return 0; }
    if (s->id[0])  { const char *v; int vl; if (!find_attr(attrs, attrlen, "id", &v, &vl)    || !attr_eq(v, vl, s->id))     return 0; }
    if (s->attr[0]) {
        if (!has_attr(attrs, attrlen, s->attr)) return 0;
        if (s->aop) { const char *v; int vl; if (!find_attr(attrs, attrlen, s->attr, &v, &vl) || !attr_val_match(v, vl, s->aval, s->aop)) return 0; }
    }
    if (s->dcls[0] || s->dtag[0]) {
        int found = 0;
        for (int f = 0; f < b->sc_sp; f++) {
            if (s->dcls[0]) { int cl = 0; while (b->sc[f].cls[cl]) cl++; if (cl && class_has_all(b->sc[f].cls, cl, s->dcls)) { found = 1; break; } }
            else if (tageq(b->sc[f].tag, s->dtag)) { found = 1; break; }
        }
        if (!found) return 0;
    }
    return 1;
}
static int css_match(browser_t *b, const char *tag, const char *attrs, int attrlen,
                     uint32_t *color, int *textstyle, int *underline, int *transform, uint32_t *bg,
                     int *align, int *size, int *hidden, int *margin, int *indent, uint32_t *border, int *flex,
                     int *lineheight, int *ws, int *cwidth, int *cmauto,
                     int *cpl, int *cpr, int *cpt, int *cpb, int *cheight) {
    int hit = 0;
    uint32_t sp_color=0, sp_style=0, sp_ul=0, sp_tr=0, sp_bg=0, sp_al=0, sp_sz=0,
             sp_dn=0, sp_mg=0, sp_in=0, sp_bd=0, sp_lh=0, sp_ws=0,
             sp_w=0, sp_ma=0, sp_pad=0, sp_h=0;
    for (int r = 0; r < b->n_css; r++) {
        if (!css_rule_matches(b, r, tag, attrs, attrlen)) continue;
        uint32_t sp = b->css_spec[r]; uint16_t imp = b->css_imp[r];
        #define PRI(bit) ((((uint32_t)(imp>>(bit))&1u) << 16) | sp)
        if (b->css_color[r]   && PRI(0) >= sp_color)   { *color      = b->css_color[r];       sp_color = PRI(0); }
        if (b->css_style[r] >= 0 && PRI(1) >= sp_style) { *textstyle = b->css_style[r];       sp_style = PRI(1); }
        if (b->css_ul[r]      && PRI(2) >= sp_ul)       { *underline  = b->css_ul[r];          sp_ul    = PRI(2); }
        if (b->css_transform[r] && PRI(3) >= sp_tr)     { *transform  = b->css_transform[r];  sp_tr    = PRI(3); }
        if (b->css_bg[r]      && PRI(4) >= sp_bg)       { *bg         = b->css_bg[r];         sp_bg    = PRI(4); }
        if (b->css_align[r]   && PRI(5) >= sp_al)       { *align      = b->css_align[r];      sp_al    = PRI(5); }
        if (b->css_size[r]    && PRI(6) >= sp_sz)       { *size       = b->css_size[r];       sp_sz    = PRI(6); }
        if (b->css_disp[r]    && PRI(7) >= sp_dn) {
            *hidden = (b->css_disp[r] == 1);
            *flex   = (b->css_disp[r] == 2);
            sp_dn = PRI(7);
        }
        if (b->css_margin[r]  && PRI(8) >= sp_mg)       { *margin     = b->css_margin[r];     sp_mg    = PRI(8); }
        if (b->css_indent[r]  && PRI(9) >= sp_in)       { *indent     = b->css_indent[r];     sp_in    = PRI(9); }
        if (b->css_border[r]  && PRI(10) >= sp_bd)      { *border     = b->css_border[r];     sp_bd    = PRI(10); }
        if (b->css_lineheight[r] && PRI(12) >= sp_lh)   { *lineheight = b->css_lineheight[r]; sp_lh    = PRI(12); }
        if (b->css_ws[r]      && PRI(13) >= sp_ws)      { *ws         = b->css_ws[r];         sp_ws    = PRI(13); }
        if (b->css_w[r]       && PRI(14) >= sp_w)       { *cwidth     = b->css_w[r];     sp_w   = PRI(14); }
        if (b->css_mauto[r]   && PRI(9)  >= sp_ma)      { *cmauto     = b->css_mauto[r]; sp_ma  = PRI(9); }
        if (b->css_h[r]       && PRI(15) >= sp_h)       { *cheight    = b->css_h[r];     sp_h   = PRI(15); }
        if ((b->css_padl[r] || b->css_padr[r] || b->css_padt[r] || b->css_padb[r])
            && PRI(8) >= sp_pad) {
            *cpl = b->css_padl[r]; *cpr = b->css_padr[r];
            *cpt = b->css_padt[r]; *cpb = b->css_padb[r];
            sp_pad = PRI(8);
        }
        #undef PRI
        hit = 1;
    }
    return hit;
}
static int css_match_list(browser_t *b, const char *tag, const char *attrs, int attrlen) {
    int mark = 0;
    uint32_t sp_list = 0;
    for (int r = 0; r < b->n_css; r++) {
        if (!b->css_list[r]) continue;
        if (!css_rule_matches(b, r, tag, attrs, attrlen)) continue;
        uint32_t pri = ((((uint32_t)b->css_imp[r]>>11)&1u) << 16) | b->css_spec[r];
        if (pri >= sp_list) { mark = b->css_list[r]; sp_list = pri; }
    }
    return mark;
}
static int sel_match_all(browser_t *b, const sel_t *sel, int *offs, int max) {
    const char *body = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    int n = 0;
    for (int i = lo; i < hi && n < max; i++) {
        if (body[i] != '<') continue;
        int j = i + 1;
        if (j>=hi || body[j]=='/' || body[j]=='!' || body[j]=='?') continue;
        char tag[16]; int tl = 0;
        while (j<hi && tl<15) { char c=body[j]; if(c=='>'||c==' '||c=='/'||c=='\t'||c=='\n') break; tag[tl++]=(char)lc(c); j++; }
        tag[tl]=0; if (tl==0) continue;
        int astart = j; char q=0;
        while (j<hi) { char c=body[j]; if(q){if(c==q)q=0;} else if(c=='"'||c=='\'')q=c; else if(c=='>')break; j++; }
        int alen = j - astart;
        if (tageq(tag,"script") || tageq(tag,"style")) {
            int e = j + 1, found = 0;
            while (e + 2 + tl <= hi) {
                if (body[e]=='<' && body[e+1]=='/') { int m=0; while (m<tl && lc(body[e+2+m])==tag[m]) m++; if (m==tl) { found=1; break; } }
                e++;
            }
            i = found ? e : hi;
            continue;
        }
        if (sel->tag[0] && !tageq(tag, sel->tag)) { i=j; continue; }
        if (sel->cls[0]) { const char *v; int vl; if(!find_attr(body+astart,alen,"class",&v,&vl) || !class_has_all(v,vl,sel->cls)) { i=j; continue; } }
        if (sel->id[0])  { const char *v; int vl; if(!find_attr(body+astart,alen,"id",&v,&vl)    || !attr_eq(v,vl,sel->id))     { i=j; continue; } }
        if (sel->attr[0]) {
            if (!has_attr(body+astart,alen,sel->attr)) { i=j; continue; }
            if (sel->aop) { const char *av2; int al2; if (!find_attr(body+astart,alen,sel->attr,&av2,&al2) || !attr_val_match(av2,al2,sel->aval,sel->aop)) { i=j; continue; } }
        }
        offs[n++] = i;
        i = j;
    }
    return n;
}
static int dom_find_at(browser_t *b, int off, int *is, int *ie) {
    const char *r = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    if (off < lo || off >= hi - 1 || r[off] != '<' || !dom_alnum(r[off+1])) return 0;
    char tag[16]; int tn = 0, ne = off + 1;
    while (ne < hi && dom_alnum(r[ne]) && tn < 15) tag[tn++] = r[ne++];
    if (tn == 0) return 0;
    int gt = off; while (gt < hi && r[gt] != '>') gt++;
    if (gt >= hi) return 0;
    int istart = gt + 1, depth = 1, p = istart;
    while (p < hi) {
        if (r[p] == '<') {
            if (p+2+tn <= hi && r[p+1]=='/' && memcmp(r+p+2, tag, tn)==0) { if(--depth==0){ *is=istart; *ie=p; return 1; } }
            else if (p+1+tn < hi && memcmp(r+p+1, tag, tn)==0 && (r[p+1+tn]==' '||r[p+1+tn]=='>'||r[p+1+tn]=='/')) depth++;
        }
        p++;
    }
    return 0;
}
static int dom_id_at(browser_t *b, int off, char *idbuf, int max) {
    if (max) idbuf[0] = 0;
    int as, ae; if (!dom_attr_region_at(b, off, &as, &ae)) return 0;
    const char *v; int vl;
    if (!find_attr(b->raw + as, ae - as, "id", &v, &vl)) return 0;
    int n = vl; if (n > max - 1) n = max - 1; if (n < 0) n = 0;
    memcpy(idbuf, v, n); idbuf[n] = 0; return idbuf[0] != 0;
}
static int browser_dom_get_at(int off, char *out, int max, int html) {
    browser_t *b = g_ls_b; if (max) out[0] = 0; if (!b) return 0;
    if (html == 2 || html == 4) {
        char idbuf[32];
        if (!dom_id_at(b, off, idbuf, sizeof idbuf)) return 0;
        return browser_dom_get(idbuf, out, max, html);
    }
    int is, ie; if (!dom_find_at(b, off, &is, &ie)) return 0;
    int len = ie - is; if (len > max - 1) len = max - 1; if (len < 0) len = 0;
    memcpy(out, b->raw + is, len); out[len] = 0; return 1;
}
static int dom_attr_region_at(browser_t *b, int off, int *as, int *ae) {
    const char *r = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    if (off < lo || off >= hi - 1 || r[off] != '<' || !dom_alnum(r[off+1])) return 0;
    int ne = off + 1, tn = 0;
    while (ne < hi && dom_alnum(r[ne]) && tn < 15) { ne++; tn++; }
    if (tn == 0) return 0;
    int gt = off; while (gt < hi && r[gt] != '>') gt++;
    if (gt >= hi) return 0;
    *as = ne; *ae = gt; return 1;
}
static int browser_dom_getattr_at(int off, const char *attr, char *out, int max) {
    browser_t *b = g_ls_b; if (!b || max <= 0) return 0; out[0] = 0;
    int as, ae; if (!dom_attr_region_at(b, off, &as, &ae)) return 0;
    const char *v; int vl;
    if (!find_attr(b->raw + as, ae - as, attr, &v, &vl)) return 0;
    int n = vl; if (n > max - 1) n = max - 1; if (n < 0) n = 0;
    memcpy(out, v, n); out[n] = 0; return 1;
}
static int browser_dom_query(const char *sel, int *offs, int max) {
    browser_t *b = g_ls_b; if (!b) return 0;
    sel_t s; if (!sel_parse(sel, &s)) return 0;
    int m = (max < QSA_MAX) ? max : QSA_MAX;
    return sel_match_all(b, &s, offs, m);
}
static int dom_attr_region(browser_t *b, const char *id, int *as, int *ae);
static int browser_dom_matches_at(int off, const char *sel) {
    browser_t *b = g_ls_b; if (!b) return 0;
    sel_t s; if (!sel_parse(sel, &s)) return 0;
    int offs[QSA_MAX]; int n = sel_match_all(b, &s, offs, QSA_MAX);
    for (int i = 0; i < n; i++) if (offs[i] == off) return 1;
    return 0;
}
static int browser_dom_matches(const char *id, const char *sel) {
    browser_t *b = g_ls_b; if (!b) return 0;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return 0;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return 0;
    return browser_dom_matches_at(off, sel);
}
static int browser_dom_closest_at(int off, const char *sel) {
    browser_t *b = g_ls_b; if (!b) return -1;
    sel_t s; if (!sel_parse(sel, &s)) return -1;
    int offs[QSA_MAX]; int n = sel_match_all(b, &s, offs, QSA_MAX);
    int best = -1;
    for (int i = 0; i < n; i++) {
        int o = offs[i];
        if (o == off) { if (o > best) best = o; }
        else if (o < off) { int is, ie; if (dom_find_at(b, o, &is, &ie) && off >= is && off < ie && o > best) best = o; }
    }
    return best;
}
static int browser_dom_closest(const char *id, const char *sel) {
    browser_t *b = g_ls_b; if (!b) return -1;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return -1;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return -1;
    return browser_dom_closest_at(off, sel);
}
static int browser_dom_children_at(int off, int *offs, int max) {
    browser_t *b = g_ls_b; if (!b) return 0;
    int is, ie; if (!dom_find_at(b, off, &is, &ie)) return 0;
    const char *body = b->raw; int n = 0;
    for (int i = is; i < ie && n < max; ) {
        if (body[i] != '<') { i++; continue; }
        int j = i + 1;
        if (j >= ie || body[j]=='/' || body[j]=='!' || body[j]=='?') { i++; continue; }
        offs[n++] = i;
        int cis, cie, e;
        if (dom_find_at(b, i, &cis, &cie)) { e = cie; while (e < ie && body[e] != '>') e++; }
        else { e = i; while (e < ie && body[e] != '>') e++; }
        i = (e < ie) ? e + 1 : ie;
    }
    return n;
}
static int browser_dom_children(const char *id, int *offs, int max) {
    browser_t *b = g_ls_b; if (!b) return 0;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return 0;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return 0;
    return browser_dom_children_at(off, offs, max);
}
static int browser_dom_parent_at(int off) {
    browser_t *b = g_ls_b; if (!b) return -1;
    const char *body = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    int best = -1;
    for (int i = lo; i < off && i < hi; i++) {
        if (body[i] != '<') continue;
        int j = i + 1;
        if (j >= hi || !dom_alnum(body[j])) continue;
        int is, ie; if (dom_find_at(b, i, &is, &ie) && off >= is && off < ie && i > best) best = i;
    }
    return best;
}
static int browser_dom_parent(const char *id) {
    browser_t *b = g_ls_b; if (!b) return -1;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return -1;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return -1;
    return browser_dom_parent_at(off);
}
static void browser_dom_siblings_at(int off, int *prev, int *next) {
    *prev = -1; *next = -1;
    browser_t *b = g_ls_b; if (!b) return;
    int lo, hi, parent = browser_dom_parent_at(off);
    if (parent >= 0) { int is, ie; if (!dom_find_at(b, parent, &is, &ie)) return; lo = is; hi = ie; }
    else { lo = b->bodyoff; hi = b->bodyoff + b->bodylen; }
    const char *body = b->raw;
    for (int i = lo; i < hi; ) {
        if (body[i] != '<') { i++; continue; }
        int j = i + 1;
        if (j >= hi || body[j]=='/' || body[j]=='!' || body[j]=='?' || !dom_alnum(body[j])) { i++; continue; }
        if (i < off) { if (i > *prev) *prev = i; }
        else if (i > off && *next < 0) *next = i;
        int cis, cie, e;
        if (dom_find_at(b, i, &cis, &cie)) { e = cie; while (e < hi && body[e] != '>') e++; }
        else { e = i; while (e < hi && body[e] != '>') e++; }
        i = (e < hi) ? e + 1 : hi;
    }
}
static int browser_dom_sibling_at(int off, int dir) {
    int prev, next; browser_dom_siblings_at(off, &prev, &next);
    return dir < 0 ? prev : next;
}
static int browser_dom_sibling(const char *id, int dir) {
    browser_t *b = g_ls_b; if (!b) return -1;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return -1;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return -1;
    return browser_dom_sibling_at(off, dir);
}
static int browser_dom_tag_at(int off, char *out, int max) {
    browser_t *b = g_ls_b; if (max <= 0) return 0; out[0] = 0; if (!b) return 0;
    const char *r = b->raw; int hi = b->bodyoff + b->bodylen;
    if (off < b->bodyoff || off+1 >= hi || r[off] != '<' || !dom_alnum(r[off+1])) return 0;
    int p = off+1, o = 0;
    while (p < hi && dom_alnum(r[p]) && o < max-1) { char c = r[p++]; out[o++] = (c >= 'a' && c <= 'z') ? c - 32 : c; }
    out[o] = 0; return o > 0;
}
static int browser_dom_tag(const char *id, char *out, int max) {
    browser_t *b = g_ls_b; if (max <= 0) return 0; out[0] = 0; if (!b) return 0;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return 0;
    const char *r = b->raw; int lo = b->bodyoff, off = as;
    while (off > lo && r[off] != '<') off--;
    if (r[off] != '<') return 0;
    return browser_dom_tag_at(off, out, max);
}
static const char *in_get(browser_t *b, const char *id) {
    for (int i = 0; i < b->in_n; i++) if (streqs(b->in_id[i], id)) return b->in_val[i];
    return 0;
}
static void in_set(browser_t *b, const char *id, const char *val) {
    int i; for (i = 0; i < b->in_n; i++) if (streqs(b->in_id[i], id)) break;
    if (i == b->in_n) { if (b->in_n >= IN_MAX || !id[0]) return; int j=0; while(id[j]&&j<31){b->in_id[i][j]=id[j];j++;} b->in_id[i][j]=0; b->in_name[i][0]=0; b->in_n++; }
    int j=0; while(val[j]&&j<IN_VLEN-1){b->in_val[i][j]=val[j];j++;} b->in_val[i][j]=0;
}
static void in_name_set(browser_t *b, const char *id, const char *name) {
    for (int i = 0; i < b->in_n; i++) if (streqs(b->in_id[i], id)) {
        int j=0; while(name[j]&&j<31){b->in_name[i][j]=name[j];j++;} b->in_name[i][j]=0; return;
    }
}
static int browser_dom_get(const char *id, char *out, int max, int html) {
    if (max) out[0] = 0;
    if (!g_ls_b) return 0;
    if (html == 2) {
        const char *v = in_get(g_ls_b, id); if (!v) return 0;
        int i = 0; while (v[i] && i < max - 1) { out[i] = v[i]; i++; } out[i] = 0; return 1;
    }
    if (html == 4) {
        const char *v = in_get(g_ls_b, id);
        if (max) { out[0] = (v && streqs(v, "on")) ? '1' : '0'; if (max > 1) out[1] = 0; }
        return 1;
    }
    int is, ie; if (!dom_find(g_ls_b, id, &is, &ie)) return 0;
    int len = ie - is; if (len > max - 1) len = max - 1; if (len < 0) len = 0;
    memcpy(out, g_ls_b->raw + is, len); out[len] = 0; return 1;
}
static void browser_dom_set(const char *id, const char *value, int html) {
    browser_t *b = g_ls_b; if (!b) return;
    if (html == 2) { in_set(b, id, value); parse_html(b, b->raw + b->bodyoff, b->bodylen); return; }
    if (html == 4) {
        int on = value[0] && !streqs(value, "false") && !streqs(value, "0");
        in_set(b, id, on ? "on" : "");
        parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    if (html == 3) {
        int is, ie; if (!dom_find(b, id, &is, &ie)) return;
        const char *r = b->raw; int lo = b->bodyoff;
        int ts = is - 1; while (ts > lo && r[ts] != '<') ts--; if (r[ts] != '<') return;
        int bodyend = b->bodyoff + b->bodylen;
        int ce = ie; while (ce < bodyend && r[ce] != '>') ce++; if (ce >= bodyend) return; ce++;
        int delta = -(ce - ts);
        int active = (g_sw_raw == b->raw);
        int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
        memmove(b->raw + ts, b->raw + ce, live_end - ce);
        b->bodylen += delta;
        if (active) { if (g_sw_pos > ts) g_sw_pos += delta; if (g_sw_base > ts) g_sw_base += delta; }
        b->raw[live_end + delta] = 0;
        parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    static char esc[8192];
    if (!html) {
        int o = 0;
        for (int i = 0; value[i] && o < (int)sizeof(esc) - 7; i++) {
            char c = value[i];
            if (c=='<')      { memcpy(esc+o, "&lt;", 4); o += 4; }
            else if (c=='>') { memcpy(esc+o, "&gt;", 4); o += 4; }
            else if (c=='&') { memcpy(esc+o, "&amp;", 5); o += 5; }
            else esc[o++] = c;
        }
        esc[o] = 0; value = esc;
    }
    int is, ie; if (!dom_find(b, id, &is, &ie)) return;
    int vlen = 0; while (value[vlen]) vlen++;
    int delta = vlen - (ie - is);
    int active = (g_sw_raw == b->raw);
    int bodyend = b->bodyoff + b->bodylen;
    int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
    if (live_end + delta >= RAW_MAX - 1 || live_end + delta < b->bodyoff) return;
    memmove(b->raw + ie + delta, b->raw + ie, live_end - ie);
    memcpy(b->raw + is, value, vlen);
    b->bodylen += delta;
    if (active) { if (g_sw_pos > ie) g_sw_pos += delta; if (g_sw_base > ie) g_sw_base += delta; }
    b->raw[live_end + delta] = 0;
    parse_html(b, b->raw + b->bodyoff, b->bodylen);
}
static int dom_attr_region(browser_t *b, const char *id, int *as, int *ae) {
    const char *r = b->raw; int lo = b->bodyoff, hi = b->bodyoff + b->bodylen;
    int idlen = 0; while (id[idlen]) idlen++;
    if (idlen == 0) return 0;
    for (int i = lo; i + 4 < hi; i++) {
        if (!(r[i]=='i' && r[i+1]=='d' && r[i+2]=='=' && (r[i+3]=='"' || r[i+3]=='\''))) continue;
        char q = r[i+3]; int vs = i + 4, k = 0;
        while (k < idlen && vs + k < hi && r[vs+k] == id[k]) k++;
        if (!(k == idlen && vs + k < hi && r[vs+k] == q)) continue;
        int ts = i; while (ts > lo && r[ts] != '<') ts--;
        if (r[ts] != '<') continue;
        int ne = ts + 1, tn = 0;
        while (ne < hi && dom_alnum(r[ne]) && tn < 15) { ne++; tn++; }
        if (tn == 0) continue;
        int gt = i; while (gt < hi && r[gt] != '>') gt++;
        if (gt >= hi) return 0;
        *as = ne; *ae = gt; return 1;
    }
    return 0;
}
static int browser_dom_getattr(const char *id, const char *attr, char *out, int max) {
    browser_t *b = g_ls_b; if (!b || max <= 0) return 0; out[0] = 0;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return 0;
    const char *v; int vl;
    if (!find_attr(b->raw + as, ae - as, attr, &v, &vl)) return 0;
    int n = vl; if (n > max - 1) n = max - 1; if (n < 0) n = 0;
    memcpy(out, v, n); out[n] = 0; return 1;
}
static void browser_dom_setattr(const char *id, const char *attr, const char *val) {
    browser_t *b = g_ls_b; if (!b || !attr[0]) return;
    int as, ae; if (!dom_attr_region(b, id, &as, &ae)) return;
    char vbuf[256]; int vlen = 0;
    for (int i = 0; val[i] && vlen < (int)sizeof(vbuf) - 1; i++) { char c = val[i]; if (c != '"' && c != '\'') vbuf[vlen++] = c; }
    vbuf[vlen] = 0;
    const char *fv; int fvl;
    int rs, rend; const char *repl; int rlen; char ins[384];
    if (find_attr(b->raw + as, ae - as, attr, &fv, &fvl)) {
        rs = (int)(fv - b->raw); rend = rs + fvl; repl = vbuf; rlen = vlen;
    } else {
        int p = 0; ins[p++] = ' ';
        for (int i = 0; attr[i] && p < 80; i++) { char c = attr[i]; if (c=='"'||c=='\''||c=='='||c==' '||c=='<'||c=='>'||c=='/') continue; ins[p++] = c; }
        ins[p++] = '='; ins[p++] = '"';
        for (int i = 0; i < vlen && p < 380; i++) ins[p++] = vbuf[i];
        ins[p++] = '"'; ins[p] = 0;
        rs = ae; rend = ae; repl = ins; rlen = p;
    }
    int delta = rlen - (rend - rs);
    int active = (g_sw_raw == b->raw);
    int bodyend = b->bodyoff + b->bodylen;
    int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
    if (live_end + delta >= RAW_MAX - 1 || live_end + delta < b->bodyoff) return;
    memmove(b->raw + rend + delta, b->raw + rend, live_end - rend);
    memcpy(b->raw + rs, repl, rlen);
    b->bodylen += delta;
    if (active) { if (g_sw_pos > rend) g_sw_pos += delta; if (g_sw_base > rend) g_sw_base += delta; }
    b->raw[live_end + delta] = 0;
    parse_html(b, b->raw + b->bodyoff, b->bodylen);
}
static void browser_dom_set_at(int off, const char *value, int html) {
    browser_t *b = g_ls_b; if (!b) return;
    if (html == 2 || html == 4) {
        char idbuf[32];
        if (!dom_id_at(b, off, idbuf, sizeof idbuf)) return;
        browser_dom_set(idbuf, value, html);
        return;
    }
    if (html == 3) {
        int is, ie; if (!dom_find_at(b, off, &is, &ie)) return;
        const char *r = b->raw; int bodyend = b->bodyoff + b->bodylen;
        int ts = off;
        int ce = ie; while (ce < bodyend && r[ce] != '>') ce++; if (ce >= bodyend) return; ce++;
        int delta = -(ce - ts);
        int active = (g_sw_raw == b->raw);
        int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
        memmove(b->raw + ts, b->raw + ce, live_end - ce);
        b->bodylen += delta;
        if (active) { if (g_sw_pos > ts) g_sw_pos += delta; if (g_sw_base > ts) g_sw_base += delta; }
        b->raw[live_end + delta] = 0;
        parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    static char esc[8192];
    if (!html) {
        int o = 0;
        for (int i = 0; value[i] && o < (int)sizeof(esc) - 7; i++) {
            char c = value[i];
            if (c=='<')      { memcpy(esc+o, "&lt;", 4); o += 4; }
            else if (c=='>') { memcpy(esc+o, "&gt;", 4); o += 4; }
            else if (c=='&') { memcpy(esc+o, "&amp;", 5); o += 5; }
            else esc[o++] = c;
        }
        esc[o] = 0; value = esc;
    }
    int is, ie; if (!dom_find_at(b, off, &is, &ie)) return;
    int vlen = 0; while (value[vlen]) vlen++;
    int delta = vlen - (ie - is);
    int active = (g_sw_raw == b->raw);
    int bodyend = b->bodyoff + b->bodylen;
    int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
    if (live_end + delta >= RAW_MAX - 1 || live_end + delta < b->bodyoff) return;
    memmove(b->raw + ie + delta, b->raw + ie, live_end - ie);
    memcpy(b->raw + is, value, vlen);
    b->bodylen += delta;
    if (active) { if (g_sw_pos > ie) g_sw_pos += delta; if (g_sw_base > ie) g_sw_base += delta; }
    b->raw[live_end + delta] = 0;
    parse_html(b, b->raw + b->bodyoff, b->bodylen);
}
static void browser_dom_setattr_at(int off, const char *attr, const char *val) {
    browser_t *b = g_ls_b; if (!b || !attr[0]) return;
    int as, ae; if (!dom_attr_region_at(b, off, &as, &ae)) return;
    char vbuf[256]; int vlen = 0;
    for (int i = 0; val[i] && vlen < (int)sizeof(vbuf) - 1; i++) { char c = val[i]; if (c != '"' && c != '\'') vbuf[vlen++] = c; }
    vbuf[vlen] = 0;
    const char *fv; int fvl;
    int rs, rend; const char *repl; int rlen; char ins[384];
    if (find_attr(b->raw + as, ae - as, attr, &fv, &fvl)) {
        rs = (int)(fv - b->raw); rend = rs + fvl; repl = vbuf; rlen = vlen;
    } else {
        int p = 0; ins[p++] = ' ';
        for (int i = 0; attr[i] && p < 80; i++) { char c = attr[i]; if (c=='"'||c=='\''||c=='='||c==' '||c=='<'||c=='>'||c=='/') continue; ins[p++] = c; }
        ins[p++] = '='; ins[p++] = '"';
        for (int i = 0; i < vlen && p < 380; i++) ins[p++] = vbuf[i];
        ins[p++] = '"'; ins[p] = 0;
        rs = ae; rend = ae; repl = ins; rlen = p;
    }
    int delta = rlen - (rend - rs);
    int active = (g_sw_raw == b->raw);
    int bodyend = b->bodyoff + b->bodylen;
    int live_end = (active && g_sw_pos > bodyend) ? g_sw_pos : bodyend;
    if (live_end + delta >= RAW_MAX - 1 || live_end + delta < b->bodyoff) return;
    memmove(b->raw + rend + delta, b->raw + rend, live_end - rend);
    memcpy(b->raw + rs, repl, rlen);
    b->bodylen += delta;
    if (active) { if (g_sw_pos > rend) g_sw_pos += delta; if (g_sw_base > rend) g_sw_base += delta; }
    b->raw[live_end + delta] = 0;
    parse_html(b, b->raw + b->bodyoff, b->bodylen);
}
static int attr_span(browser_t *b, int as, int ae, const char *attr, int *rs, int *rend) {
    const char *a = b->raw; int nl=0; while(attr[nl]) nl++; if(!nl) return 0;
    for (int i = as; i + nl <= ae; i++) {
        if (i>as && a[i-1]!=' ' && a[i-1]!='\t') continue;
        int m=0; while (m<nl && lc(a[i+m])==lc(attr[m])) m++;
        if (m!=nl) continue;
        int k=i+nl;
        if (k<ae && a[k]!=' ' && a[k]!='\t' && a[k]!='=' && a[k]!='>') continue;
        int start=i; while (start>as && (a[start-1]==' '||a[start-1]=='\t')) start--;
        int e=k; while (e<ae && (a[e]==' '||a[e]=='\t')) e++;
        if (e<ae && a[e]=='=') { e++; while (e<ae && (a[e]==' '||a[e]=='\t')) e++;
            if (e<ae && (a[e]=='"'||a[e]=='\'')) { char q=a[e]; e++; while (e<ae && a[e]!=q) e++; if(e<ae) e++; }
            else { while (e<ae && a[e]!=' ' && a[e]!='\t') e++; } }
        *rs = start; *rend = e; return 1;
    }
    return 0;
}
static void browser_dom_rmattr(const char *id, const char *attr) {
    browser_t *b=g_ls_b; if(!b||!attr[0]) return;
    int as,ae; if(!dom_attr_region(b,id,&as,&ae)) return;
    int rs,rend; if(!attr_span(b,as,ae,attr,&rs,&rend)) return;
    int delta=-(rend-rs);
    int active=(g_sw_raw==b->raw); int bodyend=b->bodyoff+b->bodylen;
    int live_end=(active && g_sw_pos>bodyend)?g_sw_pos:bodyend;
    memmove(b->raw+rs, b->raw+rend, live_end-rend);
    b->bodylen+=delta;
    if(active){ if(g_sw_pos>rend)g_sw_pos+=delta; if(g_sw_base>rend)g_sw_base+=delta; }
    b->raw[live_end+delta]=0;
    parse_html(b,b->raw+b->bodyoff,b->bodylen);
}
static void browser_dom_rmattr_at(int off, const char *attr) {
    browser_t *b=g_ls_b; if(!b||!attr[0]) return;
    int as,ae; if(!dom_attr_region_at(b,off,&as,&ae)) return;
    int rs,rend; if(!attr_span(b,as,ae,attr,&rs,&rend)) return;
    int delta=-(rend-rs);
    int active=(g_sw_raw==b->raw); int bodyend=b->bodyoff+b->bodylen;
    int live_end=(active && g_sw_pos>bodyend)?g_sw_pos:bodyend;
    memmove(b->raw+rs, b->raw+rend, live_end-rend);
    b->bodylen+=delta;
    if(active){ if(g_sw_pos>rend)g_sw_pos+=delta; if(g_sw_base>rend)g_sw_base+=delta; }
    b->raw[live_end+delta]=0;
    parse_html(b,b->raw+b->bodyoff,b->bodylen);
}
static int browser_fetch(const char *url, const char *method, const char *ctype, const char *reqbody, char *out, int outmax, int *status) {
    if (!url || outmax <= 0) return -1;
    char cur[URL_MAX];
    int urll = (int)strlen(url);
    if (!(g_ls_b && g_ls_b->url[0] && resolve_img_url(g_ls_b->url, url, urll, cur, sizeof(cur))))
        { int i=0; while (url[i] && i<URL_MAX-1) { cur[i]=url[i]; i++; } cur[i]=0; }
    int is_post = method && (method[0]=='P' || method[0]=='p');
    int reqlen = is_post && reqbody ? (int)strlen(reqbody) : 0;
    char *raw = kmalloc(RAW_MAX);
    if (!raw) return -1;
    for (int hop = 0; hop < 6; hop++) {
        char host[96];
        const char *path = url_split(cur, host, sizeof(host));
        int https = startsw(cur, "https://");
        int n;
        if (is_post)
            n = https ? tls_post(host, path, ctype, reqbody, reqlen, (uint8_t *)raw, RAW_MAX - 1, (uint32_t)timer_ticks())
                      : http_post(host, path, ctype, reqbody, reqlen, raw, RAW_MAX - 1);
        else
            n = https ? tls_get(host, path, (uint8_t *)raw, RAW_MAX - 1, (uint32_t)timer_ticks())
                      : http_get(host, path, raw, RAW_MAX - 1);
        if (n <= 0) { kfree(raw); return -1; }
        raw[n] = 0;
        int st = 0;
        { const char *sp = raw; while (*sp && *sp != ' ') sp++; while (*sp == ' ') sp++;
          for (int d = 0; d < 3 && sp[d] >= '0' && sp[d] <= '9'; d++) st = st*10 + (sp[d]-'0'); }
        if (st >= 300 && st < 400 && hop < 5) {
            char loc[URL_MAX], next[URL_MAX];
            if (http_find_loc(raw, n, loc, sizeof(loc)) && resolve_img_url(cur, loc, (int)strlen(loc), next, sizeof(next))) {
                int i=0; while (next[i] && i<URL_MAX-1) { cur[i]=next[i]; i++; } cur[i]=0;
                is_post = 0; reqlen = 0; reqbody = 0;
                continue;
            }
        }
        *status = st ? st : 200;
        const char *body = raw; int j;
        for (j = 0; j+1 < n; j++) {
            if (j+3 < n && raw[j]=='\r' && raw[j+1]=='\n' && raw[j+2]=='\r' && raw[j+3]=='\n') { body = raw+j+4; break; }
            if (raw[j]=='\n' && raw[j+1]=='\n') { body = raw+j+2; break; }
        }
        int blen = n - (int)(body - raw);
        if (blen < 0) blen = 0;
        if (blen > outmax) blen = outmax;
        memcpy(out, body, (unsigned long)blen);
        kfree(raw);
        return blen;
    }
    kfree(raw);
    return -1;
}

static int browser_eventsource(const char *url, char *out, int outmax, int *status) {
    if (!url || outmax <= 0) return -1;
    char cur[URL_MAX];
    int urll = (int)strlen(url);
    if (!(g_ls_b && g_ls_b->url[0] && resolve_img_url(g_ls_b->url, url, urll, cur, sizeof(cur))))
        { int i=0; while (url[i] && i<URL_MAX-1) { cur[i]=url[i]; i++; } cur[i]=0; }
    char *raw = kmalloc(RAW_MAX);
    if (!raw) return -1;
    int n = 0;
    for (int hop = 0; hop < 6; hop++) {
        char host[96];
        const char *path = url_split(cur, host, sizeof(host));
        int https = startsw(cur, "https://");
        n = https ? tls_get_sse(host, path, (uint8_t *)raw, RAW_MAX - 1, (uint32_t)timer_ticks())
                  : http_get_sse(host, path, raw, RAW_MAX - 1);
        if (n <= 0) { kfree(raw); return -1; }
        raw[n] = 0;
        int st = 0;
        { const char *sp = raw; while (*sp && *sp != ' ') sp++; while (*sp == ' ') sp++;
          for (int d = 0; d < 3 && sp[d] >= '0' && sp[d] <= '9'; d++) st = st*10 + (sp[d]-'0'); }
        if (st >= 300 && st < 400 && hop < 5) {
            char loc[URL_MAX], next[URL_MAX];
            if (http_find_loc(raw, n, loc, sizeof(loc)) && resolve_img_url(cur, loc, (int)strlen(loc), next, sizeof(next))) {
                int i=0; while (next[i] && i<URL_MAX-1) { cur[i]=next[i]; i++; } cur[i]=0;
                continue;
            }
        }
        *status = st ? st : 200;
        break;
    }
    if (n <= 0) { kfree(raw); return -1; }
    int bodyoff = 0;
    for (int j = 0; j + 1 < n; j++) {
        if (j+3 < n && raw[j]=='\r' && raw[j+1]=='\n' && raw[j+2]=='\r' && raw[j+3]=='\n') { bodyoff = j+4; break; }
        if (raw[j]=='\n' && raw[j+1]=='\n') { bodyoff = j+2; break; }
    }
    int p = 0; int i = bodyoff;
    while (i < n) {
        int ls = i;
        while (i < n && raw[i] != '\n') i++;
        int le = i;
        if (i < n) i++;
        int len = le - ls;
        if (len > 0 && raw[le-1] == '\r') len--;
        if (len == 0) break;
        if (len >= 5 && raw[ls]=='d'&&raw[ls+1]=='a'&&raw[ls+2]=='t'&&raw[ls+3]=='a'&&raw[ls+4]==':') {
            int vend = ls + len;
            int vs = ls + 5; if (vs < vend && raw[vs] == ' ') vs++;
            if (p > 0 && p < outmax) out[p++] = '\n';
            for (int k = vs; k < vend && p < outmax; k++) out[p++] = raw[k];
        }
    }
    if (p > outmax) p = outmax;
    kfree(raw);
    return p;
}
static int browser_get_title(char *out, int max) {
    browser_t *b = g_ls_b; if (max) out[0] = 0; if (!b) return 0;
    const char *t = b->title_js_set ? b->title_js : b->title;
    int i = 0; while (t[i] && i < max - 1) { out[i] = t[i]; i++; } out[i] = 0; return 1;
}
static void browser_set_title(const char *v) {
    browser_t *b = g_ls_b; if (!b) return;
    int i = 0; while (v[i] && i < 63) { b->title_js[i] = v[i]; i++; } b->title_js[i] = 0;
    b->title_js_set = 1;
}
static void js_bind_storage(browser_t *b){ g_ls_b=b; js_set_storage(browser_ls_get, browser_ls_set, browser_ls_remove, browser_ls_clear); js_set_title(browser_get_title, browser_set_title); js_set_dom(browser_dom_get, browser_dom_set); js_set_dom_attr(browser_dom_getattr, browser_dom_setattr); js_set_dom_pos(browser_dom_get_at, browser_dom_set_at, browser_dom_getattr_at, browser_dom_setattr_at, browser_dom_query); js_set_dom_match(browser_dom_matches, browser_dom_matches_at, browser_dom_closest, browser_dom_closest_at); js_set_dom_rmattr(browser_dom_rmattr, browser_dom_rmattr_at); js_set_dom_children(browser_dom_children, browser_dom_children_at, browser_dom_parent, browser_dom_parent_at, browser_dom_sibling, browser_dom_sibling_at); js_set_dom_tag(browser_dom_tag, browser_dom_tag_at); js_set_location(b->url); js_set_fetch(browser_fetch); js_set_eventsource(browser_eventsource); js_set_websocket(ws_open, ws_exchange); js_set_canvas(browser_canvas_op); }
static void run_page_scripts(browser_t *b, int bodyoff, int bodylen) {
    static char jsout[2048];
    int appendpos = bodyoff + bodylen;
    if (appendpos >= RAW_MAX - 1) return;
    g_sw_raw = b->raw; g_sw_pos = appendpos; g_sw_base = appendpos; g_sw_max = RAW_MAX;
    js_bind_storage(b);
    js_page_load(b->scripts, jsout, sizeof(jsout), script_write_cb);
    int written = g_sw_pos - g_sw_base;
    g_sw_raw = 0;
    if (jsout[0]) kprintf("[js] %s\n", jsout);
    if (written > 0)
        parse_html(b, b->raw + bodyoff, bodylen + written);
}

static void run_js_handler(browser_t *b, const char *code) {
    static char jsout[2048];
    int saved_sel = b->sel;
    int appendpos = b->bodyoff + b->bodylen;
    if (appendpos >= RAW_MAX - 1) return;
    g_sw_raw = b->raw; g_sw_pos = appendpos; g_sw_base = appendpos; g_sw_max = RAW_MAX;
    js_bind_storage(b);
    js_page_event(code, jsout, sizeof(jsout), script_write_cb);
    int written = g_sw_pos - g_sw_base;
    g_sw_raw = 0;
    if (jsout[0]) kprintf("[js] %s\n", jsout);
    if (written > 0) { b->bodylen += written; parse_html(b, b->raw + b->bodyoff, b->bodylen); }
    if (saved_sel != NO_LINK && saved_sel < b->nlink) b->sel = saved_sel;
}
static void run_js_event(browser_t *b, const char *id, const char *type) {
    static char jsout[2048];
    int saved_sel = b->sel;
    int appendpos = b->bodyoff + b->bodylen;
    if (appendpos >= RAW_MAX - 1) return;
    g_sw_raw = b->raw; g_sw_pos = appendpos; g_sw_base = appendpos; g_sw_max = RAW_MAX;
    js_bind_storage(b);
    js_fire_event(id, type, jsout, sizeof(jsout), script_write_cb);
    int written = g_sw_pos - g_sw_base;
    g_sw_raw = 0;
    if (jsout[0]) kprintf("[js] %s\n", jsout);
    if (written > 0) { b->bodylen += written; parse_html(b, b->raw + b->bodyoff, b->bodylen); }
    if (saved_sel != NO_LINK && saved_sel < b->nlink) b->sel = saved_sel;
}
static int fire_handler(browser_t *b, const char *id, const char *attr) {
    int as, ae;
    if (dom_attr_region(b, id, &as, &ae)) {
        const char *oc; int ocl;
        if (find_attr(b->raw + as, ae - as, attr, &oc, &ocl) && ocl > 0) {
            char code[1024]; int n = ocl; if (n > (int)sizeof(code) - 1) n = (int)sizeof(code) - 1;
            for (int i = 0; i < n; i++) code[i] = oc[i];
            code[n] = 0;
            run_js_handler(b, code);
            return 1;
        }
    }
    {
        static char jsout[2048];
        int saved_sel = b->sel;
        int appendpos = b->bodyoff + b->bodylen;
        if (appendpos >= RAW_MAX - 1) return 0;
        g_sw_raw = b->raw; g_sw_pos = appendpos; g_sw_base = appendpos; g_sw_max = RAW_MAX;
        js_bind_storage(b);
        int ran = js_fire_event(id, attr + 2, jsout, sizeof(jsout), script_write_cb);
        int written = g_sw_pos - g_sw_base;
        g_sw_raw = 0;
        if (jsout[0]) kprintf("[js] %s\n", jsout);
        if (written > 0) b->bodylen += written;
        if (ran || written > 0) parse_html(b, b->raw + b->bodyoff, b->bodylen);
        if (saved_sel != NO_LINK && saved_sel < b->nlink) b->sel = saved_sel;
        return ran;
    }
}
static int fire_onchange(browser_t *b, const char *id) { return fire_handler(b, id, "onchange"); }

static void parse_text(browser_t *b, const char *t, int len) {
    drop_image(b);
    drop_image_slots(b);
    b->textlen = b->ntok = b->hreflen = b->nlink = 0; b->title[0] = 0;
    b->sel = NO_LINK; b->curcolor = 0;
    memset(b->linky, 0xFF, sizeof(b->linky));
    int wstart = -1, nl = 0;
    for (int i = 0; i < len; i++) {
        char c = t[i];
        if (c == '\r') continue;
        if (c == '\n') {
            if (wstart >= 0) { emit_word(b, wstart, STY_NORMAL, NO_LINK); wstart = -1; }
            emit_break(b, ++nl >= 2 ? TK_PARA : TK_BREAK);
            continue;
        }
        if (c == ' ' || c == '\t') {
            if (wstart >= 0) { emit_word(b, wstart, STY_NORMAL, NO_LINK); wstart = -1; }
            continue;
        }
        nl = 0;
        if (b->textlen < TEXT_MAX - 1) {
            if (wstart < 0) wstart = b->textlen;
            b->text[b->textlen++] = c;
        }
    }
    if (wstart >= 0) emit_word(b, wstart, STY_NORMAL, NO_LINK);
}

static void set_status(browser_t *b, const char *s) {
    int i = 0; while (s[i] && i < 39) { b->status[i] = s[i]; i++; } b->status[i] = 0;
}

#ifdef BROWSER_RING3
static inline uint64_t irq_save(void) { return 0; }
static inline void irq_restore(uint64_t f) { (void)f; }
#else
static inline uint64_t irq_save(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory"); return f;
}
static inline void irq_restore(uint64_t f) {
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
#endif

static volatile browser_t *g_req;
static volatile int        g_busy;
static task_t             *g_worker;

static void free_buffers(browser_t *b) {
    if (b->framebuf) kfree(b->framebuf);
    else if (b->img) kfree(b->img);
    for (int i = 0; i < b->nimg; i++) if (b->imgs[i]) kfree(b->imgs[i]);
    drop_remote_imgs(b);
    kfree(b->lrec); kfree(b->wrec); kfree(b->links); kfree(b->hrefs);
    kfree(b->scripts);
    kfree(b->toks); kfree(b->text); kfree(b->raw); kfree(b);
}

static int claim_fetch(browser_t *b) {
    uint64_t f = irq_save();
    if (g_busy || g_req) { irq_restore(f); return 0; }
    b->need_parse = 0; b->loading = 1; g_req = b;
    irq_restore(f);
    return 1;
}

static void collect_remote_imgs(browser_t *b) {
    b->n_rimg = 0;
    if (!b->raw || b->rawlen <= 0) return;
    const char *h = b->raw;
    int len = b->rawlen;
    for (int i = 0; i + 4 < len && b->n_rimg < REMOTE_IMG_MAX; i++) {
        if (b->closed) return;
        if (h[i] != '<') continue;
        if (lc(h[i+1]) != 'i' || lc(h[i+2]) != 'm' || lc(h[i+3]) != 'g') continue;
        if (h[i+4] != ' ' && h[i+4] != '\t' && h[i+4] != '\n' && h[i+4] != '\r' && h[i+4] != '/' && h[i+4] != '>') continue;
        int as = i + 4, ae = as;
        { char q = 0;
          while (ae < len) { char ac = h[ae];
              if (q) { if (ac == q) q = 0; }
              else if (ac=='"' || ac=='\'') q = ac;
              else if (ac=='>') break;
              ae++; } }
        if (ae >= len) break;
        const char *src; int srcl;
        if (img_src_attr(h + as, ae - as, &src, &srcl) && srcl > 0 && srcl <= 95) {
            int pe = srcl; for (int x = 0; x < srcl; x++) if (src[x] == '?') { pe = x; break; }
            int unsup = 0;
            if (pe >= 4) { const char *e = src + pe - 4;
                if (e[0]=='.' && lc(e[1])=='i'&&lc(e[2])=='c'&&lc(e[3])=='o') unsup = 1; }
            if (!unsup && pe >= 5) { const char *e = src + pe - 5;
                if (e[0]=='.' && lc(e[1])=='a'&&lc(e[2])=='v'&&lc(e[3])=='i'&&lc(e[4])=='f') unsup = 1; }
            if (unsup) { i = ae; continue; }
            int dup = 0;
            for (int k = 0; k < b->n_rimg; k++) {
                int m = 1;
                for (int j = 0; j < srcl; j++) { if (b->rimg_src[k][j] != src[j]) { m = 0; break; } }
                if (m && b->rimg_src[k][srcl] == 0) { dup = 1; break; }
            }
            if (!dup) {
                char url[URL_MAX];
                if (resolve_img_url(b->url, src, srcl, url, sizeof(url))) {
                    int k = b->n_rimg;
                    char host[96];
                    const char *path = url_split(url, host, sizeof(host));
                    int https = startsw(url, "https://");
                    uint8_t *scratch = kmalloc(IMG_READ_MAX);
                    if (scratch) {
                        int n = https
                            ? tls_get(host, path, scratch, IMG_READ_MAX - 1, (uint32_t)timer_ticks())
                            : http_get(host, path, (char *)scratch, IMG_READ_MAX - 1);
                        if (n > 0) {
                            int bo = 0;
                            for (int x = 0; x + 3 < n; x++)
                                if (scratch[x]=='\r'&&scratch[x+1]=='\n'&&scratch[x+2]=='\r'&&scratch[x+3]=='\n') { bo = x + 4; break; }
                            int blen = n - bo;
                            if (bo > 0 && http_is_chunked((const char *)scratch, bo))
                                blen = http_dechunk((char *)scratch + bo, blen, IMG_READ_MAX);
                            if (blen > 0) {
                                uint8_t *data = kmalloc((unsigned long)blen);
                                if (data) {
                                    memcpy(data, scratch + bo, (unsigned long)blen);
                                    for (int j = 0; j < srcl; j++) b->rimg_src[k][j] = src[j];
                                    b->rimg_src[k][srcl] = 0;
                                    b->rimg_data[k] = data;
                                    b->rimg_len[k]  = blen;
                                    b->n_rimg++;
                                }
                            }
                        }
                        kfree(scratch);
                    }
                }
            }
        }
        i = ae;
    }
}

static void worker_fetch(browser_t *b) {
    drop_remote_imgs(b);
    char host[96];
    const char *path = url_split(b->url, host, sizeof(host));
    int n; int https = startsw(b->url, "https://");
    if (!b->raw)    n = -1;
    else if (https) n = tls_get(host, path, (uint8_t *)b->raw, RAW_MAX - 1, (uint32_t)timer_ticks());
    else            n = http_get(host, path, b->raw, RAW_MAX - 1);
    b->cert_status = https ? tls_cert_status() : -2;
    b->chain_ok = https ? tls_chain_anchored() : 0;
    b->host_match = https ? tls_host_match() : -2;
    b->cert_cn[0] = b->cert_expiry[0] = 0;
    if (https && n > 0) {
        const char *cn = tls_leaf_cn(), *ex = tls_leaf_expiry();
        int k = 0; while (cn[k] && k < (int)sizeof(b->cert_cn)-1) { b->cert_cn[k] = cn[k]; k++; } b->cert_cn[k] = 0;
        k = 0; while (ex[k] && k < (int)sizeof(b->cert_expiry)-1) { b->cert_expiry[k] = ex[k]; k++; } b->cert_expiry[k] = 0;
    }
    b->http_n = n;
    if (n > 0) { b->rawlen = n; b->raw[n] = 0; }
    if (n > 0 && !b->closed) collect_remote_imgs(b);
    uint64_t f = irq_save();
    int closed = b->closed;
    if (!closed) { b->need_parse = 1; b->loading = 0; }
    irq_restore(f);
    if (closed) free_buffers(b);
}

static void worker_main(void) {
    for (;;) {
        uint64_t f = irq_save();
        browser_t *b = (browser_t *)g_req;
        if (b) { g_req = NULL; g_busy = 1; }
        irq_restore(f);
        if (b) { worker_fetch(b); g_busy = 0; }
        else timer_wait(2);
    }
}

void browser_init(void) {
    if (!g_worker) {
#ifdef BROWSER_RING3
        g_worker = task_create_stack(worker_main, 0, 0, 256 * 1024);
#else
        uint64_t cr3; __asm__ volatile("mov %%cr3, %0" : "=r"(cr3));
        g_worker = task_create_stack(worker_main, cr3, 0, 256 * 1024);
#endif
    }
}

static void build_home(browser_t *b) {
    char *o = b->raw; int p = 0;
    #define HAPP(s) do { for (const char *q = (s); *q && p < RAW_MAX - 1; q++) o[p++] = *q; } while (0)
    HAPP("<html><head><title>OS-DEV Start</title>"
         "<style> h1 { color: #2C66D6 }  dd { color: #555555 }  "
         ".new { color: #006400; font-weight: bold } </style></head><body>"
         "<h1>OS-DEV Browser</h1>"
         "<p>Press <b>?</b> (or Ctrl-F to find) for keyboard shortcuts.</p>"
         "<p class=\"new\">This very page is rendered + styled by the from-scratch HTML/CSS engine. "
         "The OS runs <b>id Software's DOOM and Quake</b> as windowed apps (with sound), plus thirty-odd "
         "more &mdash; a piano, a music jukebox, a maze, a Mandelbrot explorer, an ASCII paint, a text "
         "adventure, a typing test, Simon, tic-tac-toe against an unbeatable AI, and Blackjack.</p>"
         "<p>A from-scratch browser on a from-scratch OS, now over <b>real HTTPS</b> "
         "(a from-scratch TLS 1.3 client). Some pages that work:</p><dl>"
         "<dt><a href=\"https://text.npr.org\">https://text.npr.org</a></dt><dd>a LIVE news site over HTTPS &mdash; real headlines you can click</dd>"
         "<dt><a href=\"https://danluu.com\">https://danluu.com</a></dt><dd>a text-rich blog (minimal HTML, renders great)</dd>"
         "<dt><a href=\"https://example.com\">https://example.com</a></dt><dd>the classic example page, over TLS</dd>"
         "<dt><a href=\"https://www.gnu.org\">https://www.gnu.org</a></dt><dd>the GNU project (follow its links too)</dd>"
         "<dt><a href=\"http://example.com\">http://example.com</a></dt><dd>the same page over plain HTTP</dd>"
         "<dt><a href=\"http://info.cern.ch/hypertext/WWW/TheProject.html\">The WWW Project</a></dt>"
         "<dd>the original 1991 page about the World Wide Web</dd>"
         "<dt><a href=\"file:README.TXT\">file:README.TXT</a></dt><dd>a local file on the disk</dd>"
         "<dt><a href=\"file:help.htm\">file:help.htm</a></dt><dd>a built-in <b>help/manual</b> &mdash; apps, shell commands, and keyboard shortcuts (styled by the CSS engine)</dd>"
         "<dt><a href=\"file:index.htm\">Local demos</a></dt><dd>lists, tables, entities, colour, "
         "forms, inline code, and PNG / GIF / JPEG images &mdash; all rendered from scratch</dd>"
         "<dt><a href=\"file:jstest.htm\">file:jstest.htm</a></dt><dd>a page whose content is generated "
         "<b>live by JavaScript</b> (a from-scratch JS interpreter runs its &lt;script&gt;)</dd>"
         "<dt><a href=\"file:jsclick.htm\">file:jsclick.htm</a></dt><dd>links that <b>run JavaScript on click</b> "
         "(a from-scratch JS engine: arrows, JSON, try/catch &mdash; also at the shell: <tt>js</tt>)</dd>"
         "<dt><a href=\"file:anim.gif\">anim.gif</a></dt><dd>an animated GIF; "
         "<a href=\"file:pphoto.jpg\">pphoto.jpg</a> a progressive JPEG; "
         "<a href=\"file:inter.png\">inter.png</a> an interlaced PNG</dd>");

    char bm[512];
    long n = vfs_read("SITES", bm, sizeof(bm) - 1);
    if (n > 0) {
        bm[n] = 0;
        int ls = 0;
        for (int i = 0; i <= (int)n; i++) {
            if (i == (int)n || bm[i] == '\n' || bm[i] == '\r') {
                if (i > ls) {
                    bm[i] = 0;
                    const char *url = bm + ls;
                    HAPP("<dt><a href=\"");
                    if (!startsw(url, "http://") && !startsw(url, "https://") && !startsw(url, "file:"))
                        HAPP("http://");
                    HAPP(url); HAPP("\">"); HAPP(url); HAPP("</a></dt><dd>bookmark</dd>");
                }
                ls = i + 1;
            }
        }
    }

    HAPP("</dl><hr>"
         "<p>This browser renders <b>bold</b> and <i>italic</i> text. Type a host "
         "(or file:NAME) and Enter, or click a link. Keyboard: Tab/n next link, "
         "p previous, Enter to follow, Backspace or &lt; to go back, &gt; forward, s to save, a to bookmark, "
         "\\ to find text. Bookmarks live in a SITES file (one URL per line).</p></body></html>");
    #undef HAPP
    b->bodyoff = 0; b->bodylen = p;
    parse_html(b, b->raw, p);
}

static void drop_image(browser_t *b) {
    if (b->framebuf) { kfree(b->framebuf); b->framebuf = 0; b->nframes = 0; b->img = 0; }
    else if (b->img) { kfree(b->img); }
    b->img = 0;
}

static void drop_image_slots(browser_t *b) {
    for (int i = 0; i < b->nimg; i++) { if (b->imgs[i]) kfree(b->imgs[i]); b->imgs[i] = 0; }
    b->nimg = 0;
    b->n_canv = 0;
}

static void drop_remote_imgs(browser_t *b) {
    for (int k = 0; k < REMOTE_IMG_MAX; k++) {
        if (b->rimg_data[k]) { kfree(b->rimg_data[k]); b->rimg_data[k] = 0; }
        b->rimg_len[k] = 0;
        b->rimg_src[k][0] = 0;
    }
    b->n_rimg = 0;
}

static int b64val(unsigned char c) {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
}

static int b64_decode(const char *in, int inlen, uint8_t *out, int cap) {
    unsigned acc = 0;
    int nbits = 0, op = 0;
    for (int i = 0; i < inlen; i++) {
        unsigned char c = (unsigned char)in[i];
        if (c == '\n' || c == '\r' || c == ' ' || c == '\t') continue;
        if (c == '=') break;
        int v = b64val(c);
        if (v < 0) break;
        acc = (acc << 6) | (unsigned)v;
        nbits += 6;
        if (nbits >= 8) {
            nbits -= 8;
            if (op >= cap) return -1;
            out[op++] = (uint8_t)((acc >> nbits) & 0xff);
        }
    }
    return op;
}

static int try_image(browser_t *b, const uint8_t *data, int len) {
    if (len >= 13 && data[0]=='G'&&data[1]=='I'&&data[2]=='F'&&data[3]=='8') {
        int W = data[6] | (data[7]<<8), H = data[8] | (data[9]<<8);
        if (W > 0 && H > 0 && W <= 2048 && H <= 2048 && (long)W * H <= 1024*1024) {
            long fsz = (long)W * H * 4;
            int maxf = 64;
            while (maxf > 1 && fsz * maxf > 8L*1024*1024) maxf--;
            uint8_t *frames = kmalloc((unsigned long)(fsz * maxf));
            uint8_t *scr    = kmalloc((unsigned long)(fsz + (long)W * H));
            if (frames && scr) {
                int w, h, nf = gif_decode_anim(data, len, frames, (int)(fsz * maxf),
                                               scr, (int)(fsz + (long)W * H), &w, &h,
                                               b->framedelay, maxf);
                kfree(scr);
                if (nf >= 1) {
                    drop_image(b); drop_image_slots(b);
                    b->framebuf = frames; b->nframes = nf; b->curframe = 0;
                    b->frametick = timer_ticks();
                    b->img = frames; b->imgw = w; b->imgh = h;
                    b->ntok = 0; b->nlrec = 0; b->sel = NO_LINK; b->find_tok = -1; b->scroll = 0;
                    return 1;
                }
                kfree(frames);
            } else { if (frames) kfree(frames); if (scr) kfree(scr); }
        }
    }
    int ow, oh;
    uint8_t *rgba = decode_image(data, len, &ow, &oh);
    if (!rgba) return 0;
    drop_image(b);
    drop_image_slots(b);
    b->img = rgba; b->imgw = ow; b->imgh = oh;
    b->ntok = 0; b->nlrec = 0; b->sel = NO_LINK; b->find_tok = -1; b->scroll = 0;
    return 1;
}

static int decode_bytes_to_slot(browser_t *b, const uint8_t *data, int len) {
    if (b->nimg >= IMG_SLOTS) return -1;
    if (!data || len <= 0) return -1;
    int ow, oh;
    uint8_t *rgba = decode_image(data, len, &ow, &oh);
    if (!rgba) return -1;
    int s = b->nimg++;
    b->imgs[s] = rgba; b->imgsw[s] = ow; b->imgsh[s] = oh;
    return s;
}

static int canvas_new_slot(browser_t *b, int cw, int ch) {
    if (b->nimg >= IMG_SLOTS || cw <= 0 || ch <= 0) return -1;
    uint8_t *px = kmalloc((long)cw * ch * 4);
    if (!px) return -1;
    for (long i = 0; i < (long)cw * ch * 4; i++) px[i] = 0xFF;
    int s = b->nimg++;
    b->imgs[s] = px; b->imgsw[s] = cw; b->imgsh[s] = ch;
    return s;
}
static void browser_canvas_op(const char *id, int op, int a, int by, int c, int d, const char *color, const char *text, int lw) {
    browser_t *b = g_ls_b; if (!b || !id) return;
    if (lw < 1) lw = 1; if (lw > 40) lw = 40;
    int slot = -1;
    for (int i = 0; i < b->n_canv; i++) {
        const char *ci = b->canv_id[i]; int j = 0;
        while (ci[j] && id[j] && ci[j] == id[j]) j++;
        if (!ci[j] && !id[j]) { slot = b->canv_slot[i]; break; }
    }
    if (slot < 0 || slot >= b->nimg || !b->imgs[slot]) return;
    int cw = b->imgsw[slot], chh = b->imgsh[slot];
    uint8_t *px = b->imgs[slot];
    uint32_t col = (op == 2) ? 0xFFFFFFu : (color ? parse_color(color, (int)strlen(color)) : 0);
    uint8_t R = (uint8_t)((col >> 16) & 0xFF), G = (uint8_t)((col >> 8) & 0xFF), B = (uint8_t)(col & 0xFF);
    #define CVPX(X,Y) do { int _x=(X),_y=(Y); if(_x>=0&&_x<cw&&_y>=0&&_y<chh){ uint8_t*_p=px+((long)_y*cw+_x)*4; _p[0]=R;_p[1]=G;_p[2]=B;_p[3]=0xFF; } } while(0)
    #define PEN(X,Y)  do { if (lw <= 1) CVPX((X),(Y)); else { int _h=lw/2; for(int _py=-_h;_py<=lw-1-_h;_py++) for(int _px=-_h;_px<=lw-1-_h;_px++) CVPX((X)+_px,(Y)+_py); } } while(0)
    if (op == 0 || op == 2) {
        int x0=a<0?0:a, y0=by<0?0:by, x1=a+c, y1=by+d; if(x1>cw)x1=cw; if(y1>chh)y1=chh;
        for (int yy=y0; yy<y1; yy++) for (int xx=x0; xx<x1; xx++) CVPX(xx,yy);
    } else if (op == 1) {
        int x1=a+c-1, y1=by+d-1;
        for (int xx=a; xx<=x1; xx++) { PEN(xx,by); PEN(xx,y1); }
        for (int yy=by; yy<=y1; yy++) { PEN(a,yy); PEN(x1,yy); }
    } else if (op == 3) {
        int x0=a,y0=by,x1=c,y1=d, dx=x1-x0, dy=y1-y0;
        int adx=dx<0?-dx:dx, ady=dy<0?-dy:dy, sx=dx<0?-1:1, sy=dy<0?-1:1, err=(adx>ady?adx:-ady)/2;
        for (;;) { PEN(x0,y0); if(x0==x1&&y0==y1) break; int e2=err; if(e2>-adx){err-=ady;x0+=sx;} if(e2<ady){err+=adx;y0+=sy;} }
    } else if (op == 4 && text) {
        int pen = a;
        for (const char *t = text; *t; t++) {
            unsigned char uc = (unsigned char)*t;
            const unsigned char *g = font_row(uc);
            for (int row = 0; row < 16; row++) { unsigned char bits = g[row]; int yy = by - 13 + row;
                for (int col = 0; col < 8; col++) if (bits & (0x80 >> col)) CVPX(pen + col, yy); }
            pen += 8;
        }
    } else if (op == 5) {
        int ccx=a, ccy=by, r=c<0?-c:c, xx=r, yy=0, e2=1-r;
        while (xx >= yy) {
            PEN(ccx+xx,ccy+yy); PEN(ccx-xx,ccy+yy); PEN(ccx+xx,ccy-yy); PEN(ccx-xx,ccy-yy);
            PEN(ccx+yy,ccy+xx); PEN(ccx-yy,ccy+xx); PEN(ccx+yy,ccy-xx); PEN(ccx-yy,ccy-xx);
            yy++; if (e2 < 0) e2 += 2*yy+1; else { xx--; e2 += 2*(yy-xx)+1; }
        }
    }
    #undef PEN
    #undef CVPX
}

static int decode_local_to_slot(browser_t *b, const char *path) {
    if (b->nimg >= IMG_SLOTS) return -1;
    uint8_t *buf = kmalloc(IMG_READ_MAX);
    if (!buf) return -1;
    long n = vfs_read(path, buf, IMG_READ_MAX);
    if (n <= 0) { kfree(buf); return -1; }
    int s = decode_bytes_to_slot(b, buf, (int)n);
    kfree(buf);
    return s;
}

#include "mdconv.h"

static int url_ends(const char *u, const char *ext) {
    int lu = 0; while (u[lu]) lu++;
    int le = 0; while (ext[le]) le++;
    if (lu < le) return 0;
    for (int i = 0; i < le; i++) {
        char a = u[lu - le + i], b = ext[i];
        if (a >= 'A' && a <= 'Z') a += 32;
        if (b >= 'A' && b <= 'Z') b += 32;
        if (a != b) return 0;
    }
    return 1;
}

static void browser_navigate(browser_t *b) {
    if (!b->raw || !b->text || !b->toks) return;
    b->bodyoff = 0; b->bodylen = 0;
    b->ls_n = 0;
    b->in_n = 0; b->focus_id[0] = 0;
    b->title_js_set = 0;
    b->form_action[0] = 0;
    js_page_reset();
    memset(b->det_open, 0xFF, sizeof(b->det_open));
    if (!b->is_back) b->fwdn = 0;

    if (streqs(b->url, "home") || !b->url[0]) {
        if (b->loading) { set_status(b, "busy, retry"); return; }
        drop_remote_imgs(b);
        if (!b->is_back && b->cur[0] && !streqs(b->cur, "home") && b->histn < 16)
            copy_url(b->hist[b->histn++], b->cur);
        b->is_back = 0; copy_url(b->url, "home"); copy_url(b->cur, "home");
        b->want = 0; b->scroll = 0;
        build_home(b);
        set_status(b, "home");
        return;
    }

    if (startsw(b->url, "file:")) {
        if (b->loading) { set_status(b, "busy, retry"); return; }
        drop_remote_imgs(b);
        if (!b->is_back && b->cur[0] && !streqs(b->cur, b->url) && b->histn < 16)
            copy_url(b->hist[b->histn++], b->cur);
        b->is_back = 0; copy_url(b->cur, b->url);
        b->want = 0; b->scroll = 0;
        uint8_t *big = kmalloc(LOCAL_IMG_MAX);
        if (big) {
            long bn = vfs_read(b->url + 5, big, LOCAL_IMG_MAX);
            if (bn < 0) { kfree(big); b->ntok = 0; set_status(b, "file not found"); return; }
            if (try_image(b, big, (int)bn)) { kfree(big); set_status(b, "image"); return; }
            if (url_ends(b->url, ".md")) {
                int hlen = md_to_html((const char *)big, (int)bn, b->raw, RAW_MAX - 1);
                kfree(big);
                b->raw[hlen] = 0; b->rawlen = hlen;
                b->bodyoff = 0; b->bodylen = hlen;
                parse_html(b, b->raw, hlen);
                set_status(b, "markdown");
                return;
            }
            if (url_ends(b->url, ".csv")) {
                int hlen = csv_to_html((const char *)big, (int)bn, b->raw, RAW_MAX - 1);
                kfree(big);
                b->raw[hlen] = 0; b->rawlen = hlen;
                b->bodyoff = 0; b->bodylen = hlen;
                parse_html(b, b->raw, hlen);
                set_status(b, "csv");
                return;
            }
            long cp = bn < RAW_MAX - 1 ? bn : RAW_MAX - 1;
            memcpy(b->raw, big, (size_t)cp);
            kfree(big);
            b->raw[cp] = 0; b->rawlen = (int)cp;
        } else {
            long n0 = vfs_read(b->url + 5, b->raw, RAW_MAX - 1);
            if (n0 < 0) { b->ntok = 0; set_status(b, "file not found"); return; }
            b->raw[n0] = 0; b->rawlen = (int)n0;
            if (try_image(b, (const uint8_t *)b->raw, (int)n0)) { set_status(b, "image"); return; }
        }
        if (b->rawlen >= 3 && (unsigned char)b->raw[0] == 0xEF
                           && (unsigned char)b->raw[1] == 0xBB
                           && (unsigned char)b->raw[2] == 0xBF) {
            memmove(b->raw, b->raw + 3, (size_t)(b->rawlen - 3) + 1);
            b->rawlen -= 3;
        }
        long n = b->rawlen;
        const char *q = b->raw; while (*q == ' ' || *q == '\n' || *q == '\r' || *q == '\t') q++;
        if (*q == '<') { b->bodyoff = 0; b->bodylen = (int)n; parse_html(b, b->raw, (int)n);
                         if (b->scriptlen > 0) run_page_scripts(b, 0, (int)n); }
        else           parse_text(b, b->raw, (int)n);
        set_status(b, "local file");
        return;
    }

    if (!claim_fetch(b)) { b->want = 1; set_status(b, "queued..."); return; }
    b->want = 0;
    if (!b->is_back && b->cur[0] && !streqs(b->cur, b->url) && b->histn < 16)
        copy_url(b->hist[b->histn++], b->cur);
    b->is_back = 0;
    copy_url(b->cur, b->url);
    b->ntok = 0; b->nlrec = 0; b->scroll = 0;
    set_status(b, "loading...");
}

void browser_back(browser_t *b) {
    if (!b || b->histn <= 0) return;
    int pushed = (b->cur[0] && b->fwdn < 16);
    if (pushed) copy_url(b->fwd[b->fwdn++], b->cur);
    const char *dest = b->hist[b->histn - 1];

    if (streqs(dest, "home") || !dest[0] || startsw(dest, "file:")) {
        uint64_t f = irq_save();
        if (g_busy || g_req) { irq_restore(f); if (pushed) b->fwdn--; return; }
        b->loading = 0;
        irq_restore(f);
        b->histn--;
        copy_url(b->url, dest);
        b->is_back = 1;
        browser_navigate(b);
        return;
    }

    copy_url(b->url, dest);
    if (!claim_fetch(b)) { copy_url(b->url, b->cur); if (pushed) b->fwdn--; return; }
    b->histn--;
    b->is_back = 0;
    js_page_reset();
    copy_url(b->cur, b->url);
    b->ntok = 0; b->nlrec = 0; b->scroll = 0;
    set_status(b, "loading...");
}

void browser_forward(browser_t *b) {
    if (!b || b->fwdn <= 0) return;
    const char *dest = b->fwd[b->fwdn - 1];
    int pushed = (b->cur[0] && b->histn < 16);
    if (pushed) copy_url(b->hist[b->histn++], b->cur);

    if (streqs(dest, "home") || !dest[0] || startsw(dest, "file:")) {
        uint64_t f = irq_save();
        if (g_busy || g_req) { irq_restore(f); if (pushed) b->histn--; return; }
        b->loading = 0;
        irq_restore(f);
        b->fwdn--;
        copy_url(b->url, dest);
        b->is_back = 1;
        browser_navigate(b);
        return;
    }

    copy_url(b->url, dest);
    if (!claim_fetch(b)) { copy_url(b->url, b->cur); if (pushed) b->histn--; return; }
    b->fwdn--;
    b->is_back = 0;
    js_page_reset();
    copy_url(b->cur, b->url);
    b->ntok = 0; b->nlrec = 0; b->scroll = 0;
    set_status(b, "loading...");
}

void browser_go(browser_t *b, const char *url) {
    if (!b || !url) return;
    copy_url(b->url, url);
    browser_navigate(b);
}

static void goto_href(browser_t *b, const char *href, int suppress_push);
static int tok_matches(browser_t *b, tok_t *tk);

int browser_poll(browser_t *b) {
    int changed = 0;
    if (b->framebuf && b->nframes > 1) {
        uint64_t now = timer_ticks();
        int d = b->framedelay[b->curframe];
        if (d < 2) d = 10;
        if (now - b->frametick >= (uint64_t)d) {
            b->curframe = (b->curframe + 1) % b->nframes;
            b->img = b->framebuf + (long)b->curframe * b->imgw * b->imgh * 4;
            b->frametick = now;
            changed = 1;
        }
    }
    if (b->want && !b->loading) { browser_navigate(b); changed = 1; }
    if (!b->need_parse) return changed;
    b->need_parse = 0;
    int n = b->http_n;
    if (n <= 0) {
        b->ntok = 0; b->redirects = 0;
        if (b->raw) {
            int p = 0; char *o = b->raw;
            const char *e1 = "<h2>Could not load page</h2><p>Could not reach <b>";
            const char *e2 = "</b>.</p><p>Failed at: <b>";
            const char *e3 = "</b></p><p>Check the address and your connection, then try again.</p>";
            for (const char *q = e1;     *q && p < RAW_MAX - 1; q++) o[p++] = *q;
            for (const char *q = b->url; *q && p < RAW_MAX - 1; q++) o[p++] = *q;
            for (const char *q = e2;     *q && p < RAW_MAX - 1; q++) o[p++] = *q;
            for (const char *q = tls_fail_reason(); *q && p < RAW_MAX - 1; q++) o[p++] = *q;
            for (const char *q = e3;     *q && p < RAW_MAX - 1; q++) o[p++] = *q;
            o[p] = 0;
            b->bodyoff = 0; b->bodylen = p;
            parse_html(b, o, p);
        }
        set_status(b, "failed");
        return 1;
    }

    if (n > 12 && b->raw[9] == '3') {
        char loc[URL_MAX];
        if (b->redirects < 5 && http_find_loc(b->raw, n, loc, sizeof(loc))) {
            b->redirects++;
            set_status(b, "redirect...");
            goto_href(b, loc, 1);
            return 1;
        }
    }
    b->redirects = 0;

    int bodyoff = 0;
    for (int i = 0; i + 3 < n; i++)
        if (b->raw[i]=='\r'&&b->raw[i+1]=='\n'&&b->raw[i+2]=='\r'&&b->raw[i+3]=='\n') { bodyoff = i + 4; break; }
    int bodylen = n - bodyoff;
    if (bodyoff > 0 && http_is_chunked(b->raw, bodyoff))
        bodylen = http_dechunk(b->raw + bodyoff, bodylen, RAW_MAX);
    if (try_image(b, (const uint8_t *)(b->raw + bodyoff), bodylen)) {
        set_status(b, "image"); return 1;
    }
    b->bodyoff = bodyoff; b->bodylen = bodylen;
    parse_html(b, b->raw + bodyoff, bodylen);
    if (b->scriptlen > 0) run_page_scripts(b, bodyoff, bodylen);

    char st[40]; int v = n, k = 0, p = 0; char tmp[12];
    if (!v) tmp[k++] = '0'; while (v) { tmp[k++] = '0'+v%10; v/=10; }
    while (k) st[p++] = tmp[--k]; st[p++] = 'b';
    const char *cs = b->chain_ok ? " TLS*"
                   : b->cert_status == 0 ? " TLS+"
                   : b->cert_status == -1 ? " TLS?" : 0;
    if (cs) for (int i = 0; cs[i] && p < 39; i++) st[p++] = cs[i];
    st[p] = 0;
    set_status(b, st);
    return 1;
}

static void collapse_dot_segments(char *path) {
    int plen = 0; while (path[plen] && path[plen] != '?' && path[plen] != '#') plen++;
    char qf[URL_MAX]; int qn = 0; for (int i = plen; path[i] && qn < URL_MAX-1; i++) qf[qn++] = path[i]; qf[qn] = 0;
    char out[URL_MAX]; int op = 0;
    int segstart[64]; int nseg = 0;
    int trail = plen > 0 && path[plen-1] == '/';
    const char *p = path, *pe = path + plen;
    while (p < pe) {
        while (p < pe && *p == '/') p++;
        const char *s = p; while (p < pe && *p != '/') p++;
        int len = (int)(p - s);
        if (len == 0) continue;
        if (len == 1 && s[0] == '.') continue;
        if (len == 2 && s[0] == '.' && s[1] == '.') {
            if (nseg > 0) { nseg--; op = segstart[nseg]; }
            continue;
        }
        if (op + len + 1 >= URL_MAX) break;
        if (nseg < 64) segstart[nseg++] = op;
        out[op++] = '/';
        for (int i = 0; i < len; i++) out[op++] = s[i];
    }
    if (op == 0) out[op++] = '/';
    else if (trail && op < URL_MAX-1) out[op++] = '/';
    for (int i = 0; qf[i] && op < URL_MAX-1; i++) out[op++] = qf[i];
    out[op] = 0;
    int i = 0; while (out[i] && i < URL_MAX-1) { path[i] = out[i]; i++; } path[i] = 0;
}
static void goto_href(browser_t *b, const char *href, int suppress_push) {
    { const char *jp="javascript:"; int isjs=1; for (int k=0;k<11;k++) if (lc(href[k])!=jp[k]) { isjs=0; break; }
      if (isjs) { run_js_handler(b, href + 11); return; } }
    if (href[0] == '#') {
        const char *id = href + 1;
        for (int i = 0; i < b->anc_n; i++)
            if (streqs(b->anc_id[i], id)) {
                int t = b->anc_tok[i];
                if (t < b->ntok) { b->scroll = b->toky[t] - 20; if (b->scroll < 0) b->scroll = 0; }
                return;
            }
        if (!id[0] || streqs(id, "top")) b->scroll = 0;
        return;
    }
    if (startsw(href, "mailto:")) return;

    char newurl[URL_MAX];
    if (startsw(href, "http://") || startsw(href, "https://") || startsw(href, "file:")) {
        int i = 0; while (href[i] && i < URL_MAX-1) { newurl[i] = href[i]; i++; } newurl[i] = 0;
    } else {
        const char *cu = b->url;
        const char *scheme = startsw(cu, "https://") ? "https://" : "http://";
        if (startsw(cu, "http://")) cu += 7; else if (startsw(cu, "https://")) cu += 8;
        char host[96]; int hi = 0; while (cu[hi] && cu[hi] != '/' && hi < 95) { host[hi] = cu[hi]; hi++; } host[hi] = 0;

        int p = 0;
        for (const char *s = scheme; *s && p < URL_MAX-1; s++) newurl[p++] = *s;
        if (href[0] == '/' && href[1] == '/') {
            for (int i = 2; href[i] && p < URL_MAX-1; i++) newurl[p++] = href[i];
            newurl[p] = 0;
            copy_url(b->url, newurl);
            if (suppress_push) b->is_back = 1;
            browser_navigate(b);
            return;
        }
        for (int i = 0; host[i] && p < URL_MAX-1; i++) newurl[p++] = host[i];
        int path_start = p;
        if (href[0] == '/') {
            for (int i = 0; href[i] && p < URL_MAX-1; i++) newurl[p++] = href[i];
        } else if (href[0] == '?') {
            const char *cp = cu + hi;
            if (!cp[0] && p < URL_MAX-1) newurl[p++] = '/';
            for (int i = 0; cp[i] && cp[i] != '?' && cp[i] != '#' && p < URL_MAX-1; i++) newurl[p++] = cp[i];
            for (int i = 0; href[i] && p < URL_MAX-1; i++) newurl[p++] = href[i];
        } else {
            const char *cp = cu + hi;
            int lastslash = 0;
            for (int i = 0; cp[i] && cp[i] != '?' && cp[i] != '#'; i++) if (cp[i] == '/') lastslash = i + 1;
            if (p < URL_MAX-1) newurl[p++] = '/';
            for (int i = 0; i < lastslash && cp[i] && p < URL_MAX-1; i++)
                if (!(i == 0 && cp[0] == '/')) newurl[p++] = cp[i];
            for (int i = 0; href[i] && p < URL_MAX-1; i++) newurl[p++] = href[i];
        }
        newurl[p] = 0;
        collapse_dot_segments(newurl + path_start);
    }
    copy_url(b->url, newurl);
    if (suppress_push) b->is_back = 1;
    browser_navigate(b);
}

static void browser_follow(browser_t *b, int id) {
    if (id == NO_LINK || id >= b->nlink) return;
    int off = b->links[id].off, len = b->links[id].len;
    const char *hp = b->hrefs + off;
    int isin = (len > 6); if (isin) for (int k = 0; k < 6; k++) if (lc(hp[k]) != "input:"[k]) { isin = 0; break; }
    if (isin) {
        int n = len - 6; if (n > 31) n = 31;
        for (int i = 0; i < n; i++) b->focus_id[i] = hp[6 + i];
        b->focus_id[n] = 0;
        if (!in_get(b, b->focus_id)) in_set(b, b->focus_id, "");
        { const char *fv = in_get(b, b->focus_id); b->field_cur = fv ? (int)strlen(fv) : 0; }
        set_status(b, "type into the field, Enter when done");
        parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    int isdet = (len > 4); if (isdet) for (int k = 0; k < 4; k++) if (lc(hp[k]) != "det:"[k]) { isdet = 0; break; }
    if (isdet) {
        int idx = 0; for (int k = 4; k < len; k++) if (hp[k] >= '0' && hp[k] <= '9') idx = idx * 10 + (hp[k] - '0');
        if (idx >= 0 && idx < 16) b->det_open[idx] = b->det_open[idx] ? 0 : 1;
        parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    int ischk = (len > 6); if (ischk) for (int k = 0; k < 6; k++) if (lc(hp[k]) != "check:"[k]) { ischk = 0; break; }
    if (ischk) {
        char cid[32]; int n = len - 6; if (n > 31) n = 31;
        for (int i = 0; i < n; i++) cid[i] = hp[6 + i];
        cid[n] = 0;
        const char *cur = in_get(b, cid);
        int turning_on = !(cur && streqs(cur, "on"));
        in_set(b, cid, turning_on ? "on" : "");
        if (turning_on) {
            int as, ae; const char *tp; int tpl; const char *nm; int nml;
            if (dom_attr_region(b, cid, &as, &ae)
                && find_attr(b->raw + as, ae - as, "type", &tp, &tpl) && attr_eq(tp, tpl, "radio")
                && find_attr(b->raw + as, ae - as, "name", &nm, &nml) && nml > 0) {
                char grp[32]; int gn = nml; if (gn > 31) gn = 31; for (int i = 0; i < gn; i++) grp[i] = nm[i]; grp[gn] = 0;
                int myform = enclosing_form_start(b, as);
                for (int j = 0; j < b->in_n; j++) {
                    if (streqs(b->in_id[j], cid) || !b->in_name[j][0] || !streqs(b->in_name[j], grp)) continue;
                    int as2, ae2;
                    if (dom_attr_region(b, b->in_id[j], &as2, &ae2) && enclosing_form_start(b, as2) == myform) b->in_val[j][0] = 0;
                }
            }
        }
        if (!fire_onchange(b, cid)) parse_html(b, b->raw + b->bodyoff, b->bodylen);
        return;
    }
    int issel = (len > 7); if (issel) for (int k = 0; k < 7; k++) if (lc(hp[k]) != "selcyc:"[k]) { issel = 0; break; }
    if (issel) {
        char sid[32]; int n = len - 7; if (n > 31) n = 31;
        for (int i = 0; i < n; i++) sid[i] = hp[7 + i];
        sid[n] = 0;
        const char *vals = 0;
        for (int s = 0; s < b->sel_n; s++) if (streqs(b->sel_ids[s], sid)) { vals = b->sel_vals[s]; break; }
        if (vals && vals[0]) {
            char items[16][32]; int cnt = 0, sp = 0;
            for (int i = 0; cnt < 16; i++) {
                char c = vals[i];
                if (c == '\n' || c == 0) {
                    int il = i - sp; if (il > 31) il = 31;
                    for (int k = 0; k < il; k++){ items[cnt][k] = vals[sp + k]; } items[cnt][il] = 0;
                    cnt++; sp = i + 1;
                    if (c == 0) break;
                }
            }
            const char *cur = in_get(b, sid);
            int curidx = -1; if (cur) for (int k = 0; k < cnt; k++) if (streqs(items[k], cur)) { curidx = k; break; }
            if (cnt > 0) in_set(b, sid, items[(curidx + 1) % cnt]);
            if (!fire_onchange(b, sid)) parse_html(b, b->raw + b->bodyoff, b->bodylen);
        }
        return;
    }
    int issub = (len > 6); if (issub) for (int k = 0; k < 7; k++) if (lc(hp[k]) != "submit:"[k]) { issub = 0; break; }
    if (issub) {
        int k; int subform = submit_link_form(hp, len, &k);
        char q[URL_MAX]; int p = 0;
        int al = len - k;
        if (al > 0) { for (int i = 0; i < al && p < URL_MAX - 1; i++) q[p++] = hp[k + i]; }
        else { for (int i = 0; b->url[i] && b->url[i] != '?' && p < URL_MAX - 1; i++) q[p++] = b->url[i]; }
        int first = 1;
        for (int f = 0; f < b->in_n; f++) {
            if (!b->in_name[f][0]) continue;
            int asf, aef;
            if (!dom_attr_region(b, b->in_id[f], &asf, &aef) || enclosing_form_start(b, asf) != subform) continue;
            if (p < URL_MAX - 1) q[p++] = first ? '?' : '&';
            first = 0;
            p += url_encode(q + p, URL_MAX - 1 - p, b->in_name[f]);
            if (p < URL_MAX - 1) q[p++] = '=';
            p += url_encode(q + p, URL_MAX - 1 - p, b->in_val[f]);
        }
        q[p] = 0;
        b->focus_id[0] = 0;
        goto_href(b, q, 0);
        return;
    }
    int isjs = (len > 11); if (isjs) for (int k = 0; k < 11; k++) if (lc(hp[k]) != "javascript:"[k]) { isjs = 0; break; }
    if (isjs) {
        static char jsbuf[4096];
        int n = len - 11; if (n > (int)sizeof(jsbuf) - 1) n = (int)sizeof(jsbuf) - 1;
        for (int i = 0; i < n; i++) jsbuf[i] = hp[11 + i];
        jsbuf[n] = 0;
        run_js_handler(b, jsbuf);
        return;
    }
    int isev = (len > 6); if (isev) for (int k = 0; k < 6; k++) if (lc(hp[k]) != "event:"[k]) { isev = 0; break; }
    if (isev) {
        char eid[40]; int n = len - 6; if (n > 39) n = 39;
        for (int i = 0; i < n; i++) eid[i] = hp[6 + i];
        eid[n] = 0;
        run_js_event(b, eid, "click");
        return;
    }
    char href[URL_MAX]; int hl = len; if (hl > URL_MAX - 1) hl = URL_MAX - 1;
    for (int i = 0; i < hl; i++) href[i] = hp[i];
    href[hl] = 0;
    goto_href(b, href, 0);
}

static void put_word(int x, int y, const char *s, int len, uint32_t fg, uint32_t bg, int scale) {
    char w[72]; if (len > 71) len = 71;
    for (int i = 0; i < len; i++) w[i] = s[i]; w[len] = 0;
    if (scale > 1) fb_text(x, y, w, fg, scale);
    else for (int i = 0; i < len; i++) fb_glyph(x + i*GW, y, w[i], fg, bg);
}
static void box(int x, int y, int w, int h, uint32_t c) {
    fb_fill_rect(x, y, w, 1, c); fb_fill_rect(x, y+h-1, w, 1, c);
    fb_fill_rect(x, y, 1, h, c); fb_fill_rect(x+w-1, y, 1, h, c);
}

#define IMG_ROWBUF_MAX 4096
static uint32_t img_rowbuf[IMG_ROWBUF_MAX];

#define FBND_MAX 8
typedef struct { int y0, y1, edge, side; } fbnd_t;

static int flt_left(const fbnd_t *f, int n, int cl, int y, int lh) {
    for (int i = 0; i < n; i++)
        if (f[i].side == 1 && y < f[i].y1 && y + lh > f[i].y0 && f[i].edge > cl) cl = f[i].edge;
    return cl;
}
static int flt_right(const fbnd_t *f, int n, int cr, int y, int lh) {
    for (int i = 0; i < n; i++)
        if (f[i].side == 2 && y < f[i].y1 && y + lh > f[i].y0 && f[i].edge < cr) cr = f[i].edge;
    return cr;
}
static int flt_clearto(const fbnd_t *f, int n, int y, int mask) {
    for (int i = 0; i < n; i++)
        if ((mask & f[i].side) && f[i].y1 > y) y = f[i].y1;
    return y;
}

static const tok_t *maxw_close_tok(const browser_t *b, int i) {
    int depth = 0;
    for (int j = i; j < b->ntok; j++) {
        if (b->toks[j].type == TK_MAXW_OPEN)  { depth++; continue; }
        if (b->toks[j].type == TK_MAXW_CLOSE) { if (--depth == 0) return &b->toks[j]; }
    }
    return 0;
}
static uint32_t maxw_close_off(const browser_t *b, int i) {
    const tok_t *c = maxw_close_tok(b, i);
    return c ? c->off : 0u;
}

void browser_render(browser_t *b, int x, int y, int w, int h) {
    uint32_t BG = 0xFFFFFF, page_fg = 0;
    int root_w = 0, root_ma = 0, root_mt = 0;
    for (int r = 0; r < b->n_css; r++) {
        sel_t *s = &b->css_sel[r];
        int is_root = !s->cls[0] && !s->id[0] && !s->attr[0] &&
            ((s->tag[0]=='b'&&s->tag[1]=='o'&&s->tag[2]=='d'&&s->tag[3]=='y'&&!s->tag[4]) ||
             (s->tag[0]=='h'&&s->tag[1]=='t'&&s->tag[2]=='m'&&s->tag[3]=='l'&&!s->tag[4]));
        if (is_root && b->css_bg[r])    BG = b->css_bg[r];
        if (is_root && b->css_color[r]) page_fg = b->css_color[r];
        if (is_root && b->css_w[r])     root_w  = b->css_w[r];
        if (is_root && b->css_mauto[r]) root_ma = b->css_mauto[r];
        if (is_root && b->css_margin[r]) root_mt = b->css_margin[r];
    }
    fb_fill_rect(x, y, w, h, BG);

    fb_fill_rect(x, y, w, ADDR_H, 0xE7EAF0);
    fb_fill_rect(x, y + ADDR_H - 1, w, 1, 0x9AA3B2);
    int fy = y + 7;
    uint32_t bbc = (b->histn > 0) ? 0x2C66D6 : 0xAAB2BE;
    uint32_t ffc = (b->fwdn  > 0) ? 0x2C66D6 : 0xAAB2BE;
    fb_fill_rect(x + 6, fy - 1, 18, 18, 0xF4F6FA); box(x + 6, fy - 1, 18, 18, 0xB4BCC8);
    put_word(x + 11, fy, "<", 1, bbc, 0xF4F6FA, 1);
    fb_fill_rect(x + 26, fy - 1, 18, 18, 0xF4F6FA); box(x + 26, fy - 1, 18, 18, 0xB4BCC8);
    put_word(x + 31, fy, ">", 1, ffc, 0xF4F6FA, 1);
    int fx = x + 50, fw = w - 132;
    fb_fill_rect(fx, fy, fw, 16, 0xFFFFFF);
    box(fx - 1, fy - 1, fw + 2, 18, b->editing ? 0x2C66D6 : 0xB4BCC8);
    int maxc = (fw - 6) / GW, ulen = (int)strlen(b->url);
    int cur = b->editing ? b->url_cur : ulen;
    if (cur < 0) cur = 0; if (cur > ulen) cur = ulen;
    int from = (cur > maxc) ? cur - maxc : 0;
    for (int i = from; i < ulen && (i - from) <= maxc; i++)
        fb_glyph(fx + 4 + (i - from)*GW, fy, b->url[i], 0x102030, 0xFFFFFF);
    if (b->editing) fb_fill_rect(fx + 4 + (cur - from)*GW, fy + 1, 1, 14, 0x2C66D6);
    put_word(x + w - 78, fy, b->status, (int)strlen(b->status), 0x55606E, 0xE7EAF0, 1);

    int cl = x + 10, cr = x + w - 14, ct = y + ADDR_H + 6, cb = y + h - 8;
    g_vp_w = cr - cl; g_vp_h = cb - ct;
    if (root_w > 0 && root_w < cr - cl) {
        int slack = (cr - cl) - root_w;
        if ((root_ma & 3) == 3) cl += slack / 2;
        else if (root_ma & 1)   cl += slack;
        cr = cl + root_w;
    }
    if (root_mt > 0) ct += root_mt;
    b->view_h = cb - ct;

    int cx = cl, cy = ct - b->scroll, curlh = 18;
    b->nlrec = 0;
    b->nwrec = 0;

    if (b->loading) { fb_text(cl, ct + 12, "Loading...", 0x4A6A9A, 2); return; }

    if (b->help_on) {
        int ly = ct + 6;
        fb_text(cl, ly, "BROWSER KEYS  (any key returns)", 0x2C66D6, 2); ly += 28;
        const char *L[] = {
            "h home    r reload    < back    > forward",
            "Ctrl-F or \\  find     e or /  edit address",
            "Tab / n  next link     Enter  follow link",
            "+ -  zoom     0  reset     g top     G bottom",
            "space / b  page     j k  scroll a line",
            "s  save page    u  view source    a  bookmark",
            "i  cert info    m  reader mode    ?  this help",
        };
        for (unsigned i = 0; i < sizeof(L)/sizeof(L[0]); i++) { fb_text(cl, ly, L[i], 0x202830, 1); ly += 20; }
        return;
    }

    if (b->viewsource) {
        int maxcols = (cr - cl) / GW; if (maxcols < 1) maxcols = 1;
        int cyv = ct - b->scroll, col = 0;
        for (int i = 0; i < b->rawlen; i++) {
            char ch = b->raw[i];
            if (ch == '\n') { cyv += 16; col = 0; continue; }
            if (ch == '\t') ch = ' ';
            if (ch < 32 || ch > 126) ch = '.';
            if (col >= maxcols) { cyv += 16; col = 0; }
            if (cyv >= ct && cyv + 14 <= cb) fb_glyph(cl + col*GW, cyv, ch, 0x206020, BG);
            col++;
        }
        b->content_h = (cyv + 16) - (ct - b->scroll);
    } else if (b->img) {
        int maxw = cr - cl, destw = b->imgw, desth = b->imgh;
        if (destw > maxw && destw > 0) { desth = (int)((long)desth * maxw / destw); destw = maxw; }
        b->content_h = desth;
        int rw = destw > IMG_ROWBUF_MAX ? IMG_ROWBUF_MAX : destw;
        for (int dy = 0; dy < desth; dy++) {
            int py = ct + dy - b->scroll;
            if (py < ct || py >= cb) continue;
            int sy = (int)((long)dy * b->imgh / (desth ? desth : 1));
            const uint8_t *srow = b->img + (long)sy * b->imgw * 4;
            for (int dx = 0; dx < rw; dx++) {
                int sx = (int)((long)dx * b->imgw / (destw ? destw : 1));
                const uint8_t *pp = srow + (long)sx * 4;
                int a = pp[3];
                int r  = (pp[0]*a + 255*(255-a)) / 255;
                int g  = (pp[1]*a + 255*(255-a)) / 255;
                int bl = (pp[2]*a + 255*(255-a)) / 255;
                img_rowbuf[dx] = ((uint32_t)r<<16)|((uint32_t)g<<8)|(uint32_t)bl;
            }
            fb_row(cl, py, rw, img_rowbuf);
        }
    } else {
    int bstk_y[16]; uint32_t bstk_c[16]; int bstk_w[16]; int bstk_s[16]; int bstk_i[16], bsp = 0;
    int bstk_x[16];
    int bstk_ob[16];
    int render_rpad = 0;
    int flex_depth = 0;
    int flex_gap = 18;
    int mxcl[16], mxcr[16], mxpl[16], mxpr[16], mxsp = 0;
    int pbl = 0, pbr = 0;
    int pbtop = 0;
    int mxpt[16];
    int mxy[16];
    int mxcap[16];
    int mxclip[16];
    fbnd_t fbnd[FBND_MAX]; int nfbnd = 0;
    int bgsp = 0;
    for (int t = 0; t < b->ntok && t < TOK_MAX; t++) {
        tok_t *tk = &b->toks[t];
        if (tk->type == TK_BORDER_OPEN) { if (bsp < 16) { int sd = tk->len ? tk->len : 15; bstk_y[bsp] = cy - 4; bstk_c[bsp] = tk->off & 0xFFFFFFu; bstk_w[bsp] = tk->style ? tk->style : 1; bstk_s[bsp] = sd; bstk_i[bsp] = tk->link; bstk_x[bsp] = cx; bstk_ob[bsp] = (int)((tk->off >> 24) & 1); bsp++; if (sd == 15) render_rpad += BORDER_PAD; } continue; }
        if (tk->type == TK_BORDER_CLOSE) {
            if (bsp > 0) { bsp--; int y0 = bstk_y[bsp], y1 = cy + curlh + 3, w = bstk_w[bsp], sd = bstk_s[bsp]; uint32_t bc = bstk_c[bsp];
                if (sd == 15 && render_rpad >= BORDER_PAD) render_rpad -= BORDER_PAD;
                int xl = cl + bstk_i[bsp];
                int xr = cr;
                if (bstk_ob[bsp] && mxsp > 0) {
                    xl = pbl; xr = pbr;
                    y1 += (int)(tk->off & 0xFF);
                }
                int cy_at_open = bstk_y[bsp] + 4;
                int inline_el = (cy == cy_at_open);
                if (inline_el) {
                    int x0t = bstk_x[bsp] - BORDER_PAD;
                    int x1t = cx + BORDER_PAD;
                    if (x0t < xl) x0t = xl;
                    int yy0t = y0 < ct ? ct : y0, yy1t = y1 > cb ? cb : y1;
                    if (yy1t > yy0t) {
                        if (sd & 8) fb_fill_rect(x0t, yy0t, w, yy1t - yy0t, bc);
                        if (sd & 2) fb_fill_rect(x1t - w, yy0t, w, yy1t - yy0t, bc);
                    }
                    if ((sd & 1) && y0 >= ct && y0 <= cb) fb_fill_rect(x0t, y0, x1t - x0t, w, bc);
                    if ((sd & 4) && y1 - w >= ct && y1 - w <= cb) fb_fill_rect(x0t, y1 - w, x1t - x0t, w, bc);
                } else {
                    int yy0 = y0 < ct ? ct : y0, yy1 = y1 > cb ? cb : y1;
                    if (yy1 > yy0) {
                        if (sd & 8) fb_fill_rect(xl, yy0, w, yy1 - yy0, bc);
                        if (sd & 2) fb_fill_rect(xr - w, yy0, w, yy1 - yy0, bc);
                    }
                    if ((sd & 1) && y0 >= ct && y0 <= cb) fb_fill_rect(xl, y0, xr - xl, w, bc);
                    if ((sd & 4) && y1 - w >= ct && y1 - w <= cb) fb_fill_rect(xl, y1 - w, xr - xl, w, bc);
                }
            }
            continue;
        }
        if (tk->type == TK_FLEX_OPEN)  {
            if (cx > cl) { cy += curlh; cx = cl; curlh = 18; }
            flex_depth++; flex_gap = tk->off ? (int)tk->off : 18;
            if (tk->style) {
                int z = b->zoom > 0 ? b->zoom : 1, ww = 0, nb = 0, d2 = 1;
                for (int u = t + 1; u < b->ntok && u < TOK_MAX && d2 > 0; u++) {
                    tok_t *tu = &b->toks[u];
                    if (tu->type == TK_FLEX_OPEN) d2++;
                    else if (tu->type == TK_FLEX_CLOSE) d2--;
                    else if (d2 == 1 && tu->type == TK_WORD) ww += (tu->len + 1) * GW * z;
                    else if (d2 == 1 && (tu->type == TK_BREAK || tu->type == TK_PARA)) nb++;
                }
                int avail = cr - cl;
                if (tk->style == 3) {
                    if (nb > 0 && ww < avail) flex_gap = (avail - ww) / nb;
                } else {
                    int total = ww + nb * flex_gap;
                    if (total > 0 && total < avail) cx = cl + ((tk->style == 1) ? (avail - total) / 2 : (avail - total));
                }
            }
            continue;
        }
        if (tk->type == TK_FLEX_CLOSE) { if (flex_depth > 0) flex_depth--; cy += curlh; cx = cl; curlh = 18; continue; }
        if (tk->type == TK_MAXW_OPEN)  {
            { int cmask = (tk->style >> 3) & 3;
              if (cmask) { int ny = flt_clearto(fbnd, nfbnd, cy, cmask);
                           if (ny > cy) { cy = ny; cx = cl; curlh = 18; } } }
            if (cx > cl) { cy += curlh; curlh = 18; }
            if (mxsp < 16) { mxcl[mxsp] = cl; mxcr[mxsp] = cr; mxpl[mxsp] = pbl; mxpr[mxsp] = pbr;
                             mxpt[mxsp] = pbtop; mxsp++;
                             box_solve_column(tk, &cl, &cr, &pbl, &pbr);
                             pbtop = box_pad_top(tk); cy += pbtop;
                             mxy[mxsp - 1] = cy;
                             mxcap[mxsp - 1] = 0x7FFFFFFF;
                             { uint32_t cof = maxw_close_off(b, t);
                               int cap = (int)((cof >> 12) & 0xFFFu);
                               if (cap > 0) {
                                   int cc = ((cof & 0x100u) != 0)
                                          ? cap - pbtop - (int)(cof & 0xFF) : cap;
                                   if (cc < 0) cc = 0;
                                   mxcap[mxsp - 1] = cy + cc;
                               } }
                             mxclip[mxsp - 1] = 0x7FFFFFFF;
                             { const tok_t *ct = maxw_close_tok(b, t);
                               if (ct && (ct->off & (1u << 24))) {
                                   int hgt = (int)ct->len, cap = (int)((ct->off >> 12) & 0xFFFu);
                                   int mnh = (int)ct->link;
                                   int box = (hgt > 0 && cap > 0) ? (hgt < cap ? hgt : cap)
                                           : (hgt > 0 ? hgt : cap);
                                   if (mnh > 0 && mnh > box) box = mnh;
                                   if (box > 0) {
                                       int cc = ((ct->off & 0x100u) != 0)
                                              ? box - pbtop - (int)(ct->off & 0xFF) : box;
                                       if (cc < 0) cc = 0;
                                       mxclip[mxsp - 1] = cy + cc;
                                   }
                               } } }
            cx = cl; continue;
        }
        if (tk->type == TK_MAXW_CLOSE) {
            int cpadb = (int)(tk->off & 0xFF);
            cy += curlh + cpadb;
            int hspec = (int)tk->len, minh = (int)tk->link;
            int maxh = (int)((tk->off >> 12) & 0xFFFu);
            if ((hspec > 0 || minh > 0 || maxh > 0) && mxsp > 0) {
                int bb = (tk->off & 0x100u) != 0;
                int top = mxy[mxsp - 1];
                int nch = cy - cpadb - top; if (nch < 0) nch = 0;
                int ch = (hspec > 0) ? hspec : nch;
                if (hspec > 0 && bb) { ch = hspec - pbtop - cpadb; if (ch < 0) ch = 0; }
                if (maxh > 0) {
                    int cmax = bb ? (maxh - pbtop - cpadb) : maxh;
                    if (cmax < 0) cmax = 0;
                    if (ch > cmax) ch = cmax;
                }
                if (minh > 0) {
                    int cmin = bb ? (minh - pbtop - cpadb) : minh;
                    if (cmin < 0) cmin = 0;
                    if (cmin > ch) ch = cmin;
                }
                int target = top + ch + cpadb;
                if (cy < target || (maxh > 0 && cy > target)) cy = target;
            }
            if (mxsp > 0) { --mxsp; cl = mxcl[mxsp]; cr = mxcr[mxsp]; pbl = mxpl[mxsp]; pbr = mxpr[mxsp]; pbtop = mxpt[mxsp]; }
            cx = cl; curlh = 18; continue;
        }
        if (tk->type == TK_BG_OPEN) {
            uint32_t col = tk->off & 0xFFFFFFu;
            int scy = cy, scx = cx, slh = curlh, scl = cl, scr = cr;
            int srp = render_rpad, sfd = flex_depth, sfg = flex_gap, depth = 1;
            int smxcl[16], smxcr[16], smxpt[16], smxy[16], smxsp = 0;
            int stop0 = scy, sptop0 = pbtop;
            int sbfull[16], sbsp = 0;
            for (int u = t + 1; u < b->ntok && u < TOK_MAX && depth > 0; u++) {
                tok_t *tu = &b->toks[u];
                if (tu->type == TK_BG_OPEN) { depth++; continue; }
                if (tu->type == TK_BG_CLOSE) { depth--; continue; }
                if (tu->type == TK_BORDER_OPEN) { int full = (tu->len ? tu->len : 15) == 15; if (sbsp < 16) sbfull[sbsp++] = full; if (full) srp += BORDER_PAD; continue; }
                if (tu->type == TK_BORDER_CLOSE) { if (sbsp > 0 && sbfull[--sbsp] && srp >= BORDER_PAD) srp -= BORDER_PAD; continue; }
                if (tu->type == TK_FLEX_OPEN)  { if (scx > scl) { scy += slh; scx = scl; slh = 18; } sfd++; sfg = tu->off ? (int)tu->off : 18; continue; }
                if (tu->type == TK_FLEX_CLOSE) { if (sfd > 0) sfd--; scy += slh; scx = scl; slh = 18; continue; }
                if (tu->type == TK_MAXW_OPEN)  { if (scx > scl) { scy += slh; slh = 18; } if (smxsp < 16) { smxcl[smxsp] = scl; smxcr[smxsp] = scr; smxsp++; box_solve_column(tu, &scl, &scr, 0, 0); smxpt[smxsp-1] = box_pad_top(tu); scy += box_pad_top(tu); smxy[smxsp-1] = scy; } scx = scl; continue; }
                if (tu->type == TK_MAXW_CLOSE) {
                    int spadb = (int)(tu->off & 0xFF);
                    scy += slh + spadb;
                    int shspec = (int)tu->len, sminh = (int)tu->link;
                    int smaxh = (int)((tu->off >> 12) & 0xFFFu);
                    if (shspec > 0 || sminh > 0 || smaxh > 0) {
                        int base = (smxsp > 0) ? smxy[smxsp-1]  : stop0;
                        int ptop = (smxsp > 0) ? smxpt[smxsp-1] : sptop0;
                        int sbb  = (tu->off & 0x100u) != 0;
                        int snch = scy - spadb - base; if (snch < 0) snch = 0;
                        int sch  = (shspec > 0) ? shspec : snch;
                        if (shspec > 0 && sbb) { sch = shspec - ptop - spadb; if (sch < 0) sch = 0; }
                        if (smaxh > 0) {
                            int scmax = sbb ? (smaxh - ptop - spadb) : smaxh;
                            if (scmax < 0) scmax = 0;
                            if (sch > scmax) sch = scmax;
                        }
                        if (sminh > 0) {
                            int scmin = sbb ? (sminh - ptop - spadb) : sminh;
                            if (scmin < 0) scmin = 0;
                            if (scmin > sch) sch = scmin;
                        }
                        int starget = base + sch + spadb;
                        if (scy < starget || (smaxh > 0 && scy > starget)) scy = starget;
                    }
                    if (smxsp > 0) { --smxsp; scl = smxcl[smxsp]; scr = smxcr[smxsp]; }
                    scx = scl; slh = 0; continue;
                }
                if (tu->type == TK_BREAK) { if (sfd > 0) { if (scx > scl) scx += sfg; continue; } scy += slh + tu->off; scx = scl; slh = 18; continue; }
                if (tu->type == TK_PARA)  { if (sfd > 0) { if (scx > scl) scx += sfg; continue; } scy += slh + 8 + tu->off; scx = scl; slh = 18; continue; }
                if (tu->type == TK_HR)    { scy += slh; scy += 12; scx = scl; slh = 18; continue; }
                if (tu->type == TK_IMG)   {
                    int idx = tu->link;
                    if (idx >= 0 && idx < b->nimg && b->imgs[idx]) {
                        int iw = b->imgsw[idx], ih = b->imgsh[idx];
                        int aw = tu->off, ah = tu->len, maxw = scr - scl, destw, desth;
                        if (aw > 0 || ah > 0) { destw = aw > 0 ? aw : (int)((long)ah * iw / (ih ? ih : 1)); desth = ah > 0 ? ah : (int)((long)aw * ih / (iw ? iw : 1)); }
                        else { destw = iw; desth = ih; }
                        if (destw > maxw && destw > 0) { desth = (int)((long)desth * maxw / destw); destw = maxw; }
                        if (desth > IMG_MAX_H && desth > 0) { destw = (int)((long)destw * IMG_MAX_H / desth); desth = IMG_MAX_H; }
                        if (scx > scl) { scy += slh; scx = scl; }
                        scy += desth + 6; scx = scl; slh = 18;
                    }
                    continue;
                }
                int zm2 = b->zoom > 0 ? b->zoom : 1;
                int tsc2 = (u < TOK_MAX) ? b->tokscale[u] : 0;
                int sc2 = (tsc2 ? tsc2 : scale_for(tu->style)) * zm2;
                int tlh2 = (u < TOK_MAX) ? b->toklh[u] : 0;
                int lh2 = tlh2 ? (tlh2 * zm2) : ((tsc2 ? (16 * tsc2 + 2) : lineh_for(tu->style)) * zm2);
                int wpx2 = tu->len * GW * sc2; if (wpx2 > scr - scl) wpx2 = scr - scl;
                { int s_cr = flt_right(fbnd, nfbnd, scr, scy, slh);
                  int s_cl = flt_left(fbnd, nfbnd, scl, scy, slh);
                  if (scx < s_cl) scx = s_cl;
                  if (scx + wpx2 > s_cr - srp && scx > s_cl) {
                      scy += slh; slh = 18;
                      scx = flt_left(fbnd, nfbnd, scl, scy, slh);
                  } }
                if (lh2 > slh) slh = lh2;
                scx += wpx2 + GW * sc2;
            }
            int y_bottom = scy + slh;
            int yy0 = cy < ct ? ct : cy, yy1 = y_bottom > cb ? cb : y_bottom;
            { int own_box = ((tk->off >> 24) & 1) && mxsp > 0;
              int bx = own_box ? pbl : cl, bw = (own_box ? pbr : cr) - bx;
              int ytop = own_box ? (yy0 - pbtop) : yy0;
              if (ytop < ct) ytop = ct;
              if (yy1 > ytop && bw > 0) fb_fill_rect(bx, ytop, bw, yy1 - ytop, col); }
            if (bgsp < 16) bgsp++;
            continue;
        }
        if (tk->type == TK_BG_CLOSE) { if (bgsp > 0) bgsp--; continue; }
        if (tk->type == TK_BREAK) { if (flex_depth > 0) { if (cx > cl) cx += flex_gap; continue; } cy += curlh + tk->off; curlh = 18; cx = flt_left(fbnd, nfbnd, cl, cy, curlh); continue; }
        if (tk->type == TK_PARA)  { if (flex_depth > 0) { if (cx > cl) cx += flex_gap; continue; } cy += curlh + 8 + tk->off; curlh = 18; cx = flt_left(fbnd, nfbnd, cl, cy, curlh); continue; }
        if (tk->type == TK_HR) {
            cy += curlh;
            if (cy + 4 >= ct && cy + 4 <= cb) fb_fill_rect(cl, cy + 4, cr - cl, 1, 0xC8CED8);
            cy += 12; cx = cl; curlh = 18; continue;
        }
        if (tk->type == TK_IMG) {
            int idx = tk->link;
            if (idx >= 0 && idx < b->nimg && b->imgs[idx]) {
                int iw = b->imgsw[idx], ih = b->imgsh[idx];
                int aw = tk->off, ah = tk->len;
                int maxw = cr - cl, destw, desth;
                if (aw > 0 || ah > 0) {
                    destw = aw > 0 ? aw : (int)((long)ah * iw / (ih ? ih : 1));
                    desth = ah > 0 ? ah : (int)((long)aw * ih / (iw ? iw : 1));
                } else { destw = iw; desth = ih; }
                if (destw > maxw && destw > 0) { desth = (int)((long)desth * maxw / destw); destw = maxw; }
                if (desth > IMG_MAX_H && desth > 0) { destw = (int)((long)destw * IMG_MAX_H / desth); desth = IMG_MAX_H; }
                int flt = tk->style;
                if (!flt && cx > cl) { cy += curlh; cx = cl; }
                int x0 = cl;
                if (flt) {
                    int lcl = flt_left(fbnd, nfbnd, cl, cy, desth);
                    int lcr = flt_right(fbnd, nfbnd, cr, cy, desth);
                    x0 = (flt == 1) ? lcl : lcr - destw;
                    if (x0 < cl) x0 = cl;
                    if (nfbnd < FBND_MAX) {
                        fbnd[nfbnd].y0 = cy; fbnd[nfbnd].y1 = cy + desth + 4;
                        fbnd[nfbnd].edge = (flt == 1) ? x0 + destw + 6 : x0 - 6;
                        fbnd[nfbnd].side = flt; nfbnd++;
                    }
                }
                int ialn = (t < TOK_MAX) ? b->tokalign[t] : 0;
                if (!flt && ialn) {
                    int ioff = (ialn == 1) ? (cr - cl - destw) / 2 : (cr - cl - destw);
                    if (ioff < 0) ioff = 0;
                    x0 = cl + ioff;
                }
                if (t < TOK_MAX) b->toky[t] = cy - (ct - b->scroll);
                int rw = destw > IMG_ROWBUF_MAX ? IMG_ROWBUF_MAX : destw;
                for (int dy = 0; dy < desth; dy++) {
                    int py = cy + dy;
                    if (py < ct || py >= cb) continue;
                    int sy = (int)((long)dy * ih / (desth ? desth : 1));
                    const uint8_t *srow = b->imgs[idx] + (long)sy * iw * 4;
                    for (int dx = 0; dx < rw; dx++) {
                        int sx = (int)((long)dx * iw / (destw ? destw : 1));
                        const uint8_t *pp = srow + (long)sx * 4;
                        int a = pp[3];
                        int r  = (pp[0]*a + 255*(255-a)) / 255;
                        int g  = (pp[1]*a + 255*(255-a)) / 255;
                        int bl = (pp[2]*a + 255*(255-a)) / 255;
                        img_rowbuf[dx] = ((uint32_t)r<<16)|((uint32_t)g<<8)|(uint32_t)bl;
                    }
                    fb_row(x0, py, rw, img_rowbuf);
                }
                if (flt) { cx = flt_left(fbnd, nfbnd, cl, cy, curlh); }
                else { cy += desth + 6; cx = cl; curlh = 18; }
            }
            continue;
        }

        int zm = b->zoom > 0 ? b->zoom : 1;
        int tsc = (t < TOK_MAX) ? b->tokscale[t] : 0;
        int sc = (tsc ? tsc : scale_for(tk->style)) * zm;
        int tlh = (t < TOK_MAX) ? b->toklh[t] : 0;
        int lh = tlh ? (tlh * zm) : ((tsc ? (16 * tsc + 2) : lineh_for(tk->style)) * zm);
        int wpx = tk->len * GW * sc; if (wpx > cr - cl) wpx = cr - cl;
        { int lcr = flt_right(fbnd, nfbnd, cr, cy, curlh);
          int lcl = flt_left(fbnd, nfbnd, cl, cy, curlh);
          if (cx < lcl) cx = lcl;
          if (cx + wpx > lcr - render_rpad && cx > lcl) {
              cy += curlh; curlh = 18;
              cx = flt_left(fbnd, nfbnd, cl, cy, curlh);
          } }
        if (lh > curlh) curlh = lh;
        if (cx == cl) {
            int indent = (t < TOK_MAX) ? b->tokindent[t] : 0;
            if (indent > (cr - cl) - GW * 4) indent = (cr - cl) - GW * 4;
            if (indent < 0) indent = 0;
            int ls = cl + indent;
            int al = (t < TOK_MAX) ? b->tokalign[t] : 0;
            if (al) {
                int avail = cr - ls, probe = ls, endx = ls;
                for (int u = t; u < b->ntok; u++) {
                    tok_t *pk = &b->toks[u];
                    if (pk->type != TK_WORD) break;
                    int pts = (u < TOK_MAX) ? b->tokscale[u] : 0;
                    int ps = (pts ? pts : scale_for(pk->style)) * zm;
                    int pw = pk->len * GW * ps; if (pw > avail) pw = avail;
                    if (probe + pw > cr - render_rpad && probe > ls) break;
                    endx = probe + pw; probe = endx + GW * ps;
                }
                int off = (al == 1) ? (avail - (endx - ls)) / 2 : (avail - (endx - ls));
                if (off < 0) off = 0;
                cx = ls + off;
            } else cx = ls;
        }

        if (tk->style == STY_LINK && tk->link != NO_LINK && tk->link < LINK_MAX)
            b->linky[tk->link] = cy - (ct - b->scroll);
        if (t < TOK_MAX) b->toky[t] = cy - (ct - b->scroll);

        if (cy >= ct && cy + lh <= cb + 2) {
            int selected = (tk->style == STY_LINK && tk->link == b->sel);
            int matched = (b->find_tok >= 0 && tk->type == TK_WORD && tok_matches(b, tk));
            int current = (t == b->find_tok);
            uint32_t fg = color_for(tk->style);
            if (page_fg && tk->style == STY_NORMAL) fg = page_fg & 0xFFFFFF;
            if (b->tokcolor[t] & 0x01000000)
                fg = b->tokcolor[t] & 0xFFFFFF;
            uint32_t cbg = (b->tokbg[t] & 0x01000000) ? (b->tokbg[t] & 0xFFFFFF)
                         : (tk->style == STY_MARK ? 0xFFF080 : BG);
            if (mxsp > 0 && (b->tokbg[t] & 0x02000000)) {
                int capy = 0x7FFFFFFF;
                for (int k = 0; k < mxsp; k++) if (mxcap[k] < capy) capy = mxcap[k];
                if (cy + lh > capy) cbg = BG;
            }
            uint32_t wbg = selected ? 0xFFE9A8 : (current ? 0x7FC0FF : (matched ? 0xCDE8FF : cbg));
            int clipy_ = 0x7FFFFFFF;
            for (int k = 0; k < mxsp; k++) if (mxclip[k] < clipy_) clipy_ = mxclip[k];
            int maxc = (cr - cx) / (GW * sc); if (maxc < 0) maxc = 0;
            int dl = tk->len > maxc ? maxc : tk->len;
            if (cy + lh > clipy_) dl = 0;
            int drawpx = dl * GW * sc;
            if (b->tsel0 >= 0 && tk->type == TK_WORD) {
                int a0 = b->tsel0, z0 = b->tsel1; if (z0 < a0) { int sw = a0; a0 = z0; z0 = sw; }
                if (t >= a0 && t <= z0) { wbg = 0x2C66D6; fg = 0xFFFFFF; }
            }
            if (tk->type == TK_WORD && b->nwrec < LREC_MAX)
                b->wrec[b->nwrec++] = (lrec_t){ (int16_t)(cx - x), (int16_t)(cy - y),
                                                (int16_t)drawpx, (int16_t)lh, (uint16_t)t };
            int yo = tk->style == STY_SUB ? 5 : tk->style == STY_SUP ? -4 : 0;
            put_word(cx, cy + yo, b->text + tk->off, dl, fg, wbg, sc);
            if (tk->style == STY_BOLD) {
                char w[72]; int ln = dl > 71 ? 71 : dl;
                for (int i = 0; i < ln; i++) w[i] = b->text[tk->off + i];
                w[ln] = 0;
                fb_text(cx + 1, cy, w, fg, sc);
            }
            if (tk->style == STY_STRIKE) fb_fill_rect(cx, cy + 7, drawpx, 1, fg);
            if (b->tokul[t] == 1 && tk->style != STY_LINK) fb_fill_rect(cx, cy + 15, drawpx, 1, fg);
            if (tk->style == STY_LINK) {
                if (b->tokul[t] != 2) fb_fill_rect(cx, cy + 15, drawpx, 1, fg);
                if (selected) box(cx - 1, cy - 1, drawpx + 2, lh, 0xC08000);
                if (tk->link != NO_LINK && b->nlrec < LREC_MAX)
                    b->lrec[b->nlrec++] = (lrec_t){ (int16_t)(cx - x), (int16_t)(cy - y),
                                                    (int16_t)drawpx, (int16_t)lh, tk->link };
            }
        }
        cx += wpx + GW * sc;
    }

    int bottom = cy + curlh;
    b->content_h = bottom - (ct - b->scroll);
    }

    int maxscroll = b->content_h - b->view_h; if (maxscroll < 0) maxscroll = 0;
    if (b->scroll > maxscroll) b->scroll = maxscroll;
    if (b->scroll < 0) b->scroll = 0;

    if (b->content_h > b->view_h) {
        int track = cb - ct, sbx = x + w - 6;
        fb_fill_rect(sbx, ct, 4, track, 0xD8DCE4);
        int th = track * b->view_h / b->content_h; if (th < 16) th = 16;
        int ty = ct + (track - th) * b->scroll / (maxscroll ? maxscroll : 1);
        fb_fill_rect(sbx, ty, 4, th, 0x8893A4);
    }
}

static void browser_save(browser_t *b) {
    if (b->ntok == 0) { set_status(b, "nothing to save"); return; }
    int cap = TEXT_MAX + 4096;
    char *out = kmalloc(cap);
    if (!out) { set_status(b, "save: nomem"); return; }
    int p = 0;
    for (int t = 0; t < b->ntok && p < cap - 8; t++) {
        tok_t *tk = &b->toks[t];
        if (tk->type == TK_BORDER_OPEN || tk->type == TK_BORDER_CLOSE ||
            tk->type == TK_FLEX_OPEN   || tk->type == TK_FLEX_CLOSE ||
            tk->type == TK_MAXW_OPEN   || tk->type == TK_MAXW_CLOSE ||
            tk->type == TK_BG_OPEN     || tk->type == TK_BG_CLOSE) continue;
        if (tk->type == TK_WORD) {
            for (int i = 0; i < tk->len && p < cap - 2; i++) out[p++] = b->text[tk->off + i];
            out[p++] = ' ';
        } else if (tk->type == TK_PARA) { out[p++] = '\n'; out[p++] = '\n'; }
        else if (tk->type == TK_HR)     { for (const char *s = "\n----\n"; *s; s++) out[p++] = *s; }
        else                            { out[p++] = '\n'; }
    }
    long n = vfs_write("PAGE.TXT", out, (unsigned long)p);
    kfree(out);
    set_status(b, n < 0 ? "save failed" : "saved PAGE.TXT");
}

static void browser_bookmark(browser_t *b) {
    if (!startsw(b->cur, "http://") && !startsw(b->cur, "https://") && !startsw(b->cur, "file:")) {
        set_status(b, "not bookmarkable"); return;
    }
    static char sb[2048];
    long n = vfs_read("SITES", sb, sizeof(sb) - URL_MAX - 2);
    if (n < 0) n = 0;
    sb[n] = 0;
    for (int i = 0; i <= (int)n; ) {
        int j = i; while (j < (int)n && sb[j] != '\n' && sb[j] != '\r') j++;
        char save = sb[j]; sb[j] = 0;
        if (streqs(sb + i, b->cur)) { sb[j] = save; set_status(b, "already saved"); return; }
        sb[j] = save; i = j + 1;
    }
    int p = (int)n;
    if (p > 0 && sb[p-1] != '\n') sb[p++] = '\n';
    for (int i = 0; b->cur[i] && p < (int)sizeof(sb) - 2; i++) sb[p++] = b->cur[i];
    sb[p++] = '\n';
    long w = vfs_write("SITES", sb, (unsigned long)p);
    set_status(b, w < 0 ? "bookmark failed" : "bookmarked");
}

static void select_link(browser_t *b, int dir) {
    if (b->nlink <= 0) { set_status(b, "no links"); return; }
    int s = b->sel;
    if (s == NO_LINK || s < 0 || s >= b->nlink) s = (dir > 0) ? 0 : b->nlink - 1;
    else { s += dir; if (s < 0) s = b->nlink - 1; else if (s >= b->nlink) s = 0; }
    b->sel = s;
    if (s < LINK_MAX && b->linky[s] >= 0) {
        b->scroll = b->linky[s] - 20; if (b->scroll < 0) b->scroll = 0;
    }
    char st[40]; int p = 0, hl = b->links[s].len, off = b->links[s].off;
    for (int i = 0; i < hl && p < (int)sizeof(st) - 1; i++) st[p++] = b->hrefs[off + i];
    st[p] = 0;
    set_status(b, st);
}

static int tok_matches(browser_t *b, tok_t *tk) {
    int qn = 0; while (b->findq[qn]) qn++;
    if (qn == 0 || tk->len < qn) return 0;
    for (int s = 0; s + qn <= tk->len; s++) {
        int j = 0;
        while (j < qn && lc(b->text[tk->off + s + j]) == lc(b->findq[j])) j++;
        if (j == qn) return 1;
    }
    return 0;
}
static void do_find(browser_t *b, int start, int dir) {
    if (!b->findq[0]) { set_status(b, "find: type text"); return; }
    if (b->ntok <= 0) { b->find_tok = -1; set_status(b, "no text"); return; }
    for (int n = 0; n < b->ntok; n++) {
        int t = ((start + dir * n) % b->ntok + b->ntok) % b->ntok;
        if (b->toks[t].type == TK_WORD && tok_matches(b, &b->toks[t])) {
            b->find_tok = t;
            if (t < TOK_MAX) { b->scroll = b->toky[t] - 30; if (b->scroll < 0) b->scroll = 0; }
            char st[40]; int p = 0; const char *pre = "found: ";
            while (*pre && p < 39) st[p++] = *pre++;
            for (int i = 0; b->findq[i] && p < 39; i++) st[p++] = b->findq[i];
            st[p] = 0; set_status(b, st);
            return;
        }
    }
    b->find_tok = -1; set_status(b, "not found");
}
static void find_prompt(browser_t *b) {
    char st[40]; int p = 0; const char *pre = "find: ";
    while (*pre && p < 39) st[p++] = *pre++;
    for (int i = 0; b->findq[i] && p < 39; i++) st[p++] = b->findq[i];
    st[p] = 0; set_status(b, st);
}

static void trim_address(char *s) {
    int a = 0; while (s[a] == ' ' || s[a] == '\t') a++;
    int n = 0; while (s[a + n]) { s[n] = s[a + n]; n++; }
    while (n > 0 && (s[n-1] == ' ' || s[n-1] == '\t')) n--;
    s[n] = 0;
}
static void default_scheme(char *url) {
    if (startsw(url, "http://") || startsw(url, "https://") || startsw(url, "file:")) return;
    if (!url[0] || streqs(url, "home")) return;
    char t[URL_MAX]; int p = 0;
    const char *sch = "https://";
    while (*sch && p < URL_MAX - 1) t[p++] = *sch++;
    for (int i = 0; url[i] && p < URL_MAX - 1; i++) t[p++] = url[i];
    t[p] = 0;
    copy_url(url, t);
}

static int looks_like_search(const char *s) {
    if (startsw(s, "http://") || startsw(s, "https://") || startsw(s, "file:")) return 0;
    if (!s[0] || streqs(s, "home")) return 0;
    int hasdot = 0, hasspace = 0;
    for (int i = 0; s[i]; i++) { if (s[i] == '.') hasdot = 1; if (s[i] == ' ') hasspace = 1; }
    return hasspace || !hasdot;
}
static void make_search_url(char *url) {
    char q[URL_MAX]; int p = 0;
    const char *pfx = "https://html.duckduckgo.com/html/?q=";
    for (int i = 0; pfx[i] && p < URL_MAX - 1; i++) q[p++] = pfx[i];
    p += url_encode(q + p, URL_MAX - 1 - p, url);
    q[p] = 0;
    copy_url(url, q);
}

void browser_paste(browser_t *b, const char *s, int n) {
    if (!b || n <= 0) return;
    if (b->focus_id[0]) {
        const char *cur = in_get(b, b->focus_id);
        char t[IN_VLEN]; int k = 0;
        if (cur) while (cur[k] && k < IN_VLEN-1) { t[k] = cur[k]; k++; }
        t[k] = 0;
        int fc = b->field_cur; if (fc < 0) fc = 0; if (fc > k) fc = k;
        for (int i = 0; i < n && k < IN_VLEN-2; i++) {
            char ch = s[i]; if (ch < 32 || ch >= 127) continue;
            for (int j = k; j > fc; j--) t[j] = t[j-1];
            t[fc++] = ch; t[++k] = 0;
        }
        b->field_cur = fc; in_set(b, b->focus_id, t);
        if (!fire_handler(b, b->focus_id, "oninput")) parse_html(b, b->raw + b->bodyoff, b->bodylen);
    } else {
        if (!b->editing) { b->editing = 1; b->url[0] = 0; b->url_cur = 0; }
        b->edit_fresh = 0;
        int len = (int)strlen(b->url), uc = b->url_cur; if (uc > len) uc = len;
        for (int i = 0; i < n && len < URL_MAX - 1; i++) {
            char ch = s[i]; if (ch < 32 || ch >= 127) continue;
            for (int j = len; j > uc; j--) b->url[j] = b->url[j-1];
            b->url[uc++] = ch; b->url[++len] = 0;
        }
        b->url_cur = uc;
    }
}

int browser_rclick(browser_t *b, int rx, int ry, char *out, int max) {
    if (!b || ry < ADDR_H || max < 2) return 0;
    for (int i = 0; i < b->nlrec; i++) {
        lrec_t *L = &b->lrec[i];
        if (rx >= L->x && rx < L->x + L->w && ry >= L->y && ry < L->y + L->h) {
            int id = L->link;
            if (id < 0 || id >= b->nlink) return 0;
            const char *h = b->hrefs + b->links[id].off; int hl = b->links[id].len;
            static const char *skip[] = { "javascript:", "submit:", "event:" };
            for (int s = 0; s < 3; s++) {
                int sl = 0; while (skip[s][sl]) sl++;
                if (hl >= sl) { int m = 1; for (int k = 0; k < sl; k++) if (lc(h[k]) != skip[s][k]) { m = 0; break; } if (m) return 0; }
            }
            int n = 0; for (; n < hl && n < max - 1; n++) out[n] = h[n];
            out[n] = 0;
            set_status(b, "link copied");
            return n;
        }
    }
    return 0;
}

static int browser_hit_word(browser_t *b, int rx, int ry) {
    for (int i = 0; i < b->nwrec; i++) {
        lrec_t *W = &b->wrec[i];
        if (rx >= W->x && rx < W->x + W->w && ry >= W->y && ry < W->y + W->h) return W->link;
    }
    return -1;
}
void browser_sel_begin(browser_t *b, int rx, int ry) {
    if (!b) return;
    b->tsel0 = b->tsel1 = browser_hit_word(b, rx, ry);
}
void browser_sel_extend(browser_t *b, int rx, int ry) {
    if (!b) return;
    int t = browser_hit_word(b, rx, ry);
    if (t >= 0) { if (b->tsel0 < 0) b->tsel0 = t; b->tsel1 = t; }
}
void browser_sel_clear(browser_t *b) { if (b) b->tsel0 = b->tsel1 = -1; }
int browser_sel_word(browser_t *b, int rx, int ry, char *out, int max) {
    if (!b) return 0;
    int t = browser_hit_word(b, rx, ry);
    if (t < 0 || t >= b->ntok) { b->tsel0 = b->tsel1 = -1; return 0; }
    b->tsel0 = b->tsel1 = t;
    tok_t *tk = &b->toks[t];
    int n = 0;
    for (int k = 0; k < tk->len && n < max - 1; k++) out[n++] = b->text[tk->off + k];
    out[n] = 0;
    return n;
}

int browser_in_scrollbar(browser_t *b, int rx, int ry, int w, int h) {
    if (!b || b->content_h <= b->view_h) return 0;
    int sbx = w - 6, ct = ADDR_H + 6, cb = h - 8;
    return rx >= sbx - 4 && rx <= sbx + 6 && ry >= ct && ry <= cb;
}
void browser_scroll_track(browser_t *b, int ry, int h) {
    if (!b) return;
    int ct = ADDR_H + 6, cb = h - 8, track = cb - ct;
    if (track <= 0) return;
    int maxscroll = b->content_h - b->view_h; if (maxscroll < 0) maxscroll = 0;
    int th = (b->content_h > 0) ? track * b->view_h / b->content_h : track; if (th < 16) th = 16;
    int range = track - th; if (range < 1) range = 1;
    int pos = ry - ct; if (pos < 0) pos = 0; if (pos > range) pos = range;
    b->scroll = maxscroll * pos / range;
}
int browser_sel_commit(browser_t *b, char *out, int max) {
    if (!b || b->tsel0 < 0 || b->tsel1 < 0 || b->tsel0 == b->tsel1) return 0;
    int a = b->tsel0, z = b->tsel1; if (z < a) { int t = a; a = z; z = t; }
    int n = 0;
    for (int t = a; t <= z && t < b->ntok && n < max - 1; t++) {
        tok_t *tk = &b->toks[t];
        if (tk->type == TK_WORD) {
            if (n > 0 && out[n-1] != '\n' && n < max - 1) out[n++] = ' ';
            for (int k = 0; k < tk->len && n < max - 1; k++) out[n++] = b->text[tk->off + k];
        } else if ((tk->type == TK_BREAK || tk->type == TK_PARA) && n > 0 && out[n-1] != '\n' && n < max - 1) {
            out[n++] = '\n';
        }
    }
    while (n > 0 && (out[n-1] == ' ' || out[n-1] == '\n')) n--;
    out[n] = 0;
    return n;
}

void browser_key(browser_t *b, int c) {
    if (b->help_on) { b->help_on = 0; return; }
    if (b->focus_id[0]) {
        if ((c == '\n' || c == '\r') && is_textarea(b, b->focus_id)) {
            const char *cur = in_get(b, b->focus_id); char t[IN_VLEN]; int n=0;
            if (cur) { while (cur[n] && n<IN_VLEN-2) { t[n]=cur[n]; n++; } } t[n]=0;
            if (b->field_cur > n) b->field_cur = n;
            if (n < IN_VLEN-2) {
                for (int i = n; i > b->field_cur; i--) t[i] = t[i-1];
                t[b->field_cur] = '\n'; t[n+1] = 0; b->field_cur++;
                in_set(b, b->focus_id, t);
                if (!fire_handler(b, b->focus_id, "oninput")) parse_html(b, b->raw + b->bodyoff, b->bodylen);
            }
            return;
        }
        if (c == '\n' || c == '\r' || c == 27) {
            char fid[32]; { int k=0; while (b->focus_id[k] && k<31) { fid[k]=b->focus_id[k]; k++; } fid[k]=0; }
            int myform = -1; { int asf, aef; if (dom_attr_region(b, fid, &asf, &aef)) myform = enclosing_form_start(b, asf); }
            b->focus_id[0] = 0;
            if (c != 27) {
                for (int i = 0; i < b->nlink; i++) {
                    const char *h = b->hrefs + b->links[i].off; int hl = b->links[i].len;
                    int sub = (hl > 6); if (sub) for (int k = 0; k < 7; k++) if (lc(h[k]) != "submit:"[k]) { sub = 0; break; }
                    if (sub && submit_link_form(h, hl, 0) == myform) { browser_follow(b, i); return; }
                }
            }
            set_status(b, "");
            if (!fire_onchange(b, fid)) parse_html(b, b->raw + b->bodyoff, b->bodylen);
        }
        else if (c == 0x13 || c == 0x14 || c == 0x01 || c == 0x05) {
            const char *cur = in_get(b, b->focus_id); int n = cur ? (int)strlen(cur) : 0;
            if (b->field_cur > n) b->field_cur = n;
            if (c == 0x13) { if (b->field_cur > 0) b->field_cur--; }
            else if (c == 0x14) { if (b->field_cur < n) b->field_cur++; }
            else if (c == 0x01) b->field_cur = 0;
            else b->field_cur = n;
            parse_html(b, b->raw + b->bodyoff, b->bodylen);
        }
        else if (c == 8 || c == 127 || c == 0x04) {
            const char *cur = in_get(b, b->focus_id); char t[IN_VLEN]; int n=0;
            if (cur) while (cur[n] && n<IN_VLEN-1) { t[n]=cur[n]; n++; } t[n]=0;
            if (b->field_cur > n) b->field_cur = n;
            int del = (c == 0x04) ? b->field_cur : b->field_cur - 1;
            if (del >= 0 && del < n) {
                for (int i = del; i < n; i++) t[i] = t[i+1];
                if (c != 0x04) b->field_cur--;
                in_set(b, b->focus_id, t);
                if (!fire_handler(b, b->focus_id, "oninput")) parse_html(b, b->raw + b->bodyoff, b->bodylen);
            }
        } else if (c >= 32 && c < 127) {
            const char *cur = in_get(b, b->focus_id); char t[IN_VLEN]; int n=0;
            if (cur) while (cur[n] && n<IN_VLEN-2) { t[n]=cur[n]; n++; } t[n]=0;
            if (b->field_cur > n) b->field_cur = n;
            if (n < IN_VLEN-2) {
                for (int i = n; i > b->field_cur; i--) t[i] = t[i-1];
                t[b->field_cur] = (char)c; t[n+1] = 0; b->field_cur++;
                in_set(b, b->focus_id, t);
                if (!fire_handler(b, b->focus_id, "oninput")) parse_html(b, b->raw + b->bodyoff, b->bodylen);
            }
        }
        return;
    }
    if (b->finding) {
        if (c == '\n' || c == '\r' || c == 0x12)
            do_find(b, b->find_tok >= 0 ? b->find_tok + 1 : 0, +1);
        else if (c == 0x11)
            do_find(b, b->find_tok >= 0 ? b->find_tok - 1 : 0, -1);
        else if (c == 27)            { b->finding = 0; b->find_tok = -1; set_status(b, ""); }
        else if (c == 8 || c == 127) { int n = (int)strlen(b->findq); if (n) b->findq[n-1] = 0; find_prompt(b); }
        else if (c >= 32 && c < 127) { int n = (int)strlen(b->findq); if (n < (int)sizeof(b->findq)-1) { b->findq[n]=(char)c; b->findq[n+1]=0; } find_prompt(b); }
        return;
    }
    if (b->editing) {
        int n = (int)strlen(b->url);
        if (b->url_cur > n) b->url_cur = n;
        if (c == '\n' || c == '\r') { b->editing = 0; trim_address(b->url);
                                       if (looks_like_search(b->url)) make_search_url(b->url); else default_scheme(b->url);
                                       browser_navigate(b); }
        else if (c == 27)            { b->editing = 0; }
        else if (c == 0x13) { b->edit_fresh = 0; if (b->url_cur > 0) b->url_cur--; }
        else if (c == 0x14) { b->edit_fresh = 0; if (b->url_cur < n) b->url_cur++; }
        else if (c == 0x01) { b->edit_fresh = 0; b->url_cur = 0; }
        else if (c == 0x05) { b->edit_fresh = 0; b->url_cur = n; }
        else if (c == 0x04) { b->edit_fresh = 0;
            if (b->url_cur < n) { for (int i = b->url_cur; i < n; i++) b->url[i] = b->url[i+1]; } }
        else if (c == 8 || c == 127) { b->edit_fresh = 0;
            if (b->url_cur > 0) { for (int i = b->url_cur - 1; i < n; i++) b->url[i] = b->url[i+1]; b->url_cur--; } }
        else if (c >= 32 && c < 127) {
            if (b->edit_fresh) { b->url[0] = 0; b->url_cur = 0; n = 0; b->edit_fresh = 0; }
            if (n < URL_MAX-1) {
                for (int i = n; i > b->url_cur; i--) b->url[i] = b->url[i-1];
                b->url[b->url_cur++] = (char)c; b->url[n+1] = 0;
            }
        }
        return;
    }
    if (c == 8 || c == 127) { browser_back(b); return; }
    int page = b->view_h ? b->view_h * 3 / 4 : 200;
    switch (c) {
    case ' ': case 'f': case 0x16: b->scroll += page; break;
    case 'b':           case 0x15: b->scroll -= page; break;
    case 'j': case 0x12: b->scroll += 40;  break;
    case 'k': case 0x11: b->scroll -= 40;  break;
    case 'g':           b->scroll = 0;     break;
    case 'G':           b->scroll = 1 << 24; break;
    case '+': case '=': if (b->zoom < 4) b->zoom++; set_status(b, b->zoom>1?"zoom in":""); break;
    case '-': case '_': if (b->zoom > 1) b->zoom--; set_status(b, b->zoom>1?"zoom out":"1x"); break;
    case '0':           b->zoom = 1; set_status(b, "1x"); break;
    case 'h':           copy_url(b->url, "home"); browser_navigate(b); break;
    case 'r':           browser_navigate(b); break;
    case 's':           browser_save(b);   break;
    case 'u':           if (!b->img) { b->viewsource = !b->viewsource; b->scroll = 0;
                            set_status(b, b->viewsource ? "source" : ""); } break;
    case 'm':           b->reader = !b->reader;
                        set_status(b, b->reader ? "reader on" : "reader off");
                        if (b->raw && b->bodylen > 0 && !b->img) { parse_html(b, b->raw + b->bodyoff, b->bodylen); b->scroll = 0; }
                        break;
    case 'i': {
        if (b->cert_status == -2) { set_status(b, "not HTTPS"); break; }
        char s[40]; int p = 0;
        for (const char *cn = b->cert_cn[0] ? b->cert_cn : "?"; *cn && p < 18; cn++) s[p++] = *cn;
        const char *tail = " exp";
        for (const char *t = tail; *t && p < (int)sizeof s - 1; t++) s[p++] = *t;
        for (int k = 0; k < 6 && b->cert_expiry[k] && p < (int)sizeof s - 1; k++) s[p++] = b->cert_expiry[k];
        const char *vfy = b->chain_ok ? " anchored" : (b->host_match == 1 ? " verified" : " ?");
        for (const char *v = vfy; *v && p < (int)sizeof s - 1; v++) s[p++] = *v;
        s[p] = 0; set_status(b, s);
        break; }
    case 'a':           browser_bookmark(b); break;
    case '/': case 'e': b->editing = 1; b->edit_fresh = 1;    break;
    case '\\': case 0x86: b->finding = 1; b->findq[0] = 0; b->find_tok = -1; set_status(b, "find: "); break;
    case '?': case 0x88: b->help_on = 1; break;
    case '<':            browser_back(b);    break;
    case '>':            browser_forward(b); break;
    case '\t': case 'n': select_link(b, +1); break;
    case 'p':            select_link(b, -1); break;
    case '\n': case '\r':
        if (b->sel != NO_LINK) browser_follow(b, b->sel);
        break;
    }
    if (b->scroll < 0) b->scroll = 0;
}

int browser_click(browser_t *b, int rx, int ry, int w, int h) {
    (void)w; (void)h;
    if (ry < ADDR_H) {
        if (rx >= 6 && rx < 24) browser_back(b);
        else if (rx >= 26 && rx < 44) browser_forward(b);
        else { b->editing = 1; b->edit_fresh = 1; b->url_cur = (int)strlen(b->url); }
        return 1;
    }
    b->editing = 0;
    for (int i = 0; i < b->nlrec; i++) {
        lrec_t *L = &b->lrec[i];
        if (rx >= L->x && rx < L->x + L->w && ry >= L->y && ry < L->y + L->h) {
            browser_follow(b, L->link);
            return 1;
        }
    }
    return 0;
}

browser_t *browser_create(const char *url) {
    browser_init();
    browser_t *b = kzalloc(sizeof(browser_t));
    if (!b) return NULL;
    b->zoom  = 1;
    b->reader = 1;
    b->raw   = kmalloc(RAW_MAX);
    b->text  = kmalloc(TEXT_MAX);
    b->toks  = kmalloc(sizeof(tok_t) * TOK_MAX);
    b->hrefs = kmalloc(HREF_MAX);
    b->links = kmalloc(sizeof(href_t) * LINK_MAX);
    b->lrec  = kmalloc(sizeof(lrec_t) * LREC_MAX);
    b->wrec  = kmalloc(sizeof(lrec_t) * LREC_MAX);
    b->tsel0 = b->tsel1 = -1;
    b->scripts = kmalloc(SCRIPT_MAX);
    if (!url || !url[0]) url = "home";
    int i = 0; while (url[i] && i < URL_MAX-1) { b->url[i] = url[i]; i++; }
    b->url[i] = 0;
    if (b->raw && b->text && b->toks && b->hrefs && b->links && b->lrec && b->wrec && b->scripts)
        browser_navigate(b);
    else set_status(b, "nomem");
    return b;
}

void browser_destroy(browser_t *b) {
    if (!b) return;
    uint64_t f = irq_save();
    int defer;
    if (g_req == b) {
        g_req = NULL; defer = 0;
    } else if (b->loading) {
        b->closed = 1; defer = 1;
    } else {
        defer = 0;
    }
    irq_restore(f);
    if (!defer) free_buffers(b);
}

const char *browser_title(browser_t *b) {
    if (b && b->title_js_set && b->title_js[0]) return b->title_js;
    return (b && b->title[0]) ? b->title : "Browser";
}
