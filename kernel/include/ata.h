#pragma once
#include <stdint.h>

int ata_read(uint32_t lba, uint8_t count, void *buf);
int ata_write(uint32_t lba, uint8_t count, const void *buf);
void ata_cache_flush(void);

void ata_cache_selftest(void);
void ata_dma_selftest(void);
void ata_lba48_selftest(void);
void ata_diskbench(void);

void ata_io_stats(uint64_t *cmds, uint64_t *sectors, uint64_t *hits,
                  uint64_t *cyc_xfer, uint64_t *cyc_hit);
uint64_t ata_dma_commands(void);
uint64_t ata_dma_short_count(void);
void ata_error_counts(uint64_t *retries, uint64_t *failures);
void ata_last_failure(unsigned *stage, unsigned *status, unsigned *error);
const char *ata_fail_stage_name(void);
