#pragma once
#include <stdint.h>

void acpi_init(void);

enum { AML_SCOPE = 1, AML_DEVICE, AML_METHOD, AML_NAME, AML_REGION,
       AML_FIELD, AML_PROC, AML_POWERRES, AML_THERMAL, AML_MUTEX, AML_EVENT };
