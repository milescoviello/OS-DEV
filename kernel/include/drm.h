#pragma once
#include <stdint.h>

int  drm_is_node_path(const char *path);
long drm_ioctl(int fd, unsigned long req, void *uarg);
int  drm_open_node(void);
void drm_close_node(int id);

uint64_t drm_map_frame_ref(int node, uint64_t off, uint64_t page);
uint64_t drm_map_size(int node, uint64_t off);

int app_drm_prime_fd(uint32_t bo_handle);
int app_drm_prime_handle_of(int fd);
