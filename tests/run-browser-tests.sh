#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=build/kernel32.elf
DISK=build/fat.img

if ! command -v "$QEMU" >/dev/null 2>&1; then echo "SKIP: browser test ($QEMU not found)"; exit 0; fi
if ! command -v socat >/dev/null 2>&1;   then echo "SKIP: browser test (socat not found)"; exit 0; fi
if ! command -v python3 >/dev/null 2>&1; then echo "SKIP: browser test (python3 not found)"; exit 0; fi
if ! command -v openssl >/dev/null 2>&1; then echo "SKIP: browser test (openssl not found)"; exit 0; fi

TMP=$(mktemp -d /tmp/osdev_browser.XXXXXX)
SOCK=$TMP/mon.sock; SLOG=$TMP/serial.log; PPM=$TMP/browser.ppm
QPID=""; SERVER=""; HOST=192.0.2.2
cleanup() { rc=$?; [ -n "$SERVER" ] && kill "$SERVER" 2>/dev/null; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP" 2>/dev/null || true; exit "$rc"; }
trap cleanup EXIT

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj /CN=$HOST -addext subjectAltName=IP:$HOST \
    -keyout "$TMP/server.pem" -out "$TMP/cert.pem" 2>/dev/null
cat "$TMP/cert.pem" >> "$TMP/server.pem"
python3 tests/serve_page.py "$TMP/server.pem" > "$TMP/port" 2>"$TMP/server.err" &
SERVER=$!

echo "booting + launching the browser (Apps menu -> Browser), capturing framebuffer..."
timeout -s KILL 300 "$QEMU" -snapshot -no-reboot -no-shutdown -m 256M -kernel "$KERNEL" \
    -drive file="$DISK",format=raw,if=ide \
    -netdev user,id=net0,net=192.0.2.0/24,host="$HOST" -device e1000,netdev=net0 \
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
i=0
until grep -aq "window for 'Shell'" "$SLOG" || [ $i -ge 580 ]; do sleep 0.5; i=$((i+1)); done

key() { printf 'sendkey %s\n' "$1" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true; }
key f9
sleep 0.6
key ret

shot_until() {
    for try in $(seq 1 30); do
        printf 'screendump %s\n' "$PPM" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true
        sleep 0.4
        [ -s "$PPM" ] && "$@" "$PPM" && return 0
        sleep 1
    done
    return 1
}
if ! shot_until python3 tests/gfx/ppm_check.py --white 50000; then
    echo "FAIL: browser did not render its home page"; exit 1
fi
echo "PASS: in-guest browser (Apps menu launch + home page rendered)"

key slash
for char in $(echo "https://$HOST:$(cat "$TMP/port")/" | sed 's/./& /g'); do
    case $char in :) key shift-semicolon ;; /) key slash ;; .) key dot ;; *) key "$char" ;; esac
done
key ret
i=0; while ! grep -q "refused by the client" "$TMP/server.err" && [ $i -lt 120 ]; do sleep 0.5; i=$((i+1)); done
sleep 2
shows_page() { python3 -c 'import sys; sys.exit(open(sys.argv[1], "rb").read().count(b"\x00\xc8\x00") < 50000)' "$1"; }
printf 'screendump %s\n' "$PPM" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1; sleep 0.4
if ! grep -q "refused by the client" "$TMP/server.err" || shows_page "$PPM"; then
    echo "FAIL: browser did not refuse a certificate that no known authority signed"; exit 1
fi
echo "PASS: in-guest browser (a self-made certificate is refused first)"

key tab
sleep 0.3
key ret
if ! shot_until shows_page; then
    echo "FAIL: browser did not show a page served over TLS"
    grep -a "fault\]" "$SLOG" | head -3; tail -3 "$TMP/server.err"; exit 1
fi
echo "PASS: in-guest browser (page loaded over TLS)"

pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; QPID=""
echo "using the mouse in the browser: wheel, a selection, paste, and the corner of the window..."
python3 tools/osdrive.py --boot-timeout 120 --out "$TMP" -c '
    wait-text window for '"'Shell'"'; settle; key f9; settle; key ret; wait-text window for '"'Browser"'; settle;
    shot start.ppm; wheel 800 500 -2; settle; shot wheel.ppm; wheel 800 500 5; settle; press 340 236; sleep 0.3;
    move 600 236; sleep 0.3; release 640 236; sleep 1; shot selected.ppm; mclick 800 500; sleep 1; shot pasted.ppm;
    key esc; press 1270 848; sleep 1; move 1100 760; sleep 1; release 1000 700; sleep 2; settle; shot small.ppm' >"$TMP/drive.log" 2>&1
python3 - "$TMP" <<'EOF'
import sys

def picture(name):
    data = open(f'{sys.argv[1]}/{name}.ppm', 'rb').read()
    pixels = data[-1280 * 960 * 3:]
    return lambda left, top, right, bottom: b''.join(pixels[(y * 1280 + left) * 3:(y * 1280 + right) * 3] for y in range(top, bottom))

start, wheel, selected, pasted, small = map(picture, ('start', 'wheel', 'selected', 'pasted', 'small'))
page, address, corner = (320, 170, 1260, 840), (370, 136, 1180, 150), (1010, 720, 1260, 840)
marked = selected(*page).count(b'\xa8\xcc\xff')
results = {
    'the wheel scrolls the page': start(*page) != wheel(*page),
    f'a drag marks words ({marked} pixels)': marked > 1500,
    'a middle click pastes into the address': selected(*address) != pasted(*address),
    'the window gets smaller at its corner': small(*corner).count(b'\xff\xff\xff') < 100 < start(*corner).count(b'\xff\xff\xff'),
}
for what, is_right in results.items():
    print('  ok:' if is_right else 'FAIL:', what)
sys.exit(not all(results.values()))
EOF
echo "PASS: the browser follows the mouse"
