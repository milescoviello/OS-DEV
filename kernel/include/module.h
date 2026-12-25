#pragma once
#include <stdint.h>

long module_load_named(const void *image, unsigned long len, const char *name);

long module_load_builtin(void);
void module_selftest(void);

int  module_unload(const char *name);

int  module_list(char *buf, int max);
