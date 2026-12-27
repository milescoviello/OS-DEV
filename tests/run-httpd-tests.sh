#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img
HPORT=18080
TMP=$(mktemp -d /tmp/osdev_httpd.XXXXXX)
SOCK=$TMP/mon.sock
SLOG=$TMP/serial.log
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

for t in "$QEMU" socat curl; do
    command -v "$t" >/dev/null 2>&1 || { echo "SKIP: httpd test ($t not found)"; exit 0; }
done

echo "booting kernel headless with a host->guest :$HPORT -> :80 forward..."
timeout -s KILL 900 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0,hostfwd=tcp::$HPORT-:80 -device e1000,netdev=net0 \
    -device piix3-usb-uhci,id=uhci -device usb-tablet,bus=uhci.0 \
    -display none -serial file:"$SLOG" \
    -monitor unix:"$SOCK",server,nowait >"$TMP/qemu.err" 2>&1 &
QPID=$!

i=0; while [ ! -S "$SOCK" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i+1)); done
[ -S "$SOCK" ] || { echo "FAIL: QEMU monitor socket never appeared"; cat "$TMP/qemu.err"; exit 1; }

got=0; i=0
while [ $i -lt 580 ]; do
    grep -q "launching the desktop" "$SLOG" 2>/dev/null && { got=1; break; }
    kill -0 "$QPID" 2>/dev/null || break
    sleep 0.5; i=$((i+1))
done
[ "$got" -eq 1 ] || { echo "FAIL: never reached desktop"; cat "$TMP/qemu.err"; tail -6 "$SLOG"; exit 1; }
i=0
until grep -aq "window for 'Shell'" "$SLOG" || [ $i -ge 580 ]; do sleep 0.5; i=$((i+1)); done

sendkey() { printf 'sendkey %s\n' "$1" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true; sleep 0.25; }
listening() { grep -q "tcp listening on port 80" "$SLOG" 2>/dev/null; }

launched=0
for attempt in 1 2 3; do
    [ "$attempt" -gt 1 ] && { echo "  (httpd did not come up; retyping the command, attempt $attempt)"; sendkey ret; }
    for c in h t t p d; do sendkey "$c"; done
    sendkey ret
    i=0
    while [ $i -lt 120 ]; do
        listening && { launched=1; break; }
        kill -0 "$QPID" 2>/dev/null || break
        sleep 0.5; i=$((i+1))
    done
    [ "$launched" -eq 1 ] && break
    kill -0 "$QPID" 2>/dev/null || break
done
if [ "$launched" -ne 1 ]; then
    echo "FAIL: httpd never started listening after 3 launch attempts (the app did not launch — NOT a request-path or TCP problem)"
    echo "----- guest serial (tail) -----"; tail -12 "$SLOG" 2>/dev/null | sed 's/^/      /'
    exit 1
fi

vm_dead() { ! kill -0 "$QPID" 2>/dev/null; }

ok=0
for outer in 1 2 3; do
    if vm_dead; then
        echo "FAIL: QEMU exited before the requests completed (harness/boot problem, not the httpd path)"
        tail -12 "$SLOG" 2>/dev/null | sed 's/^/      /'
        exit 1
    fi
    out=""
    for try in 1 2 3 4 5 6 7 8; do
        out=$(curl -s --max-time 4 "http://127.0.0.1:$HPORT/" 2>/dev/null || true)
        echo "$out" | grep -q "Hello from OS-DEV" && break
        sleep 1
    done

    file=""
    for try in 1 2 3 4 5 6; do
        file=$(curl -s --max-time 4 "http://127.0.0.1:$HPORT/README.TXT" 2>/dev/null || true)
        echo "$file" | grep -q "read by our own driver" && break
        sleep 1
    done
    miss=""
    for try in 1 2 3 4; do
        miss=$(curl -s --max-time 4 "http://127.0.0.1:$HPORT/NOPE.XXX" 2>/dev/null || true)
        echo "$miss" | grep -q "404" && break
        sleep 1
    done

    if echo "$out" | grep -q "Hello from OS-DEV" && echo "$out" | grep -q "README.TXT" \
       && echo "$out" | grep -q "Uptime:" && echo "$out" | grep -q "MemTotal:" \
       && echo "$out" | grep -q 'href="/README.TXT"' \
       && echo "$file" | grep -q "read by our own driver" \
       && echo "$miss" | grep -q "404"; then
        ok=1; break
    fi
    echo "  (outer retry $outer: one or more requests didn't get the expected response yet)"
done

missing=0
for path in disk/*.*; do
    name=$(basename "$path" | tr a-z A-Z)
    printf '%s\n' "$out" | grep -qF "href=\"/$name\"" || { echo "  the page does not list $name"; missing=$((missing+1)); }
done
[ "$missing" -eq 0 ] || ok=0
curl -s --max-time 20 "http://127.0.0.1:$HPORT/BIG.PNG" -o "$TMP/big" && cmp "$TMP/big" disk/BIG.PNG || { echo "  BIG.PNG arrives changed"; ok=0; }

if [ "$ok" -eq 1 ]; then
    echo "PASS: in-guest httpd served a LIVE dashboard, an individual FILE by path, and a 404 over the from-scratch TCP stack"
    echo "  GET /            -> $(echo "$out" | grep -o '<h1>[^<]*</h1>' | head -1) + live system status + a file listing"
    echo "  GET /README.TXT  -> $(echo "$file" | head -1)"
    echo "  GET /NOPE.XXX    -> 404 Not Found"
    exit 0
else
    echo "FAIL: host curl did not receive the expected responses"
    echo "----- GET / -----"; echo "$out"
    echo "----- GET /README.TXT -----"; echo "$file"
    echo "----- GET /NOPE.XXX -----"; echo "$miss"
    echo "----- guest serial (tail) -----"; tail -10 "$SLOG" 2>/dev/null
    exit 1
fi
