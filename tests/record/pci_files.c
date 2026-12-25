#include "record.h"
#include "pcifs.c"

uint32_t pci_read32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off) {
    uint32_t mixed = ((uint32_t)bus << 16 | (uint32_t)slot << 11 | (uint32_t)func << 8 | off) * 0x9E3779B1u;
    return mixed << 7 | mixed >> 25;
}
int pci_collect(pci_device_t *out, int max) {
    for (int i = 0; i < 70 && i < max; i++)
        out[i] = (pci_device_t){ i / 32, i % 32, i % 8, 0x8000 + i, 0x100 * i, i, i + 1, i + 2, 1 };
    return 70;
}

int main(void) {
    static const char *const names[] = {
        "00:00.0/vendor", "00:1f.3/device", "02:1F.7/class", "ff:0a.1/irq", "00:02.0/bars", "00:03.0/config",
    };
    static char out[4096];
    for (int i = 0; i < 6; i++) record(names[i], out, pcifs_read(names[i], out, sizeof out));
    record("list", out, pcifs_read("", out, sizeof out));
    return 0;
}
