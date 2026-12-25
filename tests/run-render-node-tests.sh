#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: render node test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] && [ -f build/lxroot/lxdrm ] || { echo "SKIP: render node test (no Linux disk image with lxdrm)"; exit 0; }
NODE=$(ls /dev/dri/renderD* 2>/dev/null | head -1)
"$QEMU" -device help 2>/dev/null | grep -q virtio-gpu-gl-pci && [ -r "$NODE" ] && [ -r /dev/kvm ] \
    || { echo "SKIP: render node test (the host has no 3D for a guest)"; exit 0; }

LOG=$(mktemp /tmp/osdev_node.XXXXXX.log)
ERRORS=$LOG.errors
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG" "$ERRORS"; exit "$rc"; }
trap cleanup EXIT

echo "booting with a virtio GPU that has 3D, and drawing through its render node..."
timeout -s KILL 300 "$QEMU" -accel kvm -cpu host -snapshot -no-reboot -no-shutdown -m 2G -smp 2 -kernel "$KERNEL" \
    -append "lxdrm nonetdemo noprobes" \
    -drive file="$DISK",format=raw,if=ide -drive file="$EXT2",format=raw,if=ide \
    -vga std -device virtio-gpu-gl-pci -display egl-headless,rendernode="$NODE" -serial file:"$LOG" >/dev/null 2>"$ERRORS" &
QPID=$!
i=0
while [ $i -lt 480 ]; do
    grep -aqE "lxdrm exit ->|KERNEL PANIC" "$LOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done

if [ ! -s "$LOG" ]; then
    if grep -qiE "egl|gbm|virgl|opengl" "$ERRORS"; then
        echo "SKIP: render node test (QEMU could not start 3D: $(grep -iE "egl|gbm|virgl|opengl" "$ERRORS" | head -1))"; exit 0
    fi
    echo "FAIL: QEMU did not start the guest:"; head -5 "$ERRORS"; exit 1
fi
if ! grep -aq "virtio-gpu 3D IS AVAILABLE" "$LOG"; then
    echo "SKIP: render node test (the host's renderer did not start)"; exit 0
fi
grep -a "^LXDRM" "$LOG" | sed 's/^/  /'
if grep -aq "LXDRM: RESULT PASS" "$LOG" && grep -aq "0 of 16384 bytes differ" "$LOG"; then
    echo "PASS: a Linux program drew into a buffer of the render node and read it back through the host's GPU"
else
    echo "FAIL: render node"; tail -5 "$LOG"; exit 1
fi
