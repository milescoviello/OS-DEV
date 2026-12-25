#pragma once
#include <stdint.h>
#include "partition.h"

#define BLOCKDEV_SECSZ   512

int blockdev_init(void);

int blockdev_read(int i, uint64_t lba, uint32_t count, void *buf);

int blockdev_write(int i, uint64_t lba, uint32_t count, const void *buf);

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
int  blockdev_mounts_format(char *out, int max);
int  blockdev_losetup(uint8_t *data, uint64_t len);
