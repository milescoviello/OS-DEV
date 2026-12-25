#pragma once
#include <stdint.h>
#include "syscall.h"

int sysv_semget(int key, int nsems, int flags);
int sysv_semop(int id, struct sembuf *sops, unsigned nsops);
int sysv_semctl(int id, int semnum, int cmd, int arg);
int sysv_sem_format(char *out, int max);

int sysv_msgget(int key, int flags);
int sysv_msgsnd(int id, long mtype, const void *data, int len, int flags);
int sysv_msgrcv(int id, long mtyp, void *out, int max, long *mtype_out, int flags);
int sysv_msgctl(int id, int cmd);
int sysv_msg_format(char *out, int max);

int      sysv_shmget(int key, uint64_t size, int flags);
uint64_t sysv_shmat(int id);
int      sysv_shmctl(int id, int cmd);
int      sysv_shm_format(char *out, int max);
