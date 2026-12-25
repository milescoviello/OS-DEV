#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DIR=$(mktemp -d /tmp/osdev_nodisk.XXXXXX)
LOG=$DIR/serial.log
QPID=""
stop() { [ -z "$QPID" ] || { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; QPID=""; }
trap 'rc=$?; stop; rm -r "$DIR"; exit $rc' EXIT

command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: nodisk test ($QEMU not found)"; exit 0; }

for disk in ata0 ata1 ahci nvme virtio; do head -c 8M /dev/urandom > "$DIR/$disk.img"; done
head -c 1474560 /dev/urandom > "$DIR/floppy.img"
(cd "$DIR" && sha256sum ./*.img > before)

echo "booting with nodisk and a writable disk on every controller..."
timeout -s KILL 300 "$QEMU" -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" -append "nodisk selftest" \
    -drive file="$DIR/ata0.img",format=raw,if=ide,index=0 -drive file="$DIR/ata1.img",format=raw,if=ide,index=1 \
    -device ahci,id=ahci0 \
    -drive if=none,id=a0,file="$DIR/ahci.img",format=raw -device ide-hd,bus=ahci0.0,drive=a0 \
    -drive if=none,id=n0,file="$DIR/nvme.img",format=raw -device nvme,serial=nodisk,drive=n0 \
    -drive if=none,id=v0,file="$DIR/virtio.img",format=raw -device virtio-blk-pci,drive=v0,disable-modern=on,disable-legacy=off \
    -drive if=floppy,file="$DIR/floppy.img",format=raw \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -display none -serial file:"$LOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 580 ] && ! grep -q "launching the desktop" "$LOG" 2>/dev/null; do
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
stop

fail=0
require() { if grep -qF "$1" "$LOG"; then echo "  ok: $2"; else echo "  MISSING: $2 (expected: '$1')"; fail=1; fi; }
require "ata1" "the second IDE disk was found"
require "ahci0" "the AHCI disk was found"
require "nvme0n1" "the NVMe disk was found"
require "virtio-blk" "the virtio disk was found"
require "launching the desktop" "the boot reached the desktop"
if (cd "$DIR" && sha256sum --quiet -c before); then
    echo "  ok: all six disks hold the same bytes as before"
else
    fail=1
fi
[ "$fail" -eq 0 ] || { echo "FAIL: nodisk test"; tail -40 "$LOG"; exit 1; }
echo "PASS: a boot with nodisk writes to no disk"
