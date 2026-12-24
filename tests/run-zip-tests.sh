#!/bin/sh
set -e
cd "$(dirname "$0")/.."
CC=${CC:-gcc}
SAN="-fsanitize=address,undefined -fno-sanitize-recover=all"
echo "building host ZIP extractor + inflate decoder (ASan+UBSan)..."
$CC -std=gnu11 -O1 $SAN -Ikernel/include \
    tests/zip/zip_test.c build/cargo/debug/libhost_c.a \
    -o /tmp/osdev_zip_test
echo "running ZIP extraction + fuzz/corrupt test..."
if /tmp/osdev_zip_test "$@"; then
    echo "PASS: ZIP extractor (exact extraction + fuzz/corrupt safe, ASan/UBSan clean)"
else
    echo "FAIL: ZIP test aborted (extraction mismatch or ASan/UBSan memory error)"; exit 1
fi
