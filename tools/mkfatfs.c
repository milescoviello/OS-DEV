#include <ctype.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define SECTOR        512
#define TOTAL_SECTORS 131072
#define JOURNAL_SECTORS 128
#define FS_SECTORS      (TOTAL_SECTORS - JOURNAL_SECTORS)
#define RESERVED      32
#define NUM_FATS      2
#define SPC           1

#define CLUSTER_BYTES (SPC * SECTOR)
#define DIR_PER_CLUSTER (CLUSTER_BYTES / 32)

static uint8_t *img;

static void put16(uint8_t *p, uint16_t v) { p[0] = v; p[1] = v >> 8; }
static void put32(uint8_t *p, uint32_t v) { p[0] = v; p[1] = v >> 8; p[2] = v >> 16; p[3] = v >> 24; }

struct entry { char name83[12]; uint8_t *data; uint32_t len; };

static void set_name(struct entry *e, const char *path) {
    const char *name = strrchr(path, '/') ? strrchr(path, '/') + 1 : path, *dot = strrchr(name, '.');
    size_t stem = dot ? (size_t)(dot - name) : strlen(name), ext = dot ? strlen(dot + 1) : 0;
    if (stem == 0 || stem > 8 || ext > 3) {
        fprintf(stderr, "mkfatfs: %s does not fit an 8.3 name\n", path);
        exit(1);
    }
    memset(e->name83, ' ', 11);
    for (size_t i = 0; i < stem; i++) e->name83[i] = (char)toupper((unsigned char)name[i]);
    for (size_t i = 0; i < ext; i++) e->name83[8 + i] = (char)toupper((unsigned char)dot[1 + i]);
}

static void load(struct entry *e, const char *path) {
    set_name(e, path);
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); exit(1); }
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    rewind(f);
    e->data = malloc(size > 0 ? (size_t)size : 1);
    e->len = (uint32_t)size;
    if (!e->data || fread(e->data, 1, (size_t)size, f) != (size_t)size) { perror(path); exit(1); }
    fclose(f);
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s OUTPUT.img FILE...\n", argv[0]);
        return 1;
    }

    uint32_t fatsz = 1, clusters;
    for (;;) {
        uint32_t data = FS_SECTORS - RESERVED - NUM_FATS * fatsz;
        clusters = data / SPC;
        uint32_t need = ((clusters + 2) * 4 + SECTOR - 1) / SECTOR;
        if (need <= fatsz) break;
        fatsz = need;
    }

    uint32_t fat_start  = RESERVED;
    uint32_t data_start = RESERVED + NUM_FATS * fatsz;

    img = calloc(TOTAL_SECTORS, SECTOR);
    if (!img) { perror("calloc"); return 1; }

    uint8_t *b = img;
    b[0] = 0xEB; b[1] = 0x58; b[2] = 0x90;
    memcpy(b + 3, "OSDEV1.0", 8);
    put16(b + 11, SECTOR);
    b[13] = SPC;
    put16(b + 14, RESERVED);
    b[16] = NUM_FATS;
    put16(b + 17, 0);
    put16(b + 19, 0);
    b[21] = 0xF8;
    put16(b + 22, 0);
    put16(b + 24, 32);
    put16(b + 26, 2);
    put32(b + 28, 0);
    put32(b + 32, FS_SECTORS);
    put32(b + 36, fatsz);
    put16(b + 40, 0);
    put16(b + 42, 0);
    put32(b + 44, 2);
    put16(b + 48, 1);
    put16(b + 50, 6);
    b[64] = 0x80;
    b[66] = 0x29;
    put32(b + 67, 0x12345678);
    memcpy(b + 71, "OSDEV VOL  ", 11);
    memcpy(b + 82, "FAT32   ", 8);
    put16(b + 510, 0xAA55);

    uint32_t *fat = calloc(clusters + 2, sizeof(uint32_t));
    fat[0] = 0x0FFFFFF8;
    fat[1] = 0x0FFFFFFF;

    int ne = argc - 2;
    struct entry *ent = calloc((size_t)ne, sizeof *ent);
    if (!ent) { perror("calloc"); return 1; }
    for (int i = 0; i < ne; i++) load(&ent[i], argv[2 + i]);

    uint32_t rootcl = (uint32_t)ne / DIR_PER_CLUSTER + 1;
    if (rootcl > clusters) {
        fprintf(stderr, "mkfatfs: %u files need a %u-cluster root, volume holds %u\n",
                (unsigned)ne, rootcl, clusters);
        return 1;
    }
    for (uint32_t c = 0; c < rootcl; c++)
        fat[2 + c] = (c == rootcl - 1) ? 0x0FFFFFFF : (2 + c + 1);

    uint32_t next_cluster = 2 + rootcl;

    uint16_t fdate, ftime;
    {
        time_t now;
        const char *sde = getenv("SOURCE_DATE_EPOCH");
        if (sde && *sde) now = (time_t)strtoll(sde, NULL, 10);
        else             now = time(NULL);
        struct tm tmv, *tm = gmtime(&now);
        if (tm) tmv = *tm; else memset(&tmv, 0, sizeof tmv);
        int y = tmv.tm_year + 1900 - 1980;
        if (y < 0) y = 0;
        if (y > 127) y = 127;
        fdate = (uint16_t)((y << 9) | ((tmv.tm_mon + 1) << 5) | tmv.tm_mday);
        ftime = (uint16_t)((tmv.tm_hour << 11) | (tmv.tm_min << 5) | (tmv.tm_sec / 2));
    }

    for (int i = 0; i < ne; i++) {
        uint32_t len = ent[i].len;
        uint32_t need = len ? (len + CLUSTER_BYTES - 1) / CLUSTER_BYTES : 1;
        if (next_cluster + need - 1 > clusters + 1) {
            fprintf(stderr, "mkfatfs: out of space writing %.11s (needs %u clusters)\n",
                    ent[i].name83, need);
            return 1;
        }
        uint32_t first = next_cluster;
        for (uint32_t c = 0; c < need; c++) {
            uint32_t cl = next_cluster++;
            fat[cl] = (c == need - 1) ? 0x0FFFFFFF : cl + 1;
            uint8_t *data = img + ((uint64_t)data_start + (cl - 2) * SPC) * SECTOR;
            uint32_t off = c * CLUSTER_BYTES, n = len - off;
            if (n > CLUSTER_BYTES) n = CLUSTER_BYTES;
            memcpy(data, ent[i].data + off, n);
        }
        uint8_t *de = img + ((uint64_t)data_start + (uint32_t)(i / DIR_PER_CLUSTER) * SPC) * SECTOR
                          + (i % DIR_PER_CLUSTER) * 32;
        memcpy(de, ent[i].name83, 11);
        de[11] = 0x20;
        put16(de + 14, ftime);
        put16(de + 16, fdate);
        put16(de + 18, fdate);
        put16(de + 22, ftime);
        put16(de + 24, fdate);
        put16(de + 20, (uint16_t)(first >> 16));
        put16(de + 26, (uint16_t)(first & 0xFFFF));
        put32(de + 28, len);
    }

    for (int f = 0; f < NUM_FATS; f++) {
        uint8_t *dst = img + (uint64_t)(fat_start + f * fatsz) * SECTOR;
        for (uint32_t i = 0; i < clusters + 2; i++)
            put32(dst + i * 4, fat[i]);
    }

    FILE *out = fopen(argv[1], "wb");
    if (!out) { perror("fopen"); return 1; }
    fwrite(img, SECTOR, TOTAL_SECTORS, out);
    fclose(out);

    printf("mkfatfs: wrote %s (%d sectors, fatsz=%u, %d files)\n",
           argv[1], TOTAL_SECTORS, fatsz, ne);
    return 0;
}
