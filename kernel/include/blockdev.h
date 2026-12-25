#pragma once
#include <stdint.h>
#include "partition.h"

#define BLOCKDEV_SECSZ   512





void blockdev_selftest(void);
void blockdev_readers_check(void);

void blockdev_enumerate(void);


void blockdev_mount_paths_report(void);
