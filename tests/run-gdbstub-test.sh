#!/bin/sh
set -u

KERNEL=build/kernel32.elf
ELF=build/kernel.elf
PORT=12347
QEMU=${QEMU:-qemu-system-x86_64}
LOG=$(mktemp)
OUT=$(mktemp)
QP=""
cleanup() { [ -n "$QP" ] && kill -9 "$QP" 2>/dev/null; rm -f "$LOG" "$OUT"; }
trap cleanup EXIT

command -v gdb              >/dev/null 2>&1 || { echo "gdbstubtest: SKIP (no host gdb)";  exit 0; }
command -v "$QEMU" >/dev/null 2>&1 || { echo "gdbstubtest: SKIP (no qemu)"; exit 0; }

"$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -append gdbstub -serial file:"$LOG" -serial tcp::$PORT,server,nowait -display none >/dev/null 2>&1 &
QP=$!

i=0
while [ $i -lt 30 ]; do
    grep -q 'waiting for gdb' "$LOG" 2>/dev/null && break
    sleep 1; i=$((i + 1))
done
if ! grep -q 'waiting for gdb' "$LOG" 2>/dev/null; then
    echo "gdbstubtest: FAIL -- the kernel never reached the gdb stub"
    exit 1
fi

# gdb 13 does not know Rust functions by their names, so the breakpoint is an address.
CREATE=$(nm -C "$ELF" | awk '$3 == "kernel::task::new::create" { print "0x" $1 }')

timeout 60 gdb -nx -batch "$ELF" \
    -ex 'set architecture i386:x86-64' \
    -ex "target remote :$PORT" \
    -ex 'info registers rip' \
    -ex "break *$CREATE" \
    -ex 'continue' \
    -ex 'info registers rip' \
    -ex 'stepi' \
    -ex 'set language c' \
    -ex 'set {unsigned long}($rsp-65536) = 0xcafef00d' \
    -ex 'x/1xg $rsp-65536' \
    -ex 'detach' > "$OUT" 2>&1

if ! { grep -q 'start_kernel' "$OUT" && grep -qE 'rip[[:space:]]+0x[0-9a-f]' "$OUT"; }; then
    echo "gdbstubtest: FAIL -- gdb did not read/symbolize registers over the stub"
    sed -n '1,20p' "$OUT"; exit 1
fi
if ! grep -q 'Breakpoint 1, .*create' "$OUT"; then
    echo "gdbstubtest: FAIL -- gdb breakpoint at kernel::task::new::create was not hit (Z0/continue)"
    sed -n '1,20p' "$OUT"; exit 1
fi
if ! grep -qi 'cafef00d' "$OUT"; then
    echo "gdbstubtest: FAIL -- gdb memory write/read-back (M/m) did not round-trip"
    sed -n '1,24p' "$OUT"; exit 1
fi
echo "gdbstubtest: PASS -- gdb attached, read+symbolized regs (->start_kernel), breakpoint hit (->task::new::create), stepped, mem write/read round-trip"
exit 0
