#pragma once
#include <stdint.h>
#include <stddef.h>

int ecdsa_p256_verify_der(const uint8_t *pub, size_t publen,
                          const uint8_t hash[32], const uint8_t *der, size_t derlen);

int ecdsa_p384_verify_der(const uint8_t *pub, size_t publen,
                          const uint8_t hash[48], const uint8_t *der, size_t derlen);
