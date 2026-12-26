#!/bin/sh
set -e
. "$(dirname "$0")/guest.sh"
command -v mke2fs >/dev/null 2>&1 || skip "mke2fs not found"
PORT=12327

FILES=$(mktemp -d /tmp/osdev_next.XXXXXX)
trap 'code=$?; stop; rm -f "$LOG"; rm -rf "$FILES"; exit $code' EXIT
mkdir "$FILES/root"
cp "$KERNEL" "$FILES/root/next.elf"
head -c 100000 "$KERNEL" > "$FILES/root/half.elf"
mke2fs -F -q -b 4096 -O ^resize_inode,^dir_index,^ext_attr,^has_journal,^extent -d "$FILES/root" "$FILES/linux.img" 64M

ask() {
    python3 - "$PORT" "$1" <<'PY'
import socket, sys
with socket.create_connection(('127.0.0.1', int(sys.argv[1])), timeout=10) as console:
    console.settimeout(2)
    answer = b''
    for line in (None, sys.argv[2]):
        if line: console.sendall(line.encode() + b'\n')
        try:
            while part := console.recv(4096): answer += part
        except (TimeoutError, ConnectionError): pass
print(answer.decode(errors='replace'))
PY
}

until_lines() {
    left=300
    while [ "$(grep -acE "$1" "$LOG")" -lt "$2" ] && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
}

boot "nodisk netcon nonetdemo" 60 "launching the desktop" -m 1G -smp 6,sockets=2,cores=3 -action shutdown=poweroff \
    -initrd "$DISK,$FILES/linux.img" \
    -netdev user,id=net,hostfwd=tcp:127.0.0.1:$PORT-:2323 -device e1000,netdev=net
case $(ask "boot /disk2/half.elf") in *"refused (NotAKernel)"*) echo "  ok: half a kernel is refused";; *) echo "  FAIL: half a kernel"; failed=1;; esac
case $(ask "boot /disk2/none.elf") in *"refused (File)"*) echo "  ok: a missing file is refused";; *) echo "  FAIL: a missing file"; failed=1;; esac

for start in 2 3; do
    ask "boot /disk2/next.elf trial=100" >/dev/null || true
    until_lines "launching the desktop" $start
    until_lines "\[netcon\] debug console" $start
done
expect "\[next\] starting /disk2/next.elf" "the console starts another kernel"
[ "$(grep -acE '6 of 6 CPUs online' "$LOG")" -eq 3 ] && echo "  ok: every CPU starts again, each time" || { echo "  FAIL: the CPUs"; failed=1; }
[ "$(grep -acE '/disk2: ' "$LOG")" -ge 3 ] && echo "  ok: the images stay" || { echo "  FAIL: the images"; failed=1; }
[ "$(grep -acE '\[trial\] restarting in 100 s' "$LOG")" -eq 2 ] && echo "  ok: the options go along, with one trial" || { echo "  FAIL: the options"; failed=1; }
case $(ask keep) in *kept*) echo "  ok: a kernel can be kept";; *) echo "  FAIL: keep"; failed=1;; esac
expect_no "PANIC|unhandled (interrupt|excep)|timed out" "nothing went wrong"

ask "boot /disk2/next.elf trial=6" >/dev/null || true
left=150
while readlink "/proc/$guest/exe" >/dev/null && [ $left -gt 0 ]; do left=$((left - 1)); sleep 0.2; done
[ $left -gt 0 ] && echo "  ok: without that, the machine restarts" || { echo "  FAIL: it did not restart"; failed=1; }
finish "another kernel without the firmware"
