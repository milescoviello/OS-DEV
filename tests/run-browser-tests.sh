#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img

if ! command -v "$QEMU" >/dev/null 2>&1; then echo "SKIP: browser test ($QEMU not found)"; exit 0; fi
if ! command -v socat >/dev/null 2>&1;   then echo "SKIP: browser test (socat not found)"; exit 0; fi
if ! command -v python3 >/dev/null 2>&1; then echo "SKIP: browser test (python3 not found)"; exit 0; fi

TMP=$(mktemp -d /tmp/osdev_browser.XXXXXX)
SOCK=$TMP/mon.sock; SLOG=$TMP/serial.log; PPM=$TMP/browser.ppm
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP" 2>/dev/null || true; exit "$rc"; }
trap cleanup EXIT

echo "booting + launching the browser (Apps menu -> Browser), capturing framebuffer..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -device AC97,audiodev=snd0 -audiodev none,id=snd0 \
    -display none -serial file:"$SLOG" \
    -monitor unix:"$SOCK",server,nowait >"$TMP/qemu.err" 2>&1 &
QPID=$!

i=0; while [ ! -S "$SOCK" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i+1)); done
if [ ! -S "$SOCK" ]; then echo "FAIL: QEMU monitor socket never appeared"; cat "$TMP/qemu.err"; exit 1; fi

got=0; i=0
while [ $i -lt 580 ]; do
    grep -q "launching the desktop" "$SLOG" 2>/dev/null && { got=1; break; }
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
if [ "$got" -ne 1 ]; then echo "FAIL: never reached desktop launch"; exit 1; fi
sleep 2

key() { printf 'sendkey %s\n' "$1" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true; }
key f9
sleep 0.6
key ret

rc=1
for try in 1 2 3 4 5 6 7 8; do
    sleep 1
    printf 'screendump %s\n' "$PPM" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true
    sleep 0.4
    if [ -s "$PPM" ] && python3 tests/gfx/ppm_check.py --white 50000 "$PPM"; then rc=0; break; fi
    echo "  (retry $try: browser page not fully painted yet)"
done

if [ "$rc" -eq 0 ]; then
    echo "PASS: in-guest browser (Apps menu launch + home page rendered)"
    exit 0
else
    echo "FAIL: browser did not render its home page"
    exit 1
fi
