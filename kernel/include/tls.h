#pragma once
#include <stdint.h>

int tls_get(const char *host, const char *path, uint8_t *out, int max);
int tls_get_sse(const char *host, const char *path, uint8_t *out, int max);
int tls_post(const char *host, const char *path, const char *ctype, const char *body, int bodylen, uint8_t *out, int max);

int  tls_ws_open(const char *host);
int  tls_ws_write(const uint8_t *data, int len);
int  tls_ws_read(uint8_t *out, int max);
void tls_ws_close(void);

const char *tls_fail_reason(void);
int tls_cert_status(void);

int tls_chain_anchored(void);

int tls_host_match(void);

const char *tls_leaf_cn(void);
const char *tls_leaf_expiry(void);
