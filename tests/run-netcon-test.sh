#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
HPORT=12323
TMP=$(mktemp -d /tmp/osdev_netcon.XXXXXX)
SOCK=$TMP/mon.sock
SLOG=$TMP/serial.log
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

for t in "$QEMU" python3; do
    command -v "$t" >/dev/null 2>&1 || { echo "SKIP: netcon test ($t not found)"; exit 0; }
done

echo "booting kernel headless with -append netcon and a host->guest :$HPORT -> :2323 forward..."
timeout -s KILL 600 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -append netcon \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0,hostfwd=tcp::$HPORT-:2323 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -display none -serial file:"$SLOG" \
    -monitor unix:"$SOCK",server,nowait >"$TMP/qemu.err" 2>&1 &
QPID=$!

got=0; i=0
while [ $i -lt 580 ]; do
    grep -q "launching the desktop" "$SLOG" 2>/dev/null && { got=1; break; }
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
[ "$got" -eq 1 ] || { echo "FAIL: never reached desktop"; tail -8 "$SLOG"; exit 1; }
i=0
while [ $i -lt 580 ]; do
    grep -aqF "[netcon] debug console on tcp" "$SLOG" 2>/dev/null && break
    sleep 0.5; i=$((i+1))
done
sleep 1

run_client() {
python3 - "$HPORT" <<'PY'
import socket, sys
port = int(sys.argv[1])
s = socket.create_connection(("127.0.0.1", port), timeout=60)
out = b""

def read_answer():
    global out
    answer = b""
    while not answer.endswith(b"netcon> "):
        chunk = s.recv(8192)
        if not chunk:
            break
        answer += chunk
        out += chunk

try:
    read_answer()
    for cmd in [b"echo NETCON_LINK_OK\n", b"mem\n", b"cpu\n", b"uptime\n",
                b"ip\n", b"ps\n", b"dmesg\n", b"pci\n", b"ls /\n",
                b"cat README.TXT\n", b"help\n", b"quit\n"]:
        s.sendall(cmd)
        read_answer()
except OSError as error:
    out += ("\nclient: %s\n" % error).encode()
s.close()
sys.stdout.buffer.write(out)
PY
}

vm_dead() { ! kill -0 "$QPID" 2>/dev/null; }

ok=0
for outer in 1 2 3 4; do
    if vm_dead; then
        echo "FAIL: QEMU exited before the netcon session completed (harness/boot problem, not the TCP stack)"
        tail -12 "$SLOG" 2>/dev/null | sed 's/^/      /'
        exit 1
    fi
    out=$(run_client 2>/dev/null || true)
    if printf '%s' "$out" | grep -q "network debug console" \
       && printf '%s' "$out" | grep -q "NETCON_LINK_OK" \
       && printf '%s' "$out" | grep -q "phys mem:" \
       && printf '%s' "$out" | grep -q "cpus online:" \
       && printf '%s' "$out" | grep -q "uptime:" \
       && printf '%s' "$out" | grep -q "mac " \
       && printf '%s' "$out" | grep -q "state" \
       && printf '%s' "$out" | grep -q "launching the desktop" \
       && printf '%s' "$out" | grep -q "entries:" \
       && printf '%s' "$out" | grep -q "class " \
       && printf '%s' "$out" | grep -q "read by our own driver" \
       && printf '%s' "$out" | grep -q "commands:"; then
        ok=1; break
    fi
    echo "  (outer retry $outer: console didn't return all expected responses yet)"
    sleep 2
done

MOST_USED=122
used=$(printf '%s' "$out" | sed -n 's/.* \([0-9]*\) MiB used.*/\1/p' | head -1)
if [ "$ok" -eq 1 ] && [ "${used:-$MOST_USED}" -ge "$MOST_USED" ]; then
    echo "FAIL: the idle desktop uses ${used:-?} MiB, and $MOST_USED are too many"
    exit 1
fi
if [ "$ok" -eq 1 ]; then
    echo "PASS: in-guest netcon served a persistent multi-command session over the from-scratch TCP stack"
    echo "  echo   -> $(printf '%s' "$out" | grep -o 'NETCON_LINK_OK' | head -1)"
    echo "  mem    -> $(printf '%s' "$out" | grep 'phys mem:' | head -1)"
    echo "  cpu    -> $(printf '%s' "$out" | grep 'cpus online:' | head -1)"
    echo "  uptime -> $(printf '%s' "$out" | grep 'uptime:' | head -1)"
    exit 0
else
    echo "FAIL: netcon did not return the expected responses"
    echo "----- collected output -----"; printf '%s\n' "$out"
    echo "----- guest serial (tail) -----"; tail -12 "$SLOG" 2>/dev/null
    exit 1
fi
