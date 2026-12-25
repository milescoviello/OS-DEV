#!/bin/sh
set -e
cd "$(dirname "$0")/.."
QEMU=${QEMU:-qemu-system-x86_64}
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: feature tests ($QEMU not found)"; exit 0; }
logs=$(mktemp -d /tmp/osdev_features.XXXXXX)
trap 'rm -rf "$logs"' EXIT

boot() {
    timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 512M -smp "$1" -kernel build/kernel32.elf \
        -append featuretest -drive file=build/fat.img,format=raw,if=ide -netdev user,id=net0 -device e1000,netdev=net0 \
        -display none -serial file:"$logs/$1" >/dev/null 2>&1 &
    guest=$!
    while kill -0 $guest 2>/dev/null && ! grep -aq "\] features:" "$logs/$1" 2>/dev/null; do sleep 1; done
    kill -KILL $guest 2>/dev/null || true
    wait $guest 2>/dev/null || true
}

boot 1 & boot 4 & wait
fail=0
for cpus in 1 4; do
    if grep -aqF "[ ok ] features:" "$logs/$cpus"; then
        echo "  ok: every test passed with $cpus CPU(s)"
    else
        echo "  FAIL: with $cpus CPU(s):"
        grep -a "\[FAIL\]" "$logs/$cpus" || tail -5 "$logs/$cpus"
        fail=1
    fi
done
[ $fail = 0 ] || { echo "FAIL: feature tests"; exit 1; }
echo "PASS: feature tests"
