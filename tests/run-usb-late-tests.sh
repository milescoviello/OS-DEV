#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: late USB test ($QEMU not found)"; exit 0; }
command -v socat >/dev/null 2>&1 || { echo "SKIP: late USB test (socat not found)"; exit 0; }

TMP=$(mktemp -d /tmp/osdev_usblate.XXXXXX)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

for number in $(seq 0 63); do printf "SECTOR %-505s" "$number"; done > "$TMP/stick.img"

fail() {
    echo "FAIL: $1"
    grep -a "hci\]" "$TMP/serial.log" | cut -c1-140 | tail -12
    exit 1
}

wait_for() {
    i=0
    until grep -aqE "$1" "$TMP/serial.log" 2>/dev/null; do
        kill -0 "$QPID" 2>/dev/null && [ $i -lt 1200 ] || fail "\"$1\" did not come"
        sleep 0.1; i=$((i+1))
    done
}

# A busy QEMU can lose a command whose sender hangs up at once.
lift_limit() {
    for _ in $(seq 20); do
        { printf 'block_set_io_throttle stick 0 0 0 0 0 0\ninfo block stick\n'; sleep 1; } |
            socat - UNIX-CONNECT:"$TMP/mon.sock" > "$TMP/block" 2>/dev/null || true
        grep -q "stick.img" "$TMP/block" && ! grep -q "I/O throttling" "$TMP/block" && return
    done
    fail "the limit of the disk stays"
}

# The disk may do one operation a second, and a sector counts as sixteen. The limit goes once the driver has given up,
# so that the late answer comes while the next command is on its way.
try() {
    name=$1 device=$2
    : > "$TMP/serial.log"
    timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" -append nonetdemo \
        -drive file="$DISK",format=raw,if=ide -device "$device,id=bus" \
        -drive id=stick,file="$TMP/stick.img",format=raw,if=none,throttling.iops-total=1,throttling.iops-size=32 \
        -device usb-storage,bus=bus.0,drive=stick \
        -monitor unix:"$TMP/mon.sock",server,nowait -display none -serial file:"$TMP/serial.log" >/dev/null 2>&1 &
    QPID=$!
    wait_for "$name\] sector 0: READ FAILED"
    lift_limit
    wait_for "$name\] write round-trip on sector 63: [A-Z]+"
    pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""
    for sector in 1 2; do
        grep -aq "$name\] sector $sector sum=.*|SECTOR $sector " "$TMP/serial.log" || fail "$name lost sector $sector after the late answer"
    done
    grep -aq "$name\] write round-trip on sector 63: OK" "$TMP/serial.log" || fail "$name cannot write after the late answer"
    echo "  ok: $name gives up a transfer, and what follows is right"
}

echo "booting with a USB disk whose first answer is late..."
try xhci qemu-xhci
try ehci usb-ehci
echo "PASS: a USB transfer that is given up is taken back"
