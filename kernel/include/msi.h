#pragma once
#include <stdint.h>
#include "interrupts.h"
#include "pci.h"

int msi_x_available(const pci_device_t *device, int *table_size);
int msi_alloc_vector(irq_handler_fn handler);
int msi_x_route(const pci_device_t *device, int entry, uint8_t vector);
