#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: wayland test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: wayland test (no $EXT2)"; exit 0; }
[ -f build/lxroot/lxwl ] || { echo "SKIP: wayland test (libwayland not staged)"; exit 0; }

TMP=$(mktemp -d /tmp/osdev_wl.XXXXXX)
SLOG=$TMP/serial.log
SOCK=$TMP/mon.sock
QSOCK=$TMP/qmp.sock
PPM=$TMP/screen.ppm
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

echo "booting headless and running a real libwayland client against our compositor..."
timeout -s KILL 1200 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 2G -smp 4 -kernel "$KERNEL" \
    -append "wltest wlraw nonetdemo" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -display none -serial file:"$SLOG" \
    -monitor unix:"$SOCK",server,nowait -qmp unix:"$QSOCK",server,nowait \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 1200 ]; do
    grep -aqE "LXWL-INPUT: keyboard=|LXWL: [a-z_]* failed|LXWL: never|LXWL: wl_|KERNEL PANIC" "$SLOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
i=0
while [ $i -lt 580 ]; do
    grep -aqE "desktop window for client slot|KERNEL PANIC" "$SLOG" 2>/dev/null && break
    sleep 0.5; i=$((i+1))
done

f=0
if grep -aq "KERNEL PANIC" "$SLOG"; then
    echo "  FAIL: KERNEL PANIC:"; grep -a -A2 "KERNEL PANIC" "$SLOG" | head -3; f=1
fi
stn=$(grep -ac "^WLSELFTEST: ok" "$SLOG")
if grep -aq "WLSELFTEST: PASSED" "$SLOG" && ! grep -aq "WLSELFTEST: FAIL" "$SLOG"; then
    echo "  ok: the surface-selection self-test passed ($(grep -ao 'WLSELFTEST: PASSED -- .*' "$SLOG" | head -1 | sed 's/^WLSELFTEST: PASSED -- //'))"
else
    echo "  FAIL: the surface-selection self-test did not pass ($stn ok):"
    grep -a "WLSELFTEST: FAIL" "$SLOG" | head -8; f=1
fi
rawn=$(grep -ao "LXWLRAW: [0-9]* complete message(s) in [0-9]* bytes" "$SLOG" | head -1)
rawg=$(grep -ac "LXWLRAW-MSG: obj=2 op=0" "$SLOG")
if [ -n "$rawn" ] && [ "$rawg" -ge 7 ]; then
    echo "  ok: the handshake is well-formed on the wire ($rawn, $rawg globals, parsed by hand)"
else
    echo "  FAIL: the raw handshake was malformed (globals seen: $rawg):"; grep -a "LXWLRAW" "$SLOG" | head -3; f=1
fi
for g in wl_compositor wl_shm wl_seat xdg_wm_base wl_output wl_data_device_manager wl_subcompositor; do
    if grep -aq "LXWL-GLOBAL: $g " "$SLOG"; then
        echo "  ok: libwayland parsed the $g global"
    else
        echo "  FAIL: $g was not received by libwayland:"; grep -a "LXWL-GLOBAL" "$SLOG" | head -4; f=1
    fi
done
if grep -aqE "LXWL: connected, [0-9]+ globals, wl_compositor bound, 2 roundtrips OK" "$SLOG"; then
    echo "  ok: A REAL libwayland CLIENT COMPLETED THE HANDSHAKE (bind + 2 roundtrips)"
else
    echo "  FAIL: the client did not complete:"; grep -aE "LXWL|roundtrip" "$SLOG" | tail -4; f=1
fi
if grep -aqE "LXWL-CURSOR: loaded [1-9][0-9]* cursors" "$SLOG"; then
    echo "  ok: $(grep -ao 'LXWL-CURSOR: loaded .*' "$SLOG" | head -1) -- a MAPPED shm pool can grow (M2082)"
else
    echo "  FAIL: libwayland-cursor could not grow its pool:"; grep -a "LXWL-CURSOR" "$SLOG" | tail -2; f=1
fi
if grep -aqE "\[wl\] surface [0-9]+ created \(client ep [0-9]+" "$SLOG"; then
    echo "  ok: the compositor NAMES each surface as it is created ($(grep -ac "\[wl\] surface .* created" "$SLOG") seen, incl. one from the real client) (M2081)"
else
    echo "  FAIL: no surface-creation line from a real client:"; grep -a "\[wl\] surface" "$SLOG" | tail -4; f=1
fi
if grep -aq "LXWL-POOLCYCLE: 300 pools created and destroyed, none leaked" "$SLOG"; then
    echo "  ok: 300 wl_shm_pool create/destroy cycles leak nothing -- peak was $(grep -ao '\[memfd\] [0-9]* of [0-9]* shared' "$SLOG" | tail -1 | grep -oE '^\[memfd\] [0-9]+' | grep -oE '[0-9]+') live object(s) (M2087)"
else
    echo "  FAIL: a destroyed shm pool is still holding its memory:"; grep -a "LXWL-POOLCYCLE\|TABLE FULL" "$SLOG" | tail -3; f=1
fi
if grep -aqE "\[wl\] subsurface [0-9]+: surface [0-9]+ is now a child of surface [0-9]+" "$SLOG" \
   && grep -aqF "LXWL-SUB: a 16x8 subsurface committed at +8,+4 inside the toplevel" "$SLOG"; then
    echo "  ok: a subsurface records the PARENT it was given, not just the surface it wraps (M2089)"
else
    echo "  FAIL: get_subsurface is still discarding its parent argument:"; grep -a "subsurface" "$SLOG" | tail -3; f=1
fi
if grep -aqE "\[wl\] desktop window for client slot [0-9]+" "$SLOG"; then
    echo "  ok: the window manager opens a window PER CLIENT ($(grep -ac 'desktop window for client slot' "$SLOG") seen) (M2089)"
else
    echo "  FAIL: no per-client Wayland window was opened:"; grep -a "desktop window" "$SLOG" | tail -3; f=1
fi
if grep -aqE "sampled pixels have colour" "$SLOG"; then
    echo "  ok: a commit reports how much of the buffer has colour, not just pixel 0 ($(grep -ao '[0-9]*/[0-9]* sampled pixels have colour' "$SLOG" | tail -1)) (M2089)"
else
    echo "  FAIL: the commit report still describes one pixel:"; grep -a "\[wl\] commit" "$SLOG" | tail -2; f=1
fi
if grep -aq "first 0xff3366cc" "$SLOG"; then
    echo "  ok: the compositor READ THE CLIENT'S PIXELS ($(grep -a "first pixel 0xff3366cc" "$SLOG" | head -1 | sed 's/^.*commit: /commit: /'))"
else
    echo "  FAIL: the committed pixels did not arrive:"; grep -aE "\[wl\] (commit|shm pool)" "$SLOG" | head -3; f=1
fi
if grep -aq "shm pool .*: 8192 bytes of the client's own memory" "$SLOG"; then
    echo "  ok: the shm pool is the client's own memory, taken from a passed memfd"
else
    echo "  FAIL: the shm pool was not established:"; grep -a "shm pool" "$SLOG" | head -2; f=1
fi
if grep -aq 'toplevel title: "OS-DEV Wayland demo"' "$SLOG"; then
    echo "  ok: the client named its own window through xdg_toplevel.set_title"
else
    echo "  FAIL: set_title did not arrive:"; grep -a "toplevel title" "$SLOG" | head -2; f=1
fi
ksz=$(grep -ao "\[wl\] sent xkb keymap ([0-9]* bytes)" "$SLOG" | head -1 | tr -dc 0-9)
csz=$(grep -ao "LXWL-INPUT: keymap format 1, fd [0-9]*, [0-9]* bytes" "$SLOG" | head -1 | awk '{print $(NF-1)}')
if [ -n "$ksz" ] && [ "$ksz" = "$csz" ]; then
    echo "  ok: the compositor handed over its own XKB keymap as a kernel-created memfd ($ksz bytes, and the client sees the same size)"
else
    echo "  FAIL: the keymap was not delivered intact (compositor sent '$ksz', client saw '$csz'):"
    grep -a "keymap" "$SLOG" | head -3; f=1
fi
if grep -aq "LXWL-XKB: compiled the compositor's keymap" "$SLOG"; then
    echo "  ok: the client mmap'd that descriptor and libxkbcommon COMPILED it ($(grep -ao "compiled the compositor's keymap ([^)]*)" "$SLOG" | head -1))"
else
    echo "  FAIL: libxkbcommon did not compile the keymap:"; grep -a "LXWL-XKB\|LXWL-INPUT: keymap" "$SLOG" | head -3; f=1
fi
if grep -aq "LXWL-XDG: toplevel configured and acknowledged" "$SLOG"; then
    echo "  ok: the xdg_surface.configure / ack_configure handshake completed"
else
    echo "  FAIL: the client never got a configure:"; grep -a "LXWL-XDG" "$SLOG" | head -2; f=1
fi
if grep -aq "LXWL-SURFACE: committed 64x32 ARGB8888" "$SLOG"; then
    echo "  ok: and the client completed its commit roundtrip"
else
    echo "  FAIL: the client did not finish its commit:"; grep -a "LXWL-SURFACE" "$SLOG" | head -2; f=1
fi

if command -v socat >/dev/null 2>&1 && [ "$f" -eq 0 ]; then
    i=0
    while [ $i -lt 200 ]; do
        grep -aq "launching the desktop environment" "$SLOG" 2>/dev/null && break
        sleep 0.5; i=$((i+1))
    done
    sleep 6
    shot=1
    j=0
    while [ $j -lt 6 ]; do
        printf 'screendump %s\n' "$PPM" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true
        if [ -s "$PPM" ] && python3 tests/wl/shot_check.py "$PPM"; then shot=0; break; fi
        sleep 3; j=$((j+1))
    done
    [ "$shot" -eq 0 ] || { echo "  FAIL: the surface never appeared on screen"; f=1; }
else
    echo "  SKIP: on-screen check (socat not available)"
fi

if [ "$f" -eq 0 ]; then
    python3 tests/wl/drive_input.py "$QSOCK" "$SLOG" "$TMP/in.ppm" || f=1
else
    echo "  SKIP: input check (an earlier check already failed)"
fi

pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""
[ $f -eq 0 ] || { echo "FAIL: Wayland compositor"; exit 1; }
echo "PASS: PHASE 8 -- a real libwayland client's surface is DRAWN IN AN OS-DEV WINDOW, and it takes INPUT"
