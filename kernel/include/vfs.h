#pragma once
#include <stdint.h>
#include "partition.h"

typedef struct {
    char     name[256];
    uint32_t size;
    uint16_t date, time;
} vfs_dirent;

long vfs_pread(const char *name, void *buf, unsigned long max, uint64_t off);
#define VFS_PWRITE_UNSUPPORTED (-2L)
#define VFS_PATH_MAX 256
long vfs_pwrite(const char *name, const void *buf, unsigned long len, uint64_t off);
struct app;

int  vfs_list(vfs_dirent *out, int max);
int  vfs_list_path(const char *path, vfs_dirent *out, int max);
long vfs_read(const char *name, void *buf, unsigned long max);
long vfs_write(const char *name, const void *buf, unsigned long len);
long vfs_remove(const char *name);
long vfs_mkdir(const char *path);
long vfs_symlink(const char *linkpath, const char *target);
long vfs_readlink(const char *path, void *buf, unsigned long max);
long vfs_link(const char *oldpath, const char *newpath);
long vfs_rename_path(const char *oldpath, const char *newpath);
long vfs_rename2(const char *oldpath, const char *newpath, int flags);
long vfs_utimes(const char *path, long atime, long mtime);
struct statx;
int  vfs_stat(const char *path, struct statx *st);
int  vfs_lstat(const char *path, struct statx *st);
int  vfs_fiemap(const char *path, ext2_extent_t *out, int max);
int  vfs_chdir(const char *path);
void vfs_df(uint64_t *freeb, uint64_t *totalb);
long vfs_rename(const char *path, const char *newname);
void files_selftest(void);
