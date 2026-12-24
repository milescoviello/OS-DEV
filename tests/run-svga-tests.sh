#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_svga.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: vmware-svga test ($QEMU not found)"
    exit 0
fi

if ! "$QEMU" -device help 2>&1 | grep -qi "vmware-svga"; then
    echo "SKIP: vmware-svga test (this QEMU lacks the vmware-svga device)"
    exit 0
fi

echo "booting kernel headless under QEMU with a VMware SVGA-II device (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -vga vmware -device VGA \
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

require "vmware-svga up: SVGA_ID_2 confirmed"   "vmware-svga probed + SVGA_ID_2 confirmed + mode set"
require "FB phys"                                "framebuffer + FIFO addresses/sizes read"
require "SVGA_ID_2=OK ENABLE=OK"                 "registers read back OK after mode set"
require "UPDATE(full)=OK rect-present=OK"        "present cycle: UPDATE emitted + synced, rect present OK"
require "vmware-svga present cycle complete"     "full present cycle complete"
require "(graphical console)"                    "boot display up on the linear framebuffer (graphical console)"
require "mounted FAT32 volume"                   "FAT32 still mounted (boot path intact)"
require "launching the desktop environment"      "reached desktop launch (no fault on the svga path)"

grep -iE "vmware-svga up: SVGA_ID_2 confirmed" "$LOG" | head -1 | sed 's/^/      /' || true
grep -iE "vmware-svga\] selftest: device up"   "$LOG" | head -1 | sed 's/^/      /' || true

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
forbid "PRESENT CYCLE FAILED"        "vmware-svga present cycle did not complete OK"
forbid "=FAIL"                       "an svga selftest step returned non-OK"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest vmware-svga (device confirmed, mode set, FB+FIFO sized, present cycle OK, std-VGA boot intact, no crash)"
    exit 0
else
    echo "FAIL: in-guest vmware-svga test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
