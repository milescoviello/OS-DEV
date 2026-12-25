#pragma once
#include <stdint.h>

int  fat32_mount(void);
uint32_t fat32_get_cwd(void);
void fat32_set_cwd(uint32_t cluster);

void fat32_journal_selftest(void);
void journal_selftest(void);
