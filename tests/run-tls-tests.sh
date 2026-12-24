#!/bin/sh
set -e
cd "$(dirname "$0")/.."
CC=${CC:-gcc}
SAN="-fsanitize=address,undefined -fno-sanitize-recover=all"
echo "building host TLS framing parser + real crypto (ASan+UBSan)..."
$CC -std=gnu11 -O1 $SAN -Ikernel/include \
    tests/tls/tls_test.c \
    kernel/x509.c kernel/rootca.c build/cargo/debug/libhost_c.a \
    -o /tmp/osdev_tls_test
echo "running TLS record + cert-chain framing fuzz..."
if /tmp/osdev_tls_test; then
    echo "PASS: TLS framing parsers (ASan/UBSan clean on adversarial records + cert chains)"
else
    echo "FAIL: TLS framing test aborted (ASan/UBSan caught a memory error)"; exit 1
fi
