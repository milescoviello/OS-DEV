#!/bin/sh
# A picture alone proves nothing: it can be of an empty page. So the colours of the page are counted.
set -e
KERNEL=${KERNEL:-build/kernel32.elf}
DISK=${DISK:-build/fat.img}
EXT2=${EXT2:-build/ext2.img}
QEMU=${QEMU:-qemu-system-x86_64}

command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: firefox page test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: firefox page test (no $EXT2)"; exit 0; }
[ -f build/lxroot/usr/lib64/firefox/firefox ] || { echo "SKIP: firefox page test (firefox not staged)"; exit 0; }
[ -f build/lxroot/ffpage.html ] || { echo "SKIP: firefox page test (ffpage.html not staged)"; exit 0; }

TMP=$(mktemp -d /tmp/osdev_ffpage.XXXXXX)
SLOG=$TMP/serial.log
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

echo "booting headless and rendering a real page with Gecko (this is slow: it is a browser)..."
timeout -s KILL 1800 "$QEMU" -accel kvm -accel tcg -cpu max -snapshot -no-reboot -no-shutdown -m 3G -smp 4 \
    -kernel "$KERNEL" -append "ffshot lxout noprobes nonetdemo" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!

i=0
while [ $i -lt 1800 ]; do
    grep -aqE "FFSHOT-PNGEND|FFSHOT: no PNG|KERNEL PANIC|Invalid Opcode" "$SLOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 1; i=$((i+1))
done
sleep 1
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

f=0
if grep -aq "firefox --screenshot -> 0" "$SLOG"; then
    echo "  ok: firefox --headless --screenshot exited 0"
else
    echo "  FAIL: firefox --screenshot did not exit cleanly:"
    grep -a "screenshot ->\|FFSHOT\|KERNEL PANIC" "$SLOG" | head -4; f=1
fi

if python3 tests/ff/png_check.py "$SLOG"; then
    :
else
    f=1
fi

[ $f -eq 0 ] || { echo "FAIL: Firefox page rendering"; exit 1; }
echo "PASS: FIREFOX RENDERS A REAL WEB PAGE INSIDE OS-DEV (parse + cascade + layout + text shaping + paint + PNG encode)"
