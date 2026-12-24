#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
IMG=build/xhci_test.img
LOG=$(mktemp /tmp/osdev_xhci.XXXXXX.log)
EXP=$(mktemp /tmp/osdev_xhci_exp.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$EXP"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: xhci test ($QEMU not found)"
    exit 0
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "SKIP: xhci test (python3 not found)"
    exit 0
fi
if ! "$QEMU" -device help 2>/dev/null | grep -qi "qemu-xhci"; then
    echo "SKIP: xhci test (qemu-xhci device not available in this QEMU build)"
    exit 0
fi

python3 - "$IMG" "$EXP" <<'PY'
import sys
SEC, NSEC = 512, 64
buf = bytearray(SEC * NSEC)
for s in range(NSEC):
    off = s * SEC
    marker = ("XHCI-USB SECTOR %d!" % s).encode()
    buf[off:off+len(marker)] = marker
    for i in range(len(marker), SEC):
        buf[off+i] = (s*13 + i) & 0xFF
with open(sys.argv[1], "wb") as f:
    f.write(buf)
with open(sys.argv[2], "w") as f:
    chk = sum(buf[0:SEC]) & 0xFFFFFFFF
    f.write("sum=%08x first16=%s\n" % (chk, buf[0:16].hex()))
PY

echo "booting kernel headless under QEMU with a qemu-xhci controller + a usb-storage flash disk on its bus (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device usb-ehci,id=ehci \
    -device qemu-xhci,id=xhci \
    -drive id=xstick,file="$IMG",format=raw,if=none \
    -device usb-storage,bus=xhci.0,drive=xstick \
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

require "xHCI HC up: USB 3.0 host"            "xHCI controller probed + reset + command/event rings running (MaxSlots/MaxPorts/version)"
require "ENABLE SLOT got slot id"             "command + event rings working (ENABLE SLOT got a slot)"
require "reset + detected a device"           "xHCI root-port reset detected a device"
require "xHCI enumerated device over control transfers"  "device descriptor read over xHCI (ADDRESS DEVICE + EP0 TRB ring)"
require "idVendor="                            "device idVendor/idProduct/class read over xHCI"
require "device is BOT/SCSI mass-storage: bulk-in=ep"  "BOT/SCSI mass-storage interface + bulk endpoints found"
require "xHCI bulk IN: read sector 0 over xHCI"  "sector 0 read over xHCI bulk (BOT/SCSI READ(10))"
while read -r line; do
    require "$line"                            "xHCI bulk read matches known sector-0 content ($line)"
done < "$EXP"
require "registered as a block device (usb-xhci)"  "USB 3.0 disk registered as a block device (READ CAPACITY geometry)"
require ": usb-xhci,"                          "usb-xhci listed in the block-device registry"
require "coherence+durability on usb-xhci"     "block-layer write+read-back+coherence+durability over xHCI bulk"

require "USB tablet active"                    "UHCI USB tablet still active (xHCI is a separate, additional controller)"
require "mounted FAT32 volume"                 "FAT32 still mounted on legacy ATA (boot path intact)"
require "launching the desktop environment"    "reached desktop launch (no fault on the xHCI path)"

grep -iE "xHCI HC up|ENABLE SLOT|enumerated device over control|bulk IN: read sector 0|registered as a block device" "$LOG" | sed 's/^/      /' || true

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
forbid "did not complete"            "xHCI enumeration / bulk read did not complete"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest xhci (USB 3.0 HC up, command/event rings, port reset, device enumerated over xHCI control transfers, sector 0 read over xHCI bulk matching known content, UHCI tablet intact, no crash)"
    exit 0
else
    echo "FAIL: in-guest xhci test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
