#!/bin/sh
set -e
cd "$(dirname "$0")/.."
PATH=$PATH:/usr/sbin:/sbin
for tool in "${CARGO:-cargo}" mke2fs e2fsck debugfs; do
    command -v "$tool" >/dev/null 2>&1 || { echo "SKIP: ext2test ($tool not found)"; exit 0; }
done
"${CARGO:-cargo}" test --quiet -p disk --test ext2_tools -- --ignored
echo "PASS: ext2 volumes are clean after random changes, and hold what was written"
