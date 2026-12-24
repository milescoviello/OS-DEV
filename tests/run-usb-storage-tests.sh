#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
IMG=build/usb_storage_test.img
LOG=$(mktemp /tmp/osdev_usbstor.XXXXXX.log)
EXP=$(mktemp /tmp/osdev_usbstor_exp.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$EXP"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: usb-storage test ($QEMU not found)"
    exit 0
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "SKIP: usb-storage test (python3 not found)"
    exit 0
fi

python3 - "$IMG" "$EXP" <<'PY'
import sys
SEC, NSEC = 512, 64
buf = bytearray(SEC * NSEC)
for s in range(NSEC):
    off = s * SEC
    marker = ("USB-STORAGE SECTOR %d!" % s).encode()
    buf[off:off+len(marker)] = marker
    for i in range(len(marker), SEC):
        buf[off+i] = (s*13 + i) & 0xFF
with open(sys.argv[1], "wb") as f:
    f.write(buf)
with open(sys.argv[2], "w") as f:
    for s in range(3):
        chk = sum(buf[s*SEC:(s+1)*SEC]) & 0xFFFFFFFF
        f.write("sector %d sum=%08x\n" % (s, chk))
    f.write("= %d blocks x 512 bytes\n" % NSEC)
PY

echo "booting kernel headless under QEMU with a usb-storage flash disk on the uhci bus (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0,port=1 \
    -drive id=ustick,file="$IMG",format=raw,if=none \
    -device usb-storage,bus=uhci.0,port=2,drive=ustick \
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

require "enumerated mass-storage: class=08 subclass=06 proto=50"  "BOT/SCSI mass-storage interface enumerated (class/subclass/proto)"
require "bulk-in=ep"                          "bulk IN endpoint found"
require "bulk-out=ep"                         "bulk OUT endpoint found"
require "usb-storage up: READ CAPACITY"       "READ CAPACITY succeeded"
while read -r line; do
    require "$line"                           "read-back / capacity matches known content ($line)"
done < "$EXP"
require "USB-STORAGE SECT"                     "on-disk marker string read back verbatim over BOT"
require "write round-trip on sector"          "WRITE(10) path (round-trip on the last sector)"
require "OK (wrote+read back+restored)"       "write round-trip verified OK"
require "coherence+durability on usb-storage" "block layer write path on usb-storage (M1728: write wired in)"
require "mounted FAT32 volume"                "FAT32 still mounted on legacy ATA (boot path intact)"
require "USB tablet active"                   "USB tablet still active (shares the UHCI controller)"
require "launching the desktop environment"   "reached desktop launch (no fault on the USB-storage path)"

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
forbid "\[usb-storage\] sector .* READ FAILED"              "usb-storage read failure"
forbid "READ CAPACITY failed"        "usb-storage READ CAPACITY failure"
forbid "\[usb-storage\] write round-trip on sector .* MISMATCH" "usb-storage write round-trip mismatch"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest usb-storage (BOT/SCSI device enumerated, READ CAPACITY matched, known sectors read back, write round-trip, tablet intact, no crash)"
    exit 0
else
    echo "FAIL: in-guest usb-storage test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
