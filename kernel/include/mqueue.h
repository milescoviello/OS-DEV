#pragma once

int  mqueue_open(const char *name, int maxmsg, int msgsize);
long mqueue_send(int idx, const void *buf, unsigned long len, unsigned int prio);
long mqueue_receive(int idx, void *buf, unsigned long max, unsigned int *prio_out);
int  mqueue_format(char *out, int max);
int  mqueue_getattr(int idx, long *flags, long *maxmsg, long *msgsize, long *curmsgs);
int  mqueue_setattr(int idx, long new_flags, long *old_flags_out);
int  mqueue_unlink(const char *name);
