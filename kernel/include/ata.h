#pragma once
#include <stdint.h>


void ata_cache_selftest(void);
void ata_dma_selftest(void);
void ata_lba48_selftest(void);
void ata_diskbench(void);

void ata_io_stats(uint64_t *cmds, uint64_t *sectors, uint64_t *hits,
                  uint64_t *cyc_xfer, uint64_t *cyc_hit);
uint64_t ata_dma_commands(void);
