#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_vgpu.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: virtio-gpu test ($QEMU not found)"
    exit 0
fi

echo "booting kernel headless under QEMU with a virtio-gpu device (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -vga std -device virtio-gpu-pci \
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

require "virtio-gpu up: scanout 0"            "virtio-gpu probed + modern handshake + display info read"
require "created+attached+scanned-out"        "RESOURCE_CREATE_2D + ATTACH_BACKING + SET_SCANOUT succeeded"
require "TRANSFER_TO_HOST_2D=OK RESOURCE_FLUSH=OK rect-present=OK"  "present cycle: every command returned OK"
require "every command returned OK"           "full present cycle complete"
require "mounted FAT32 volume"                "FAT32 still mounted (boot path intact)"
require "launching the desktop environment"   "reached desktop launch (no fault on the virtio-gpu path)"

grep -iE "virtio-gpu up: scanout 0" "$LOG" | head -1 | sed 's/^/      /' || true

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
forbid "PRESENT CYCLE FAILED"        "virtio-gpu present cycle did not complete OK"
forbid "=FAIL"                        "a virtio-gpu control command returned non-OK"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest virtio-gpu (device up, resource live, present cycle every command OK, std-VGA boot intact, no crash)"
    exit 0
else
    echo "FAIL: in-guest virtio-gpu test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
