#!/bin/sh
set -e
cd "$(dirname "$0")/.."
QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: readerstest ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: readerstest (no $EXT2)"; exit 0; }

SLOG=$(mktemp /tmp/osdev_readers.XXXXXX)
QPID=
stop() {
    [ -z "$QPID" ] || { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }
}
trap 'rc=$?; stop; rm -f "$SLOG"; exit $rc' EXIT

timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 2G -smp 8 \
    -kernel "$KERNEL" -append "readers nonetdemo" \
    -drive file="$DISK",format=raw,if=ide -drive file="$EXT2",format=raw,if=ide \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 550 ]; do
    grep -aqE "^READERS: |KERNEL PANIC" "$SLOG" && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.2
grep -a "^READERS: " "$SLOG" || true
if grep -aq "^READERS: SKIP" "$SLOG"; then
    echo "SKIP: readerstest (the image holds too few files)"
elif grep -aq "^READERS: .* -- PASSED" "$SLOG"; then
    echo "PASS: 8 CPUs read the right files at the same time"
else
    tail -5 "$SLOG"
    echo "FAIL: files read by 8 CPUs at the same time"; exit 1
fi
