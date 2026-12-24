#!/bin/sh
set -e
cd "$(dirname "$0")/.."
CC=${CC:-gcc}
SAN="-fsanitize=address,undefined -fno-sanitize-recover=all"
echo "building host image decoders (ASan+UBSan)..."
$CC -std=gnu11 -O1 $SAN -Ikernel/include \
    tests/img/img_test.c kernel/jpeg.c kernel/png.c kernel/gif.c kernel/bmp.c build/cargo/debug/libhost_c.a \
    -o /tmp/osdev_img_test
echo "running image-decoder regression + fuzz..."
if /tmp/osdev_img_test; then
    echo "PASS: image decoders (ASan/UBSan clean on the M422 DRI PoC + fuzz)"
else
    echo "FAIL: image-decoder test aborted (ASan/UBSan caught a memory error)"; exit 1
fi
