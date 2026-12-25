#pragma once
#include "syscall.h"

int sem_named_open(const char *name, int oflag, unsigned int value);
int sem_named_close(int idx);
int sem_named_unlink(const char *name);
int sem_named_wait(int idx);
int sem_named_trywait(int idx);
int sem_named_post(int idx);
int sem_named_getvalue(int idx, int *out);
