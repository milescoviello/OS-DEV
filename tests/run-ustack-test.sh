#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_ustack.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: ustack test ($QEMU not found)"
    exit 0
fi

echo "booting with -append ustackover (deliberate ring-3 user-stack overflow)..."
# Filling the 16 MiB stack takes long when many guests run at once.
timeout -s KILL 180 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -append ustackover \
    -display none -serial file:"$LOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 360 ]; do
    grep -q "launching the desktop" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

fail=0
need()  { if grep -qiF "$1" "$LOG"; then echo "  ok: $2"; else echo "  MISSING: $2 (expected '$1')"; fail=1; fi; }
neede() { if grep -qiE "$1" "$LOG"; then echo "  ok: $2"; else echo "  MISSING: $2 (expected /$1/)"; fail=1; fi; }

need  "in a ring-3 task"                "a ring-3 task faulted and was terminated"
# The crucial one: the fault address is in the user-stack GUARD page (~USTACK_BASE
# 0x50000000), proving it was a stack overflow hitting the guard -- not the app's
# default null-deref (which would be CR2=0x0) or some unrelated crash.
neede "CR2=0x0000000050000[0-9a-f]{3}"  "fault landed on the user-stack guard page (CR2 ~ USTACK_BASE 0x50000000)"
need  "launching the desktop"           "the KERNEL survived the app overflow and finished booting"

# A kernel panic would mean the overflow corrupted kernel state -- it must not.
if grep -qiE "KERNEL PANIC|Double Fault" "$LOG"; then
    echo "  CRASH: the kernel panicked -- the user overflow was NOT contained to the app"
    fail=1
fi

if [ "$fail" -eq 0 ]; then
    echo "PASS: ring-3 user-stack overflow caught on the guard, contained to the app; kernel survived"
    exit 0
else
    echo "FAIL: ustack test"
    echo "----- captured COM1 log -----"; cat "$LOG"
    exit 1
fi
