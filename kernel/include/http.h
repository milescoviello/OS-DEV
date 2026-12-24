#pragma once

int http_is_chunked(const char *raw, int hdr_end);

int http_dechunk(char *body, int len, unsigned cap);

int http_find_loc(const char *raw, int n, char *out, int max);
