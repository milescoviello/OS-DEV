#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: ipc test ($QEMU not found)"; exit 0; }

SLOG=$(mktemp /tmp/osdev_ipc.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$SLOG"; exit "$rc"; }
trap cleanup EXIT

echo "booting kernel headless and running its checks of memory and files (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ]; do
    grep -q "memory files:" "$SLOG" && grep -q "tasks: a thread pointer" "$SLOG" && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

if ! grep -q "memory files:" "$SLOG" 2>/dev/null; then
    echo "FAIL: the self-test of memory files never ran (boot problem)"
    tail -12 "$SLOG" 2>/dev/null | sed 's/^/      /'
    exit 1
fi
fail=0
require() {
    if grep -qF "[ ok ] $1" "$SLOG" 2>/dev/null; then echo "  ok: $2"
    elif grep -qF "[FAIL] $1" "$SLOG" 2>/dev/null; then
        echo "  FAILED: $2  (the guest printed [FAIL] for '$1')"; fail=1
    elif grep -qF "$1" "$SLOG"; then echo "  ok: $2"
    else echo "  MISSING: $2  (expected substring: '$1')"; fail=1; fi
}

require "shared memory: a name leads to the same frames, up to the largest size" "shared memory shares its frames and has a limit"
require "files: /tmp keeps, cuts, links, lists and removes files" "files in memory"
require "files: /proc and /dev say what they hold, and devices are streams" "system files"
require "tasks: a thread pointer is loaded again after a selector cleared it" "FS_BASE is restored even when nobody saw it change"

require "grew in place, kept what was written and gave its pages back" "files in memory grow in place and give their pages back"

if [ "$fail" -eq 0 ]; then
    echo "PASS: shared memory, memfd growth, files in memory, system files and thread pointers in the guest"
else
    echo "FAIL: in-guest checks of memory and files"; exit 1
fi
