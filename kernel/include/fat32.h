#pragma once
#include <stdint.h>

int  fat32_mount(void);

void fat32_journal_selftest(void);
void journal_selftest(void);
