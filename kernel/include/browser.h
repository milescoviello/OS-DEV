#pragma once
#include <stdint.h>

typedef struct browser browser_t;

browser_t *browser_create(const char *url);
void browser_poll(browser_t *b);
void browser_render(browser_t *b, uint32_t *pixels, int w, int h);
void browser_key(browser_t *b, int key);
void browser_click(browser_t *b, int x, int y);
