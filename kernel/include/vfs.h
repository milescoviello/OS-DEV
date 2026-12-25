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
void vfs_overlay_mount(const char *lower, const char *upper);
struct app;
void vfs_cwd_inherit(struct app *child);
int  vfs_cwd_set_for(struct app *a, const char *abs);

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
long vfs_truncate(const char *path, uint64_t newlen);
long vfs_seek_data_hole(const char *path, long off, int find_hole);
long vfs_utimes(const char *path, long atime, long mtime);
long vfs_chmod(const char *path, uint32_t mode);
long vfs_chown(const char *path, long uid, long gid);
struct statx;
int  vfs_stat(const char *path, struct statx *st);
int  vfs_lstat(const char *path, struct statx *st);
int  vfs_fiemap(const char *path, ext2_extent_t *out, int max);
long vfs_punch_hole(const char *path, uint64_t offset, uint64_t len);
long vfs_setxattr(const char *path, const char *name, const void *val, unsigned long vlen);
long vfs_getxattr(const char *path, const char *name, void *out, unsigned long max);
long vfs_listxattr(const char *path, char *out, unsigned long max);
long vfs_removexattr(const char *path, const char *name);
int  vfs_bind(const char *from, const char *to);
int  vfs_unshare(void);
int  vfs_ready(const char *name);
int  vfs_chdir(const char *path);
long vfs_tree(char *out, int max);
void vfs_df(uint64_t *freeb, uint64_t *totalb);
long vfs_find(const char *want, char *out, int max);
long vfs_rename(const char *path, const char *newname);
void vfs_drop_caches_for(const char *abs);
void files_selftest(void);
