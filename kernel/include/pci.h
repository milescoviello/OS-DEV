#pragma once
#include <stdint.h>

typedef struct {
    uint8_t  bus, slot, func;
    uint16_t vendor_id, device_id;
    uint8_t  class_id, subclass, prog_if;
    int      valid;
} pci_device_t;

uint32_t pci_read32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
void     pci_write32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);

uint8_t  pci_read8 (uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
uint16_t pci_read16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
void     pci_write8 (uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint8_t v);
void     pci_write16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint16_t v);

uint8_t  pci_find_cap(const pci_device_t *d, uint8_t cap_id);

pci_device_t pci_find(uint16_t vendor, uint16_t device);

pci_device_t pci_find_class(uint8_t class_id, uint8_t subclass, uint8_t prog_if);

uint32_t pci_bar(const pci_device_t *d, int bar);
uint8_t  pci_irq_line(const pci_device_t *d);
void     pci_enable_bus_master(const pci_device_t *d);

void     pci_enumerate(void);

int      pci_collect(pci_device_t *out, int max);
void     pci_selftest(void);

int      pcifs_read(const char *sub, char *buf, int max);
