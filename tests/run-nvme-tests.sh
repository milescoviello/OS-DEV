#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
IMG=build/nvme_test.img
LOG=$(mktemp /tmp/osdev_nvme.XXXXXX.log)
EXP=$(mktemp /tmp/osdev_nvme_exp.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$EXP"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: nvme test ($QEMU not found)"
    exit 0
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "SKIP: nvme test (python3 not found)"
    exit 0
fi

python3 - "$IMG" "$EXP" <<'PY'
import sys
SEC, NSEC = 512, 16
buf = bytearray(SEC * NSEC)
for s in range(NSEC):
    off = s * SEC
    marker = ("NVME SECTOR %d!" % s).encode()
    buf[off:off+len(marker)] = marker
    for i in range(len(marker), SEC):
        buf[off+i] = (s*7 + i) & 0xFF
with open(sys.argv[1], "wb") as f:
    f.write(buf)
with open(sys.argv[2], "w") as f:
    for s in range(3):
        chk = sum(buf[s*SEC:(s+1)*SEC]) & 0xFFFFFFFF
        f.write("sector %d sum=%08x\n" % (s, chk))
PY

echo "booting kernel headless under QEMU with an NVMe second disk (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -drive id=nvme0,file="$IMG",format=raw,if=none \
    -device nvme,serial=deadbeef,drive=nvme0 \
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

require "NVMe up"                             "NVMe controller probed + namespace identified"
require "capacity in 512B sectors"            "IDENTIFY reported capacity + LBA size"
while read -r line; do
    require "$line"                           "read-back matches known content ($line)"
done < "$EXP"
require "NVME SECTOR"                          "on-disk marker string read back verbatim"
require "write round-trip on sector"          "write path (round-trip on the last sector)"
require "OK (wrote+read back+restored)"       "write round-trip verified OK"
require "mounted FAT32 volume"                "FAT32 still mounted on legacy ATA (boot path intact)"
require "launching the desktop environment"   "reached desktop launch (no fault on the NVMe path)"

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
forbid "\[nvme\] sector .* READ FAILED"                "nvme read failure"
forbid "\[nvme\] write round-trip on sector .* MISMATCH" "nvme write round-trip mismatch"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest nvme (controller up, known sectors read back, write round-trip, no crash)"
    exit 0
else
    echo "FAIL: in-guest nvme test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
