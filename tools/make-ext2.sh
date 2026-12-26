#!/bin/sh
set -e
[ $# -ge 2 ] || { echo "usage: $0 DIRECTORY IMAGE [MKE2FS_FLAG...]" >&2; exit 2; }
directory=$1 image=$2
shift 2
mke2fs "$@" -d "$directory" "$image" >/dev/null
# mke2fs copies the owners too, and Firefox does not start when the home of root belongs to who built the image.
errors=$(find "$directory" -mindepth 1 -printf 'sif "/%P" uid 0\nsif "/%P" gid 0\n' | debugfs -w "$image" 2>&1 >/dev/null |
    grep -v '^debugfs [0-9]') || true
[ -z "$errors" ] || { echo "$errors" | head -5 >&2; exit 1; }
