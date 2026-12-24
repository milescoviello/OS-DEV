#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
if ! command -v "$QEMU" >/dev/null 2>&1; then echo "SKIP: layout-render test ($QEMU not found)"; exit 0; fi
if ! command -v python3 >/dev/null 2>&1; then echo "SKIP: layout-render test (python3 not found)"; exit 0; fi

OUT=$(mktemp -d /tmp/osdev_layrender.XXXXXX)
cleanup() { rc=$?; rm -rf "$OUT"; exit "$rc"; }
trap cleanup EXIT

echo "booting the desktop headlessly and opening LAYCHK.HTM..."
python3 tools/osdrive.py --out "$OUT" --boot-timeout 290 -c '
sleep 4;
key f9;
sleep 1.5;
key ret;
sleep 4;
key slash;
sleep 1.5;
type file:LAYCHK.HTM;
sleep 1.5;
key ret;
sleep 5;
shot p1a.ppm;
sleep 4;
shot p1b.ppm;
key slash;
sleep 1.5;
type file:LAYCHK2.HTM;
sleep 1.5;
key ret;
sleep 5;
shot p2a.ppm;
sleep 4;
shot p2b.ppm;
key slash;
sleep 1.5;
type file:LAYCHK3.HTM;
sleep 1.5;
key ret;
sleep 5;
shot p3a.ppm;
sleep 4;
shot p3b.ppm;
key slash;
sleep 1.5;
type file:LAYCHK4.HTM;
sleep 1.5;
key ret;
sleep 5;
shot p4a.ppm;
sleep 4;
shot p4b.ppm;
key slash;
sleep 1.5;
type file:LAYCHK5.HTM;
sleep 1.5;
key ret;
sleep 5;
shot p5a.ppm;
sleep 4;
shot p5b.ppm' >/dev/null 2>&1 || true

dumps=""
for f in p1a p1b p2a p2b p3a p3b p4a p4b p5a p5b; do
    [ -f "$OUT/$f.ppm" ] && dumps="$dumps $OUT/$f.ppm"
done
if [ -z "$dumps" ]; then
    echo "FAIL: no framebuffer dump produced (boot or navigation failed)"; exit 1
fi

echo "checking solved box-model geometry (merged across the captures)..."
python3 tests/layoutrender/check_geometry.py $dumps && rc=0 || rc=$?

if [ "$rc" = 0 ]; then
    echo "PASS: browser box-model geometry (§10.3.3 used widths incl. padding, auto-margin centring + left/right alignment, box-sizing, margin-bottom, nested background inset, border encloses the padding box)"
else
    echo "FAIL: browser box-model geometry regressed"; exit 1
fi
