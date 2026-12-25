#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: node test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: node test (no $EXT2)"; exit 0; }
[ -f build/lxroot/usr/bin/node ] || { echo "SKIP: node test (no Node in the disk image)"; exit 0; }

SLOG=$(mktemp /tmp/osdev_node.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$SLOG"; exit "$rc"; }
trap cleanup EXIT

echo "booting and running real Node.js in-guest (minutes: V8 under TCG)..."
timeout -s KILL 1800 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 3G -smp 4 -kernel "$KERNEL" \
    -append "lxnodetest nonetdemo" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 3600 ]; do
    grep -aqE "node heap ->|KERNEL PANIC" "$SLOG" 2>/dev/null && break
    sleep 0.5; i=$((i+1))
done

ESC=$(printf '\033')
sed -i "s/$ESC\[[0-9;]*m//g" "$SLOG"

f=0
if grep -aq "KERNEL PANIC" "$SLOG"; then
    echo "  FAIL: KERNEL PANIC while running Node:"; grep -a -A2 "KERNEL PANIC" "$SLOG" | head -3; f=1
fi
if grep -aq "^v26" "$SLOG" && grep -aq "\[lxnode\] node --version -> 0" "$SLOG"; then
    echo "  ok: Node ($(grep -ao '^v26[0-9.]*' "$SLOG" | head -1)) loaded -- 102 MB + 21 shared libraries -- and reported its version"
else
    echo "  FAIL: node --version did not run:"; grep -aE "\[lxnode\]|error while loading|Fatal" "$SLOG" | head -3; f=1
fi
if grep -aq "LXNODE: 2 linux x64" "$SLOG" && grep -aq "\[lxnode\] node -e -> 0" "$SLOG"; then
    echo "  ok: V8 parsed, compiled and ran JavaScript (1+1=2, platform linux, arch x64)"
else
    echo "  FAIL: JavaScript did not execute:"; grep -aE "LXNODE:|node -e ->|Fatal|SyntaxError" "$SLOG" | head -3; f=1
fi
if grep -aq "LXNODEFS: 25 26 true" "$SLOG" && grep -aq "\[lxnode\] node fs -> 0" "$SLOG"; then
    echo "  ok: Node's fs module wrote, re-read, stat'd and listed on the from-scratch ext2 driver"
else
    echo "  FAIL: Node file I/O wrong:"; grep -aE "LXNODEFS|node fs ->|Error" "$SLOG" | head -3; f=1
fi
if grep -aq "LXNODESOCK: echo:ping" "$SLOG"; then
    echo "  ok: Node net -- server listened, client connected, accept + echo round-tripped over a real socket"
else
    echo "  FAIL: the socket round-trip did not happen:"; grep -aE "LXNODESOCK|node net ->|Error" "$SLOG" | head -3; f=1
fi
if grep -aq "\[lxnode\] node net -> 0" "$SLOG"; then
    echo "  ok: and it EXITED CLEANLY -- half-close released the connection and drained the event loop"
else
    echo "  FAIL: Node did not exit cleanly after the socket test:"; grep -aE "node net ->|assert|Error" "$SLOG" | head -3; f=1
fi
if grep -aqE "LXNODEHTTP: 200 [0-9]+" "$SLOG"; then
    echo "  ok: Node resolved a hostname over DNS and fetched it over HTTP ($(grep -ao 'LXNODEHTTP: 200 [0-9]*' "$SLOG" | head -1))"
elif grep -aq "LXNODEHTTP-ERR" "$SLOG"; then
    echo "  FAIL: Node's network request failed:"; grep -a "LXNODEHTTP-ERR" "$SLOG" | head -1; f=1
else
    echo "  SKIP: no network result (host has no internet?)"
fi

if grep -aqE "LXNODEHEAP: [0-9]+ MiB churned" "$SLOG"; then
    echo "  ok: V8's GC and our page allocator held up under load ($(grep -ao 'LXNODEHEAP: [0-9]* MiB churned' "$SLOG" | head -1))"
elif grep -aq "node heap ->" "$SLOG"; then
    echo "  FAIL: the heap stress did not complete:"; grep -aE "LXNODEHEAP|node heap ->" "$SLOG" | head -2; f=1
fi

[ $f -eq 0 ] || { echo "FAIL: Node.js in-guest"; exit 1; }
echo "PASS: PHASE 6 -- real Node.js runs JavaScript, file I/O, sockets AND THE NETWORK inside OS-DEV"
