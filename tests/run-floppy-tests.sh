#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
IMG=build/floppy_test.img
LOG=$(mktemp /tmp/osdev_floppy.XXXXXX.log)
EXP=$(mktemp /tmp/osdev_floppy_exp.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$EXP"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: floppy test ($QEMU not found)"
    exit 0
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "SKIP: floppy test (python3 not found)"
    exit 0
fi

python3 - "$IMG" "$EXP" <<'PY'
import sys
SEC, NSEC = 512, 2880
buf = bytearray(SEC * NSEC)
for s in range(NSEC):
    off = s * SEC
    marker = ("FLOPPY SECTOR %d!" % s).encode()
    buf[off:off+len(marker)] = marker
    for i in range(len(marker), SEC):
        buf[off+i] = (s*13 + i) & 0xFF
with open(sys.argv[1], "wb") as f:
    f.write(buf)
with open(sys.argv[2], "w") as f:
    for s in range(3):
        chk = sum(buf[s*SEC:(s+1)*SEC]) & 0xFFFFFFFF
        f.write("sector %d sum=%08x\n" % (s, chk))
    chk = sum(buf[5*SEC:9*SEC]) & 0xFFFFFFFF
    f.write("sectors 5..8 (4-sector read) sum=%08x\n" % chk)
PY

echo "booting kernel headless under QEMU with a 1.44 MB floppy attached (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$IMG",format=raw,if=floppy \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -display none -serial file:"$LOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ]; do
    grep -q "launching the desktop" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

fail=0
require() {
    if grep -qiF "$1" "$LOG"; then
        echo "  ok: $2"
    else
        echo "  MISSING: $2  (expected substring: '$1')"
        fail=1
    fi
}

require "floppy 82077AA up"                   "FDC reset + recalibrate OK + ISA-DMA ch2 armed"
while read -r line; do
    require "$line"                           "read-back matches known content ($line)"
done < "$EXP"
require "FLOPPY SECTOR 0!"                     "on-disk marker string read back verbatim"
require "ISA-DMA read self-test complete"      "ISA-DMA read self-test completed"
require "data matches (write path OK)"         "WRITE DATA path: pattern written + read back over ISA DMA"
require "mounted FAT32 volume"                "FAT32 still mounted on legacy ATA (boot path intact)"
require "launching the desktop environment"   "reached desktop launch (no fault on the floppy path)"

forbid() {
    if grep -qiE "$1" "$LOG"; then
        echo "  CRASH MARKER: $2"
        grep -inE "$1" "$LOG" | head -3 | sed 's/^/      /'
        fail=1
    fi
}
forbid "panic"                       "kernel panic"
forbid "unhandled (interrupt|excep)" "unhandled exception"
forbid "page fault"                  "page fault"
forbid "general protection"          "#GP fault"
forbid "\[floppy\] sector .* READ FAILED" "floppy sector read failure"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest floppy (FDC up, sectors read back + write round-trips over ISA DMA, no crash)"
    exit 0
else
    echo "FAIL: in-guest floppy test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
