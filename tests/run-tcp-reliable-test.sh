#!/bin/sh
set -e
cd "$(dirname "$0")/.."
CC=${CC:-gcc}
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT

SAN="-fsanitize=address,undefined -fno-sanitize-recover=all"
$CC -std=gnu11 -O1 -g $SAN -fno-stack-protector -Ikernel -Ikernel/include \
    tests/net/tcp_reliable_test.c build/cargo/debug/libhost_c.a -o "$OUT/tcprel"

"$OUT/tcprel"
echo "tcpreliabletest: OK"
