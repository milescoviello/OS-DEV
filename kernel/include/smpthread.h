#pragma once

typedef struct smp_thread smp_thread_t;
typedef void (*smp_thread_fn)(void *arg);

smp_thread_t *smp_thread_spawn(smp_thread_fn fn, void *arg);

void smp_thread_yield(void);

void smp_thread_join(smp_thread_t *t);
