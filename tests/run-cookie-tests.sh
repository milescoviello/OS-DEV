#!/bin/sh
set -e
cd "$(dirname "$0")/.."
OUT=$(mktemp /tmp/osdev_cookie.XXXXXX)
trap 'rm -f "$OUT"' EXIT
${CC:-gcc} -std=gnu11 -O1 -fsanitize=address,undefined -fno-sanitize-recover=all tests/cookie/cookie_test.c -o "$OUT"
if "$OUT"; then echo "PASS: cookie jar (ASan/UBSan clean)"; else echo "FAIL: cookie jar"; exit 1; fi
