#!/bin/sh
set -e
cd "$(dirname "$0")/.."

QEMU=${QEMU:-qemu-system-x86_64}
KERNEL=${KERNEL:-build/kernel32.elf}
DISK=${DISK:-build/fat.img}
command -v "$QEMU" >/dev/null 2>&1 || { echo "SKIP: first keys test ($QEMU not found)"; exit 0; }
command -v socat   >/dev/null 2>&1 || { echo "SKIP: first keys test (socat not found)"; exit 0; }
[ -r /dev/kvm ] && [ -w /dev/kvm ] || { echo "SKIP: first keys test (it needs KVM: TCG is too slow for the race)"; exit 0; }

TMP=$(mktemp -d /tmp/osdev_keys.XXXXXX)
LOG=$TMP/serial.log
SOCK=$TMP/mon.sock
QPID=""
cleanup() { rc=$?; [ -n "$QPID" ] && { pkill -KILL -P "$QPID" 2>/dev/null || true; kill -9 "$QPID" 2>/dev/null || true; wait "$QPID" 2>/dev/null || true; }; rm -rf "$TMP"; exit "$rc"; }
trap cleanup EXIT

echo "booting under KVM and typing a command as soon as the shell is there..."
timeout -s KILL 300 "$QEMU" -accel kvm -cpu host -snapshot -no-reboot -no-shutdown -m 1G -smp 2 -kernel "$KERNEL" \
    -append "noprobes nonetdemo" -drive file="$DISK",format=raw,if=ide \
    -display none -serial file:"$LOG" -monitor unix:"$SOCK",server,nowait >/dev/null 2>&1 &
QPID=$!

seen() {
    i=0
    while [ $i -lt "$2" ]; do
        grep -aqF "$1" "$LOG" 2>/dev/null && return 0
        kill -0 "$QPID" 2>/dev/null || return 1
        sleep 0.5; i=$((i+1))
    done
    return 1
}

seen "[desktop] window for 'Shell'" 400 || { echo "FAIL: no shell"; tail -3 "$LOG"; exit 1; }
sleep 1
for key in c l o c k ret; do
    printf 'sendkey %s\n' "$key" | socat - UNIX-CONNECT:"$SOCK" >/dev/null 2>&1 || true
    sleep 0.15
done
if seen "[desktop] window for 'Clock'" 40; then
    echo "PASS: the first command that is typed after boot reaches the shell"
else
    echo "FAIL: the typed command did not start its program: something else took the keys"; exit 1
fi
