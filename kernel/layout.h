#ifndef LAYOUT_H
#define LAYOUT_H
#include <stdint.h>
#include <stddef.h>

#define LAY_AUTO      INT32_MIN
#define LAY_MAX_DEPTH 64

enum { LAY_BLOCK = 0, LAY_INLINE, LAY_INLINE_BLOCK, LAY_NONE };

typedef struct { int32_t top, right, bottom, left; } lay_edge;

typedef struct {
    uint8_t  display;
    int32_t  width, height;
    lay_edge margin, padding, border;

    const char *text;
    int32_t     textlen;

    int32_t first_child, next_sibling;

    int32_t x, y;
    int32_t cw, ch;
    int32_t mbh;
    int32_t nlines;
} lay_box;

typedef int32_t (*lay_measure_fn)(void *ctx, const char *s, int32_t len);

typedef struct {
    lay_box       *boxes;
    int32_t        nboxes;
    lay_measure_fn measure;
    void          *mctx;
    int32_t        line_height;
} lay_ctx;

static inline int32_t lay_max(int32_t a, int32_t b) { return a > b ? a : b; }
static inline int32_t lay_min(int32_t a, int32_t b) { return a < b ? a : b; }
static inline int32_t lay_def(int32_t v, int32_t d) { return v == LAY_AUTO ? d : v; }

static inline int32_t lay_collapse(int32_t a, int32_t b) {
    int32_t pos = lay_max(a > 0 ? a : 0, b > 0 ? b : 0);
    int32_t neg = lay_min(a < 0 ? a : 0, b < 0 ? b : 0);
    return pos + neg;
}

static inline void lay_solve_width(const lay_box *b, int32_t avail,
                                   int32_t *out_ml, int32_t *out_mr, int32_t *out_w) {
    int32_t bl = b->border.left + b->padding.left;
    int32_t br = b->border.right + b->padding.right;
    int32_t ml = b->margin.left, mr = b->margin.right, w = b->width;

    int ml_auto = (ml == LAY_AUTO), mr_auto = (mr == LAY_AUTO), w_auto = (w == LAY_AUTO);
    if (ml_auto) ml = 0;
    if (mr_auto) mr = 0;

    if (w_auto) {
        w = avail - ml - mr - bl - br;
        if (w < 0) w = 0;
    } else {
        int32_t slack = avail - (ml + bl + w + br + mr);
        if (ml_auto && mr_auto)      {
            if (slack <= 0) { ml = 0; mr = 0; }
            else            { ml = slack / 2; mr = slack - ml; }
        } else if (ml_auto)          { ml = slack; }
        else if (mr_auto)            { mr = slack; }
        else                         { mr += slack; }
    }
    *out_ml = ml; *out_mr = mr; *out_w = w;
}

static inline int32_t lay_inline_lines(lay_ctx *c, const lay_box *b, int32_t cw) {
    if (!b->text || b->textlen <= 0) return 0;
    if (cw <= 0) return 1;

    int32_t lines = 1, used = 0, i = 0;
    while (i < b->textlen) {
        while (i < b->textlen && b->text[i] == ' ') i++;
        if (i >= b->textlen) break;
        int32_t start = i;
        while (i < b->textlen && b->text[i] != ' ') i++;
        int32_t wlen = i - start;
        int32_t ww   = c->measure(c->mctx, b->text + start, wlen);
        int32_t sw   = (used > 0) ? c->measure(c->mctx, " ", 1) : 0;

        if (used > 0 && used + sw + ww > cw) {
            lines++;
            used = ww;
        } else {
            used += sw + ww;
        }
    }
    return lines;
}

static inline int32_t lay_block(lay_ctx *c, int32_t idx, int32_t x, int32_t y,
                                int32_t avail, int depth);

static inline int32_t lay_first_inflow(lay_ctx *c, int32_t idx) {
    if (idx < 0 || idx >= c->nboxes) return -1;
    int32_t ci = c->boxes[idx].first_child;
    int guard = 0;
    while (ci >= 0 && ci < c->nboxes && c->boxes[ci].display == LAY_NONE
           && guard++ < c->nboxes)
        ci = c->boxes[ci].next_sibling;
    return (ci >= 0 && ci < c->nboxes) ? ci : -1;
}

static inline int32_t lay_margin_top(lay_ctx *c, int32_t idx) {
    int32_t m = 0;
    for (int d = 0; d < LAY_MAX_DEPTH && idx >= 0 && idx < c->nboxes; d++) {
        lay_box *b = &c->boxes[idx];
        if (b->display == LAY_NONE) break;
        m = lay_collapse(m, b->margin.top == LAY_AUTO ? 0 : b->margin.top);
        if (b->border.top || b->padding.top) break;
        int32_t ci = lay_first_inflow(c, idx);
        if (ci < 0) break;
        idx = ci;
    }
    return m;
}

static inline int32_t lay_block_children(lay_ctx *c, const lay_box *parent,
                                         int32_t cx, int32_t cy, int32_t cw,
                                         int depth, int skip_first_top,
                                         int32_t *out_last_margin) {
    int32_t yy = cy, prev_margin = 0, height = 0;
    int first = 1;
    *out_last_margin = 0;

    for (int32_t ci = parent->first_child; ci >= 0; ) {
        if (ci >= c->nboxes) break;
        lay_box *ch = &c->boxes[ci];
        int32_t next = ch->next_sibling;
        if (ch->display == LAY_NONE) { ci = next; continue; }

        int32_t mt = (first && skip_first_top) ? 0 : lay_margin_top(c, ci);
        yy += lay_collapse(prev_margin, mt);
        first = 0;

        int32_t mbh = lay_block(c, ci, cx, yy, cw, depth + 1);
        yy += mbh;
        height = yy - cy;

        prev_margin  = (ch->margin.bottom == LAY_AUTO) ? 0 : ch->margin.bottom;
        ci = next;
    }
    *out_last_margin = prev_margin;
    return height;
}

static inline int32_t lay_block(lay_ctx *c, int32_t idx, int32_t x, int32_t y,
                                int32_t avail, int depth) {
    if (idx < 0 || idx >= c->nboxes) return 0;
    lay_box *b = &c->boxes[idx];
    if (b->display == LAY_NONE) { b->x = b->y = b->cw = b->ch = b->mbh = 0; return 0; }
    if (depth >= LAY_MAX_DEPTH) {
        b->x = x; b->y = y; b->cw = 0; b->ch = 0; b->mbh = 0; return 0;
    }

    int32_t ml, mr, w;
    lay_solve_width(b, avail, &ml, &mr, &w);

    b->x  = x + ml + b->border.left + b->padding.left;
    b->y  = y + b->border.top + b->padding.top;
    b->cw = w;

    int32_t content_h = 0;
    b->nlines = 0;
    if (b->first_child >= 0) {
        int32_t last_margin = 0;
        int skip_first_top = (b->border.top == 0 && b->padding.top == 0);
        content_h = lay_block_children(c, b, b->x, b->y, b->cw, depth,
                                       skip_first_top, &last_margin);
        if (!(b->border.bottom == 0 && b->padding.bottom == 0 && b->height == LAY_AUTO))
            content_h += last_margin;
        if (content_h < 0) content_h = 0;
    } else if (b->text && b->textlen > 0) {
        b->nlines = lay_inline_lines(c, b, b->cw);
        content_h  = b->nlines * c->line_height;
    }

    b->ch = (b->height == LAY_AUTO) ? content_h : b->height;

    b->mbh = b->border.top + b->padding.top + b->ch
           + b->padding.bottom + b->border.bottom;
    return b->mbh;
}

static inline int32_t lay_layout(lay_ctx *c, int32_t vw) {
    if (!c || !c->boxes || c->nboxes <= 0 || !c->measure) return 0;
    if (c->line_height <= 0) c->line_height = 1;
    lay_box *r = &c->boxes[0];
    int32_t mt = lay_margin_top(c, 0);
    int32_t mb = (r->margin.bottom == LAY_AUTO) ? 0 : r->margin.bottom;
    int32_t h  = lay_block(c, 0, 0, mt, vw, 0);
    return mt + h + mb;
}

#endif
