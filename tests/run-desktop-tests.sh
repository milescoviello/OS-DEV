#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
command -v "$QEMU"   >/dev/null 2>&1 || { echo "SKIP: desktop test ($QEMU not found)"; exit 0; }
command -v python3   >/dev/null 2>&1 || { echo "SKIP: desktop test (python3 not found)"; exit 0; }
command -v socat     >/dev/null 2>&1 || { echo "SKIP: desktop test (socat not found)"; exit 0; }

OUT=$(mktemp -d /tmp/osdev_desk.XXXXXX)
cleanup() {
    rc=$?
    if [ "$rc" -ne 0 ]; then
        mkdir -p build/failed
        cp "$OUT"/*.ppm "$OUT/serial.log" build/failed/ 2>/dev/null || true
        echo "  the pictures are in build/failed, and this is the end of the log:"
        tail -40 "$OUT/serial.log" | cut -c1-200
    fi
    rm -rf "$OUT"
    exit "$rc"
}
trap cleanup EXIT

echo "booting the desktop headlessly and driving the window manager..."
D2=""
[ -f build/ext2.img ] && D2="--disk2 build/ext2.img"
python3 tools/osdrive.py --out "$OUT" --boot-timeout 290 $D2 -c '
wait-text window for '"'Shell'"';
settle;
type linux /hellofree;
key ret;
'"${D2:+wait-text stdout is going to the window of pid;}"'
settle;
shot a_ws1.ppm;
key ctrl-alt-right;
settle;
shot b_ws2.ppm;
key ctrl-alt-left;
settle;
shot c_ws1_again.ppm;
key alt-f4;
settle;
shot d_closed.ppm' >"$OUT/drive.log" 2>&1 || cat "$OUT/drive.log"

for f in a_ws1 b_ws2 c_ws1_again d_closed; do
    [ -f "$OUT/$f.ppm" ] || { echo "FAIL: no framebuffer dump '$f' (boot or drive failed)"; exit 1; }
done

if [ ! -f build/ext2.img ]; then
    echo "  SKIP: 'linux' command check (no build/ext2.img)"
else
    if grep -aq "a Linux child's stdout is going to the window of pid" "$OUT/serial.log" 2>/dev/null; then
        echo "  ok: a LINUX binary ran from the desktop shell and its stdout went to that WINDOW, not the hidden console"
    else
        echo "  FAIL: no Linux binary output reached a window:"
        grep -aE "linux|hellofree" "$OUT/serial.log" 2>/dev/null | tail -3; exit 1
    fi
fi

python3 tests/desktop/check_wm.py "$OUT/a_ws1.ppm" "$OUT/b_ws2.ppm" \
                                  "$OUT/c_ws1_again.ppm" "$OUT/d_closed.ppm" && rc=0 || rc=$?
if [ "${rc:-1}" -eq 0 ]; then
    echo "PASS: desktop window manager (workspace switch hides windows, switching back restores them exactly, Alt+F4 closes)"
else
    echo "FAIL: desktop window manager"
    exit 1
fi
