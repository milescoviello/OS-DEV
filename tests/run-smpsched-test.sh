#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_smpsched.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: smpsched test ($QEMU not found)"
    exit 0
fi

# Two sockets of three cores have the numbers 0, 1, 2, 4, 5 and 6. Real machines have such gaps, too.
echo "booting with -append smpschedtest (8 ordinary tasks across 6 cores, general scheduler)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M \
    -smp 6,sockets=2,cores=3 -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -append smpschedtest \
    -display none -serial file:"$LOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ]; do
    grep -q "KERNEL PANIC" "$LOG" 2>/dev/null && break
    grep -q "smpschedtest\] counter=" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

fail=0
need() { if grep -qiF "$1" "$LOG"; then echo "  ok: $2"; else echo "  MISSING: $2 (expected '$1')"; fail=1; fi; }

if grep -qiF "KERNEL PANIC" "$LOG"; then
    echo "  CRASH: the kernel panicked running ordinary tasks across cores"
    fail=1
fi
need "smpschedtest] spawning" "the test ran (spawned ordinary tasks via the general scheduler)"
need "counter=12000000 (want 12000000)" "the shared counter is EXACT -- no lost/duplicated updates under real cross-core concurrency"

need "TLB shootdown IPI: 5 core(s) acked" "every core has a number of its own"
if grep -qE "TLB shootdown timed out|another CPU may still use" "$LOG"; then
    echo "  FAIL: a core that does not exist was asked"
    fail=1
fi

distinct=$(grep -o "[0-9]* distinct core" "$LOG" | grep -o "^[0-9]*" | head -1)
if [ -n "$distinct" ] && [ "$distinct" -gt 1 ] 2>/dev/null; then
    echo "  ok: $distinct distinct cores actually ran an ordinary task (the general scheduler migrates them, not just the BSP)"
else
    echo "  FAIL: only ran on $distinct core(s) -- the general scheduler is NOT distributing ordinary tasks"
    fail=1
fi
grep -q "smpschedtest\].*: OK" "$LOG" 2>/dev/null && echo "  ok: in-guest self-assertion reported OK" || { echo "  FAIL: in-guest self-assertion did not report OK"; fail=1; }

if [ "$fail" -eq 0 ]; then
    echo "PASS: the general (M1531) scheduler runs ordinary tasks across multiple cores concurrently, correctly"
    exit 0
else
    echo "FAIL: smpsched test"
    echo "----- captured COM1 log -----"; cat "$LOG"
    exit 1
fi
