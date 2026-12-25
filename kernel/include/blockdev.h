#pragma once
#include <stdint.h>
#include "partition.h"

#define BLOCKDEV_SECSZ   512

typedef struct {
    const char *name;
    uint64_t    sectors;
    uint64_t    rd_ios, rd_sectors, wr_ios, wr_sectors;
} blockdev_t;

int blockdev_init(void);

int blockdev_count(void);

blockdev_t *blockdev_get(int i);

int blockdev_read(int i, uint64_t lba, uint32_t count, void *buf);
void blockdev_drop_mount_caches(int midx);

int blockdev_write(int i, uint64_t lba, uint32_t count, const void *buf);

int blockdev_cache_format(char *out, int max);

const char *blockdev_fail_why(void);
void blockdev_fail_operands(int *dev, uint64_t *lba, uint32_t *count, uint64_t *cap);

void blockdev_selftest(void);
void blockdev_readers_check(void);

void blockdev_enumerate(void);

int blockdev_format(char *out, int max);

int  blockdev_mount_count(void);
unsigned long blockdev_mount_errors(void);
const char *blockdev_mount_last_error(void);
void blockdev_mount_paths_report(void);
int  blockdev_mount_index(const char *name);
int  blockdev_mount_list(int i, const char *subpath, fatvol_dirent *out, int max);
long blockdev_mount_read(int i, const char *path, void *buf, unsigned long max);
long blockdev_mount_pread(int i, const char *path, void *buf, unsigned long max, unsigned long offset);
long blockdev_mount_write(int i, const char *path, const void *buf, unsigned long len);
long blockdev_mount_pwrite(int i, const char *path, const void *buf, unsigned long len, uint64_t off);
long blockdev_mount_remove(int i, const char *path);
long blockdev_mount_mkdir(int i, const char *path);
long blockdev_mount_symlink(int i, const char *path, const char *target);
long blockdev_mount_readlink(int i, const char *path, void *buf, unsigned long max);
int  blockdev_mount_link_stat(int i, const char *path, uint32_t *out_size, uint32_t *out_ino,
                              uint32_t *out_mtime, uint32_t *out_nlink, uint32_t *out_mode);
long blockdev_mount_link(int i, const char *oldpath, const char *newpath);
long blockdev_mount_rename(int i, const char *oldpath, const char *newpath);
long blockdev_mount_rename2(int i, const char *oldpath, const char *newpath, int flags);
long blockdev_mount_truncate(int i, const char *path, uint64_t newlen);
long blockdev_mount_seek_data_hole(int i, const char *path, long off, int find_hole);
long blockdev_mount_utimes(int i, const char *path, long atime, long mtime);
long blockdev_mount_chmod(int i, const char *path, uint32_t mode);
long blockdev_mount_chown(int i, const char *path, long uid, long gid);
int  blockdev_mount_fiemap(int i, const char *path, ext2_extent_t *out, int max);
long blockdev_mount_punch(int i, const char *path, uint64_t offset, uint64_t len);
long blockdev_mount_setxattr(int i, const char *path, const char *name, const void *val, unsigned long vlen);
long blockdev_mount_getxattr(int i, const char *path, const char *name, void *out, unsigned long max);
long blockdev_mount_listxattr(int i, const char *path, char *out, unsigned long max);
long blockdev_mount_removexattr(int i, const char *path, const char *name);
int  blockdev_mount_isdir(int i, const char *path);
int  blockdev_mount_stat(int i, const char *path, uint32_t *out_size, int *out_isdir, uint32_t *out_ino, uint32_t *out_mtime, uint32_t *out_nlink, uint32_t *out_mode);
int  blockdev_mounts_format(char *out, int max);
int  blockdev_losetup(uint8_t *data, uint64_t len);
