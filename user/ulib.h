#ifndef ULIB_H
#define ULIB_H

void *malloc(unsigned long bytes);
void *calloc(unsigned long count, unsigned long bytes);
void *realloc(void *start, unsigned long bytes);
void free(void *start);
void *memcpy(void *to, const void *from, unsigned long len);
void *memmove(void *to, const void *from, unsigned long len);
void *memset(void *to, int value, unsigned long len);
int memcmp(const void *a, const void *b, unsigned long len);

void print(const char *text);
int readline(char *room, int len);

int sys_clear(void);
__attribute__((noreturn)) void sys_exit(int code);
int sys_getarg(char *room, int most);
int sys_getkbevent(void);
int sys_gfx_blit(const void *pixels);
int sys_gfx_init(int width, int height);
long sys_list(void *room, unsigned long len);
void sys_mouse_rel(int *right, int *down);
int sys_pcm_avail(void);
int sys_pcm_stream(const void *frames, int count);
int sys_pollkey(void);
long sys_readfile(const char *name, void *room, unsigned long len);
int sys_setcolor(int color);
int sys_setkbmode(int is_raw);
int sys_sleep(int ms);
unsigned long sys_uptime_ms(void);
long sys_write(int descriptor, const void *bytes, unsigned long len);
long sys_writefile(const char *name, const void *bytes, unsigned long len);

#endif
