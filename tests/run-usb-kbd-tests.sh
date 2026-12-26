#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img

if ! command -v "$QEMU" >/dev/null 2>&1; then echo "SKIP: usb-kbd test ($QEMU not found)"; exit 0; fi
if ! command -v socat >/dev/null 2>&1;   then echo "SKIP: usb-kbd test (socat not found)"; exit 0; fi

TMP=$(mktemp -d /tmp/osdev_usbkbd.XXXXXX)
SOCK=$TMP/mon.sock
LOG=$TMP/serial.log
QPID=""
cleanup() {
    rc=$?
    if [ -n "$QPID" ]; then pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; fi
    rm -rf "$TMP" 2>/dev/null || true
    exit "$rc"
}
trap cleanup EXIT

mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true; }

echo "booting kernel headless under QEMU with a usb-kbd on the uhci bus (COM1 capture)..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0,port=1 \
    -device usb-kbd,bus=uhci.0,port=2 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -display none -serial file:"$LOG" \
    -monitor unix:"$SOCK",server,nowait >"$TMP/qemu.err" 2>&1 &
QPID=$!

i=0; while [ ! -S "$SOCK" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i+1)); done
if [ ! -S "$SOCK" ]; then echo "FAIL: QEMU monitor socket never appeared"; cat "$TMP/qemu.err"; exit 1; fi

got=0; i=0
while [ $i -lt 580 ]; do
    if grep -q "enumerated HID boot keyboard" "$LOG" 2>/dev/null; then got=1; break; fi
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
if [ "$got" -ne 1 ]; then
    echo "FAIL: USB keyboard never enumerated"; echo "----- COM1 -----"; cat "$LOG" 2>/dev/null; exit 1
fi

i=0
until grep -q "usb-kbd up: HID boot keyboard" "$LOG" || [ $i -ge 580 ]; do
    for key in h i k ret; do mon "sendkey $key"; done
    sleep 0.25; i=$((i+1))
done

got=0; i=0
while [ $i -lt 580 ]; do
    if grep -q "launching the desktop" "$LOG" 2>/dev/null; then got=1; break; fi
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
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

require "enumerated HID boot keyboard: class=03 subclass=01 proto=01"  "HID boot-keyboard interface enumerated (class/subclass/proto)"
require "interrupt-in=ep"                     "interrupt-IN endpoint found"
require "SET_PROTOCOL(boot)=ok"               "HID SET_PROTOCOL(boot) succeeded"
require "usb-kbd up: HID boot keyboard on UHCI"  "interrupt-IN endpoint polled (poll loop completed)"
require "decoded key: usage=0b -> 'h'"        "decoded injected 'h' (HID usage 0x0b)"
require "decoded key: usage=0c -> 'i'"        "decoded injected 'i' (HID usage 0x0c)"
require "decoded key: usage=0e -> 'k'"        "decoded injected 'k' (HID usage 0x0e)"
require "mounted FAT32 volume"                "FAT32 still mounted on legacy ATA (boot path intact)"
require "USB tablet active"                   "USB tablet still active (shares the UHCI controller)"
require "launching the desktop environment"   "reached desktop launch (no fault on the USB-keyboard path)"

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
forbid "SET_PROTOCOL\\(boot\\) failed" "usb-kbd SET_PROTOCOL failure"

if [ "$fail" -eq 0 ]; then
    echo "PASS: in-guest usb-kbd (HID boot keyboard enumerated, SET_PROTOCOL ok, injected keystrokes decoded over the interrupt endpoint, tablet intact, no crash)"
    exit 0
else
    echo "FAIL: in-guest usb-kbd test"
    echo "----- captured COM1 log -----"
    cat "$LOG"
    exit 1
fi
