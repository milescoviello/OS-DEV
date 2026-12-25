#pragma once

static inline int lc(int c) { return (c >= 'A' && c <= 'Z') ? c + 32 : c; }

int find_attr(const char *a, int n, const char *name, const char **val, int *vlen);

int has_attr(const char *a, int n, const char *name);

int attr_int(const char *a, int n, const char *name);

int find_href(const char *a, int n, const char **val, int *vlen);
