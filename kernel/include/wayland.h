#pragma once
#include <stdint.h>

extern int g_wl_drm_enable;
int wayland_start(void);
unsigned wayland_clients(void);
unsigned wayland_messages(void);
unsigned wayland_commits(void);
void wayland_largest_window(uint32_t *width, uint32_t *height);
int wayland_shows_page(uint32_t color);
void wayland_poke_center(void);
