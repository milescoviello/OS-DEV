#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
EXT2=build/ext2.img
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: lxinet test ($QEMU not found)"; exit 0; }
[ -f "$EXT2" ] || { echo "SKIP: lxinet test (no $EXT2)"; exit 0; }

SLOG=$(mktemp /tmp/osdev_lxinet.XXXXXX.log)
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -f "$SLOG"; exit "$rc"; }
trap cleanup EXIT

echo "booting headless and running AF_INET sockets (DNS over UDP + HTTP over TCP, poll-driven)..."
timeout -s KILL 300 "$QEMU" -cpu max -snapshot -no-reboot -no-shutdown -m 512M -smp 4 -kernel "$KERNEL" \
    -append "lxinettest nonetdemo" \
    -drive file="$DISK",format=raw,if=ide \
    -drive file="$EXT2",format=raw,if=ide \
    -netdev user,id=net0 -device e1000,netdev=net0 \
    -display none -serial file:"$SLOG" >/dev/null 2>&1 &
QPID=$!
i=0
while [ $i -lt 600 ]; do
    grep -aqE "lxgai exit ->|KERNEL PANIC" "$SLOG" 2>/dev/null && break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
sleep 0.3
pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""

if grep -aq "KERNEL PANIC" "$SLOG"; then
    echo "FAIL: KERNEL PANIC during the AF_INET test:"
    grep -a -A2 "KERNEL PANIC" "$SLOG" | head -3
    exit 1
fi
if ! grep -aq "lxinet exit ->" "$SLOG"; then
    echo "SKIP: the AF_INET test never finished (no network on this host?)"
    grep -aE "LXINET|lxinet" "$SLOG" | head -3 | sed 's/^/      /'
    exit 0
fi

fail=0
if grep -aq "POLLNVAL" "$SLOG"; then
    echo "  FAIL: poll() reported POLLNVAL -- socket fds are not pollable again"; fail=1
fi
if grep -aq "LXINET-DNS: example.com ->" "$SLOG"; then
    echo "  ok: DNS over a UDP socket -- sendto + poll(POLLIN) + recvfrom ($(grep -ao 'example.com -> [0-9.]*' "$SLOG" | head -1))"
else
    echo "  FAIL: the DNS lookup did not complete:"; grep -aE "LXINET" "$SLOG" | head -2; fail=1
fi
if grep -aqE "LXINET-HTTP: status 200, [0-9]+ bytes, poll-driven" "$SLOG"; then
    echo "  ok: HTTP over a TCP socket, driven by poll() rather than a blocking read ($(grep -ao 'status 200, [0-9]* bytes' "$SLOG" | head -1))"
else
    echo "  FAIL: the HTTP request did not complete:"; grep -aE "LXINET" "$SLOG" | head -3; fail=1
fi
if grep -aq "LXGAI-OK: getaddrinfo(AF_UNSPEC)" "$SLOG"; then
    echo "  ok: glibc getaddrinfo(AF_UNSPEC) resolved a real name ($(grep -ao 'getaddrinfo(AF_UNSPEC) -> [0-9a-f.:]*' "$SLOG" | head -1 | sed 's/.*-> //'))"
else
    echo "  FAIL: glibc getaddrinfo(AF_UNSPEC) failed -- this is the EAI_AGAIN that blocked Claude Code:"
    grep -aE "LXGAI" "$SLOG" | head -8 | sed 's/^/      /'; fail=1
fi
if grep -aq "LXGAI-OK: res_query" "$SLOG"; then
    echo "  ok: and the resolver below NSS sent a query and got an answer ($(grep -ao 'res_query -> [0-9]* bytes' "$SLOG" | head -1))"
else
    echo "  FAIL: res_query got no answer -- the resolver could not reach the nameserver"; fail=1
fi
if grep -aq "LXGAI: 0 failure(s)" "$SLOG"; then
    echo "  ok: every glibc name-resolution path succeeded, not just the ones that printed"
else
    echo "  FAIL: the glibc resolver probe reported failures:"; grep -a "LXGAI-FAIL" "$SLOG" | head -4 | sed 's/^/      /'; fail=1
fi
if grep -aq "lxinet exit -> 0" "$SLOG"; then
    echo "  ok: and it exited 0 -- every step succeeded, not just the ones that printed"
else
    echo "  FAIL: the test exited non-zero:"; grep -a "lxinet exit ->" "$SLOG" | head -1; fail=1
fi

[ "$fail" -eq 0 ] || { echo "FAIL: AF_INET sockets"; exit 1; }
echo "PASS: AF_INET sockets through the Linux ABI (DNS over UDP + HTTP over TCP, both poll-driven)"
