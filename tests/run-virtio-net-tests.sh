#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
LOG=$(mktemp /tmp/osdev_virtionet.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$LOG"; exit "$rc"; }
trap cleanup EXIT

if ! command -v "$QEMU" >/dev/null 2>&1; then
    echo "SKIP: virtio-net test ($QEMU not found)"
    exit 0
fi

echo "booting kernel headless under QEMU with a legacy virtio-net NIC (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device virtio-net-pci,netdev=net0,disable-modern=on,disable-legacy=off \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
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
softrequire() {
    if grep -qiF "$1" "$LOG"; then echo "  ok: $2"
    else echo "  (skip: $2 -- no marker '$1'; offline host? not fatal)"; fi
}

require "virtio-net up"                       "virtio-net driver up + MAC read from device config"
require "virtio-net up. our MAC"              "net.c bound virtio-net as the active NIC"
require "Networking works!"                   "virtio-net + ARP + ICMP echo (SLIRP gateway)"
softrequire "200 OK"                          "TCP/HTTP GET to real example.com over virtio-net (needs internet)"
softrequire "certificate and proof ok"                   "TLS 1.3 HTTPS to example.com over virtio-net (needs internet)"
require "launching the desktop environment"   "reached desktop launch (no fault on the virtio-net path)"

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
forbid "no supported NIC"            "NIC probe found nothing (virtio_net_init failed)"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest virtio-net NIC (driver bound, MAC read, ARP+ICMP over it, no crash)"
    exit 0
else
    echo "FAIL: in-guest virtio-net NIC test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
