#pragma once
#include <stdint.h>
#include "partition.h"

#define BLOCKDEV_SECSZ   512





void blockdev_selftest(void);
void blockdev_readers_check(void);

void blockdev_enumerate(void);


const char *blockdev_mount_last_error(void);
void blockdev_mount_paths_report(void);
