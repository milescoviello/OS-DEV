#pragma once
#include <stdint.h>

void acpi_init(void);
int  acpi_madt_lapics(uint8_t *ids, int max);
int  acpi_s5_values(void);
void acpi_poweroff(void);
void acpi_reboot(void);

enum { AML_SCOPE = 1, AML_DEVICE, AML_METHOD, AML_NAME, AML_REGION,
       AML_FIELD, AML_PROC, AML_POWERRES, AML_THERMAL, AML_MUTEX, AML_EVENT };
int  aml_count(int type);
int  aml_has(const char *seg4);
int  aml_obj(int i, char *name_out);
long aml_eval_s5(void);
